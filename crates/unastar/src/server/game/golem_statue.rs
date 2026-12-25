//! Copper golem statues: an oxidised copper golem that stands still becomes
//! one (`mob::ai::carry`), and an axe on a clean one gives the golem back.
//!
//! The block's actor (`CopperGolemStatue`, whose default BDS 1.26.51 sends
//! with every placed statue) holds the pose, 0 to 3, and the golem: its
//! `SaveData` is what a bucket would keep of the mob, and its name. A statue
//! that never was a golem has none and gives a new one. The flower is not
//! kept: it falls off when the golem turns.
//!
//! An empty hand turns the statue to its next pose (Minecraft Wiki: Bedrock
//! Edition asks for an empty hand). It ages, waxes and is scraped like other
//! copper ([`super::copper`]) and stays the same statue.
//!
//! A broken statue drops as an item that keeps the pose and the golem, and gives
//! them to the statue placed from it. A comparator reads the pose, 1 to 4 (both
//! after public reference, not measured).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use zuri_nbt::{NBTTag, tag};

use super::block_actors::{self, broadcast, data_packet, default_compound, int, string};
use super::blocks::{block_at, set_block};
use super::copper;
use super::items::world_stack;
use crate::command::context::name_tag;
use crate::entity::EntityRandom;
use crate::entity::components::Rotation;
use crate::entity::mob::components::SelfEvent;
use crate::entity::mob::events::fire_named;
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::persistence::{bucket_record, mark_exchanged, release_bucketed};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::item::user_data::{MAX_SHOWN_BYTES, fits};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::{BlockChanged, ChunkData};

const GOLEM: &str = "minecraft:copper_golem";
/// The one statue BDS's block actor was recorded of
/// (`block_actor_defaults.json`).
const RECORDED: &str = "minecraft:copper_golem_statue";
/// What the names of the eight statues end with.
const STATUE: &str = "copper_golem_statue";
const FACING: &str = "minecraft:cardinal_direction";
/// The golem's flower, in its saved properties.
const HAS_FLOWER: &str = "minecraft:has_flower";
const POSES: i32 = 4;

/// The block ids of the statues.
static STATUES: LazyLock<HashSet<u32>> = LazyLock::new(|| {
    BlockRegistry::vanilla()
        .iter()
        .filter(|entry| entry.string_id.ends_with(STATUE))
        .map(|entry| entry.id)
        .collect()
});

/// Statues whose block changed since the last tick: a client drops the actor
/// of a block that changes.
#[derive(Resource, Debug, Default)]
pub(crate) struct Changed(Vec<IVec3>);

/// Add what statues need to a server's world.
pub(crate) fn install(world: &mut World) {
    world.init_resource::<Changed>();
    world.add_observer(note_change);
}

fn entry(state: u32) -> Option<&'static BlockEntry> {
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .filter(|entry| STATUES.contains(&entry.id))
}

/// The block whose recorded actor `block` gets when it is placed.
/// [INFERENCE] The other seven statues get that of the clean one: it says
/// nothing of the copper's age or wax.
pub(super) fn recorded_as(block: &str) -> &str {
    if block.ends_with(STATUE) {
        RECORDED
    } else {
        block
    }
}

/// The statue at `pos` and its state.
fn statue_at(world: &World, pos: IVec3) -> Option<(&'static BlockEntry, u32)> {
    let state = block_at(world, (pos.x, pos.y, pos.z))?;
    Some((entry(state)?, state))
}

fn note_change(change: On<BlockChanged>, mut changed: ResMut<Changed>) {
    let change = change.event();
    if change.old_block != change.new_block
        && entry(change.new_block).is_some()
        && entry(change.old_block).is_some()
    {
        changed.0.push(change.block_pos);
    }
}

/// System (exclusive): send the actors of the statues that changed again.
pub(crate) fn resend_changed(world: &mut World) {
    for pos in std::mem::take(&mut world.resource_mut::<Changed>().0) {
        block_actors::resend(world, pos);
    }
}

