//! Fish in buckets: a water bucket used on a fish takes it, and the bucket
//! puts the same fish back with its water. An empty bucket takes a grown
//! sulfur cube the same way, with the block it holds, and puts it back without
//! water.
//!
//! Emptying matches the BDS 1.26.51 capture of
//! `tools/bds-sweep/scripts/buckets-eggs.txt` (`super::bucket_tests`): the
//! water goes where a water bucket's would, the mob spawns at the bottom
//! centre of that block facing 0, and the sound plays at the player's feet:
//! `bucket.empty.fish` for the fish, `bucket.empty.water` for the tadpole
//! and the axolotl.
//!
//! Provisional, no capture shows a fish being taken: the filling sounds are
//! the emptying ones' counterparts, the reach is the melee reach (without a
//! line of sight, which no use on an actor asks for here), a creative player
//! gets a bucket for every fish (as in Java Edition), and a released fish
//! never despawns. The sulfur cube's bucket is the Minecraft Wiki's: only a
//! grown one that is not lit goes in, and no sound is known. The tags BDS keeps
//! in the item (among them the ones its tooltip names a tropical fish by) are
//! not known; ours is the mob's saved record (`entity::mob::persistence`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::DataItemEntryPayload;
use unastar_data::actor_identifiers::ActorType;

use super::{can_use, give_or_drop, held, set_slot};
use crate::entity::components::{GameMode, PhysicsBody, Position};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::explode::Explode;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::constants::MELEE_REACH;
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::leash;
use crate::entity::mob::persistence::{Exchanged, bucket_record, release_bucketed};
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{MobKind, MobRegistry, SpawnCause, spawn_mob};
use crate::entity::systems::physics::collides_with_blocks;
use crate::item::ItemStack;
use crate::item::enchant::{custom_name, item_tag, with_custom_name, with_item_tag};
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;
use crate::server::game::liquids::{Poured, evaporate, place_source};

/// A bucket item, the actor in it and what its sounds call it.
struct FishBucket {
    item: &'static str,
    actor: ActorType,
    /// `None` for a bucket without water, whose sounds are not known.
    contents: Option<&'static str>,
}

impl FishBucket {
    /// The bucket that takes the mob.
    fn taker(&self) -> &'static str {
        if self.contents.is_some() {
            "minecraft:water_bucket"
        } else {
            "minecraft:bucket"
        }
    }
}

/// The items BDS 1.26.51 empties into a mob, and the mob (same capture). No
/// pack data names them.
const FISH_BUCKETS: [FishBucket; 7] = [
    bucket("minecraft:cod_bucket", ActorType::Cod, "fish"),
    bucket("minecraft:salmon_bucket", ActorType::Salmon, "fish"),
    bucket(
        "minecraft:tropical_fish_bucket",
        ActorType::Tropicalfish,
        "fish",
    ),
    bucket("minecraft:pufferfish_bucket", ActorType::Pufferfish, "fish"),
    bucket("minecraft:tadpole_bucket", ActorType::Tadpole, "water"),
    bucket("minecraft:axolotl_bucket", ActorType::Axolotl, "water"),
    FishBucket {
        item: "minecraft:sulfur_cube_bucket",
        actor: ActorType::SulfurCube,
        contents: None,
    },
];

const fn bucket(item: &'static str, actor: ActorType, contents: &'static str) -> FishBucket {
    FishBucket {
        item,
        actor,
        contents: Some(contents),
    }
}

/// Whether `item` is a bucket with a mob in it.
pub fn is_fish_bucket(item: &str) -> bool {
    FISH_BUCKETS.iter().any(|bucket| bucket.item == item)
}

/// A bucket's sound, at the player's feet, after the water it took or left.
fn play(world: &mut World, player: Entity, verb: &str, bucket: &FishBucket) {
    crate::server::game::blocks::together::tell(world);
    if let Some(contents) = bucket.contents
        && let Some(eye) = world.get::<Position>(player).map(|p| p.0)
    {
        crate::entity::mob::net::sound::play_level_sound(
            world,
            Some(player),
            eye - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
            &format!("bucket.{verb}.{contents}"),
            -1,
        );
    }
}

/// Whether the player's eye is close enough to touch `mob`.
fn in_reach(world: &World, player: Entity, mob: Entity) -> bool {
    let (Some(eye), Some(feet), Some(body)) = (
        world.get::<Position>(player).map(|p| p.0),
        world.get::<Position>(mob).map(|p| p.0),
        world.get::<PhysicsBody>(mob),
    ) else {
        return false;
    };
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    eye.is_finite()
        && eye.distance_squared(eye.clamp(aabb.min, aabb.max)) <= MELEE_REACH * MELEE_REACH
}

/// The name `mob` shows, if it has one.
fn shown_name(world: &World, mob: Entity) -> Option<String> {
    match world.get::<EntityMetadata>(mob)?.get(ids::NAME)? {
        DataItemEntryPayload::DataItemStringPayload(name) if !name.value.is_empty() => {
            Some(name.value.to_string())
        }
        _ => None,
    }
}