/// The actor of the statue at `pos` when its block, `old`, is about to become
/// `new`, another statue: the chunk drops an actor whose block changes.
pub(super) fn actor_kept(
    world: &World,
    chunk: Entity,
    pos: IVec3,
    old: u32,
    new: u32,
) -> Option<BlockEntity> {
    if old == new || entry(old).is_none() || entry(new).is_none() {
        return None;
    }
    let actors = world.get::<ChunkData>(chunk)?.inner.block_entities();
    actors
        .iter()
        .find(|actor| actor.position() == pos.to_array())
        .cloned()
}

/// The actor of the statue `statue` at `pos`; a new one if it has none.
fn actor(world: &World, statue: &BlockEntry, pos: IVec3) -> Option<tag::Compound> {
    block_actors::read(world, pos).or_else(|| default_compound(&statue.string_id, pos))
}

fn store(world: &mut World, pos: IVec3, actor: tag::Compound) {
    if let Some(stored) = block_actors::write(world, pos, actor) {
        broadcast(world, pos, &data_packet(pos, &stored), None);
    }
}

fn pose(actor: &tag::Compound) -> i32 {
    match actor.0.get("Pose") {
        Some(NBTTag::Int(pose)) => pose.0.rem_euclid(POSES),
        _ => 0,
    }
}

/// What a comparator reads from the statue at `pos`.
pub(crate) fn comparator_signal(world: &World, pos: IVec3) -> Option<u8> {
    let (statue, _) = statue_at(world, pos)?;
    let pose = pose(&actor(world, statue, pos)?);
    u8::try_from(pose + 1).ok()
}

/// The item the statue at `pos` drops as; `None` for one that stands as a new one
/// does.
pub(crate) fn item(world: &World, pos: IVec3) -> Option<ItemStack> {
    let (statue, _) = statue_at(world, pos)?;
    let actor = block_actors::read(world, pos)?;
    let golem = saved_golem(&actor).and_then(|_| actor.0.get("Actor"));
    let pose = pose(&actor);
    if golem.is_none() && pose == 0 {
        return None;
    }
    let mut kept: HashMap<String, NBTTag> = HashMap::from([("Pose".to_owned(), int(pose))]);
    if let Some(golem) = golem {
        kept.insert("Actor".to_owned(), golem.clone());
    }
    let item = world_stack(world, &statue.string_id, 1)?;
    try_with_item_tag(&item, &tag::Compound(kept)).ok()
}

/// The actor of a statue `player` just placed takes over what its item keeps. A
/// client can make an item up: only a golem is let out of one ([`revive`]), and no
/// more data is kept than anybody may be sent.
pub(crate) fn dress(world: &World, player: Entity, block: &BlockEntry, actor: &mut tag::Compound) {
    let held = super::item_use::held(world, player).map(|(_, held)| held);
    let kept = held.filter(|held| {
        entry(block.default_state_id).is_some()
            && held.item_id() == block.string_id
            && held.nbt().is_some_and(|data| fits(data, MAX_SHOWN_BYTES))
    });
    let Some(kept) = kept.as_ref().and_then(item_tag) else {
        return;
    };
    actor.0.insert("Pose".into(), int(pose(&kept)));
    if saved_golem(&kept).is_some()
        && let Some(golem) = kept.0.get("Actor")
    {
        actor.0.insert("Actor".into(), golem.clone());
    }
}

fn set_pose(world: &mut World, pos: IVec3, next: impl FnOnce(i32) -> i32) -> bool {
    let Some(mut actor) = statue_at(world, pos).and_then(|(statue, _)| actor(world, statue, pos))
    else {
        return false;
    };
    let next = next(pose(&actor)).rem_euclid(POSES);
    actor.0.insert("Pose".into(), int(next));
    store(world, pos, actor);
    true
}

/// A player clicked `pos`: an empty hand turns a statue to its next pose.
pub(super) fn used(world: &mut World, player: Entity, pos: IVec3) -> Option<bool> {
    statue_at(world, pos)?;
    super::block_use::held_id(world, player)
        .is_none()
        .then(|| set_pose(world, pos, |pose| pose + 1))
        .map(|_| false)
}

/// The statue at `pos` strikes a random pose (`minecraft:randomize_pose`).
pub(crate) fn strike_a_pose(world: &mut World, pos: IVec3) {
    let pose = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0..POSES);
    set_pose(world, pos, |_| pose);
}

/// The statue at `pos` takes `mob` in (`minecraft:serialize_entity`); the mob
/// hears that it did.
pub(crate) fn take_in(world: &mut World, pos: IVec3, mob: Entity) {
    let Some(mut statue) = statue_at(world, pos).and_then(|(statue, _)| actor(world, statue, pos))
    else {
        return;
    };
    let (Some(mut saved), Some(identifier)) = (
        bucket_record(world, mob),
        world
            .get::<MobKind>(mob)
            .map(|kind| kind.0.identifier.clone()),
    ) else {
        return;
    };
    if let Some(NBTTag::Compound(properties)) = saved.0.get_mut("properties") {
        properties.0.remove(HAS_FLOWER);
    }
    if let Some(name) = name_tag(world, mob) {
        saved.0.insert("CustomName".into(), string(&name));
    }
    let golem: HashMap<String, NBTTag> = HashMap::from([
        (
            "ActorIdentifier".to_owned(),
            string(&format!("{identifier}<>")),
        ),
        ("SaveData".to_owned(), NBTTag::Compound(saved)),
    ]);
    statue
        .0
        .insert("Actor".into(), NBTTag::Compound(tag::Compound(golem)));
    store(world, pos, statue);
    let event = SelfEvent("minecraft:serialize_entity_succeeded".into());
    fire_named(world, mob, &event, None, "serialize_entity");
}

/// What a statue kept of its golem, if it was one.
fn saved_golem(actor: &tag::Compound) -> Option<&tag::Compound> {
    let NBTTag::Compound(golem) = actor.0.get("Actor")? else {
        return None;
    };
    match golem.0.get("SaveData")? {
        NBTTag::Compound(saved) if saved.0.contains_key("definitions") => Some(saved),
        _ => None,
    }
}

/// The yaw of a golem that turned into a statue facing `direction`.
fn yaw_of(direction: &str) -> f32 {
    match direction {
        "west" => 90.0,
        "north" => 180.0,
        "east" => -90.0,
        _ => 0.0,
    }
}

/// An axe on the statue at `pos`, unwaxed and without oxidation, gives the
/// golem back in its place. Whether it did.
pub(super) fn revive(world: &mut World, pos: IVec3) -> bool {
    let Some((statue, state)) =
        statue_at(world, pos).filter(|(statue, _)| copper::age(statue.id) == Some(0))
    else {
        return false;
    };
    let kept = actor(world, statue, pos);
    let saved = kept.as_ref().and_then(saved_golem);
    let feet = pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let yaw = match statue.state_value(state, FACING) {
        Some(StateValue::Str(direction)) => yaw_of(direction),
        _ => 0.0,
    };
    let restored = saved.and_then(|saved| {
        release_bucketed(world, GOLEM, saved, feet)
            .inspect_err(|error| tracing::warn!(%error, ?pos, "a statue's golem cannot be read"))
            .ok()
    });
    // The golem comes first: if it cannot, the statue stays.
    let golem = match restored {
        Some(golem) => golem,
        None => match spawn_mob(world, GOLEM, feet, yaw, SpawnCause::Spawned) {
            Ok(golem) => golem,
            Err(error) => {
                tracing::warn!(%error, "a statue's golem cannot spawn");
                return false;
            }
        },
    };
    // It took the place of a block: both are saved in one tick.
    mark_exchanged(world, golem);
    if let Some(mut rotation) = world.get_mut::<Rotation>(golem) {
        rotation.yaw = yaw;
        rotation.head_yaw = yaw;
    }
    if let Some(NBTTag::String(name)) = saved.and_then(|saved| saved.0.get("CustomName")) {
        name_mob(world, golem, &name.0, None);
    }
    let event = SelfEvent("minecraft:from_serialized_entity".into());
    fire_named(world, golem, &event, None, "statue");
    set_block(world, pos, BlockId::AIR.0, false);
    true
}

#[cfg(test)]
mod tests;