/// Give the player `full` for one of the water buckets `held` in its hotbar
/// `slot`; a creative player keeps that one. The fish is in `full` and
/// nowhere else, so a creative player gets it whatever it holds already, and
/// what does not fit is dropped at the player.
fn hand_over(world: &mut World, player: Entity, slot: u8, held: &ItemStack, full: ItemStack) {
    if world.get::<GameMode>(player) != Some(&GameMode::Creative) {
        let rest = held.grow(-1);
        if rest.is_empty() {
            set_slot(world, player, slot, full);
            return;
        }
        set_slot(world, player, slot, rest);
    }
    give_or_drop(world, player, full);
}

/// Whether `mob` lets itself be taken: a sulfur cube only when it is grown and
/// its block is not about to explode.
fn takeable(world: &World, mob: Entity, bucket: &FishBucket) -> bool {
    bucket.contents.is_some()
        || world.get::<Explode>(mob).is_none()
            && world
                .get::<EntityMetadata>(mob)
                .and_then(|metadata| appearance_id(metadata, ids::VARIANT))
                .is_some_and(|size| size > 1)
}

/// The bucket the player holds takes the living mob `target` when there is a
/// bucket for its kind. Returns whether it did; the mob is then gone.
pub fn take(world: &mut World, player: Entity, target: Entity) -> bool {
    let Some((slot, held)) = held(world, player).filter(|_| can_use(world, player)) else {
        return false;
    };
    let Some(bucket) = world.get::<MobKind>(target).and_then(|kind| {
        FISH_BUCKETS
            .iter()
            .find(|bucket| Some(bucket.actor) == kind.0.actor_type)
    }) else {
        return false;
    };
    if held.item_id() != bucket.taker()
        || !takeable(world, target, bucket)
        || !in_reach(world, player, target)
    {
        return false;
    }
    let (Some(stack), Some(record)) = (
        crate::server::game::world_stack(world, bucket.item, 1),
        bucket_record(world, target),
    ) else {
        return false;
    };
    let mut stack = with_item_tag(&stack, record);
    if let Some(name) = shown_name(world, target) {
        stack = with_custom_name(&stack, Some(&name));
    }
    hand_over(world, player, slot, &held, stack);
    play(world, player, "fill", bucket);
    // The lead it is on stays behind, whoever holds it.
    leash::release(world, target, None);
    world.despawn(target);
    true
}

/// What the fish bucket `stack` is.
fn of(stack: &ItemStack) -> Option<&'static FishBucket> {
    FISH_BUCKETS
        .iter()
        .find(|bucket| bucket.item == stack.item_id())
}

/// The water of the fish bucket `stack` goes into the first of `cells` that
/// takes it, and its mob with it; the sulfur cube, whose bucket has no water,
/// into the first with room for a block. Which one it was and what became of
/// the water; `None`, changing nothing, when no cell takes it or no such mob
/// can spawn.
pub(crate) fn pour(
    world: &mut World,
    stack: &ItemStack,
    cells: &[IVec3],
) -> Option<(IVec3, Poured)> {
    let bucket = of(stack)?;
    let actor = bucket.actor.name();
    world.get_resource::<MobRegistry>()?.get(actor)?;
    let (cell, poured) = cells.iter().find_map(|&cell| {
        if bucket.contents.is_none() {
            let block = Aabb::from_feet(cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5), 0.9, 0.9);
            return (!collides_with_blocks(&*world, block)).then_some((cell, Poured::Placed));
        }
        Some((cell, place_source(world, cell, LiquidKind::Water)?))
    })?;
    let feet = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    if let Some(mob) = release(world, actor, stack, feet) {
        world.entity_mut(mob).insert((Persistent, Exchanged));
        if let Some(name) = custom_name(stack) {
            name_mob(world, mob, &name, None);
        }
    }
    Some((cell, poured))
}

/// Empty the held fish bucket `stack` into the first of `cells` that takes
/// water. Returns `false`, changing nothing, when none does, the mob cannot
/// spawn or the player is dead.
pub fn empty(
    world: &mut World,
    player: Entity,
    slot: u8,
    stack: &ItemStack,
    cells: [IVec3; 2],
) -> bool {
    if !can_use(world, player) {
        return false;
    }
    let Some(empty) = crate::server::game::world_stack(world, "minecraft:bucket", 1) else {
        return false;
    };
    let Some((cell, poured)) = pour(world, stack, &cells) else {
        return false;
    };
    if poured == Poured::Evaporated {
        evaporate::fizz(world, cell);
    }
    if let Some(bucket) = of(stack) {
        play(world, player, "empty", bucket);
    }
    if world.get::<GameMode>(player) != Some(&GameMode::Creative) {
        set_slot(world, player, slot, empty);
    }
    true
}

/// The mob of `stack` at `feet`: the one it was filled with, or a new one
/// for a bucket no fish was taken with (`/give`, the creative inventory).
fn release(world: &mut World, actor: &str, stack: &ItemStack, feet: DVec3) -> Option<Entity> {
    if let Some(record) = item_tag(stack).filter(|tag| tag.0.contains_key("definitions")) {
        match release_bucketed(world, actor, &record, feet) {
            Ok(mob) => return Some(mob),
            Err(error) => {
                tracing::warn!(%actor, %error, "a bucket's mob record cannot be read; it holds a new one");
            }
        }
    }
    spawn_mob(world, actor, feet, 0.0, SpawnCause::Spawned)
        .inspect_err(|error| tracing::warn!(%actor, %error, "a bucket's mob cannot spawn"))
        .ok()
}
