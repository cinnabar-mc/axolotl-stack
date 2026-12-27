//! The skeleton trap (`minecraft:behavior.skeleton_horse_trap`): a skeleton
//! horse a thunderstorm left behind. When a player comes near, lightning
//! strikes, the horse is gone, and four skeletons on skeleton horses are there.
//!
//! The packs give the radius, how long the trap waits, and the
//! `minecraft:spring_trap` event of the horse and of the skeleton, which makes
//! both immune to lightning. What happens besides is as 18 traps of BDS 1.26.71
//! sprang (docs/research/mounts-bds-1.26.71.md), and so is how often a storm
//! leaves one ([`TRAP_CHANCE`]).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::enchanting::select_enchantments;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Health, Player, Position, Velocity};
use crate::entity::mob::combat::ranged::gaussian;
use crate::entity::mob::components::mount::SkeletonTrap;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};
use crate::entity::riding::jockeys::spawn_rider;
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::item::enchanting::item_enchanting;
use crate::server::game::world_stack;
use crate::world::regional_difficulty::regional_difficulty;
use crate::world::rules::GameRules;
use crate::world::weather::lightning;

/// The event that springs the trap, of the horse and of its rider.
const SPRING: &str = "minecraft:spring_trap";
/// The event that makes a skeleton horse a trap.
const SET: &str = "minecraft:set_trap";
/// The horsemen that take the trap's place.
const HORSEMEN: usize = 4;
/// They are thrown apart from one spot: a gaussian times this along x and z,
/// in blocks a tick (72 horses of BDS 1.26.71 went off by 0.51 on average, one
/// by 1.45).
const SPREAD: f64 = 0.5;
const HELMET: &str = "minecraft:iron_helmet";
/// The levels their bows and the helmets they are given are enchanted with, on
/// normal and on hard difficulty. Fitted to the 72 bows of 18 traps: up to 16
/// or up to 22 fit worse.
const ENCHANTING: std::ops::RangeInclusive<i32> = 5..=19;
/// The chance that a natural strike leaves a trap, per point of regional
/// difficulty. BDS 1.26.71 left 32 with 1,152 strikes on hard (2.6 % by this)
/// and 16 with 1,168 on normal (1.6 %); twice as many, which is Java Edition's
/// rule, is out of the question. Provisional: that it goes by the regional
/// difficulty, not by the difficulty alone.
const TRAP_CHANCE: f32 = 0.005;

/// System (exclusive): spring the traps a player came near, and take away the
/// ones that waited too long.
pub fn tick_traps(
    world: &mut World,
    traps: &mut QueryState<(Entity, &SkeletonTrap, &Position), Without<Dead>>,
    players: &mut QueryState<(&Position, &GameMode, Option<&Health>), With<Player>>,
    mut sprung: Local<Vec<Entity>>,
    mut over: Local<Vec<Entity>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (horse, trap, position) in traps.iter(world) {
        let near = |(eye, mode, health): (&Position, &GameMode, Option<&Health>)| {
            *mode != GameMode::Spectator
                && !health.is_some_and(Health::is_dead)
                && eye.0.distance(position.0) <= trap.radius
        };
        if players.iter(world).any(near) {
            sprung.push(horse);
        } else if now >= trap.until_tick {
            over.push(horse);
        }
    }
    for horse in over.drain(..) {
        world.despawn(horse);
    }
    for horse in sprung.drain(..) {
        spring(world, horse);
    }
}

fn spring(world: &mut World, trap: Entity) {
    let Some(feet) = world.get::<Position>(trap).map(|position| position.0) else {
        return;
    };
    world.despawn(trap);
    // Seen and heard; it hurts nobody and lights nothing.
    lightning::flash(world, feet);
    for _ in 0..HORSEMEN {
        let horse = reference(ActorType::SkeletonHorse);
        match spawn_mob_as(world, &horse, feet, 0.0, SpawnCause::Spawned) {
            Ok(horse) => {
                seat_skeleton(world, horse);
                world.entity_mut(horse).insert(Persistent);
                throw(world, horse);
            }
            Err(error) => warn!(%error, "a skeleton trap's horse could not be spawned"),
        }
    }
}

fn reference(actor: ActorType) -> ActorReference {
    ActorReference {
        identifier: Arc::from(actor.name()),
        event: Some(Arc::from(SPRING)),
    }
}

/// A skeleton on `horse`: its bow is enchanted, and so is the helmet it gets
/// unless it already wears one.
fn seat_skeleton(world: &mut World, horse: Entity) {
    let Some(skeleton) = spawn_rider(world, horse, &reference(ActorType::Skeleton)) else {
        return;
    };
    let mut equipment = world
        .entity_mut(skeleton)
        .take::<MobEquipment>()
        .unwrap_or_default();
    let bow = equipment.get(GearSlot::Mainhand).clone();
    if let Some(bow) = enchanted(world, &bow) {
        equipment.set(GearSlot::Mainhand, bow, false);
    }
    if equipment.get(GearSlot::Head).is_empty()
        && let Some(helmet) = world_stack(world, HELMET, 1)
    {
        let helmet = enchanted(world, &helmet).unwrap_or(helmet);
        equipment.set(GearSlot::Head, helmet, false);
    }
    world.entity_mut(skeleton).insert((Persistent, equipment));
}

/// `stack` with the enchantments of a horseman's gear; `None` for what takes
/// none.
fn enchanted(world: &mut World, stack: &ItemStack) -> Option<ItemStack> {
    let facts = item_enchanting(stack.item()?)?;
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let level = rng.gen_range(ENCHANTING);
    let added = select_enchantments(facts, level, false, rng);
    Some(with_enchantments(stack, added))
}

/// The horsemen start in different directions.
fn throw(world: &mut World, horse: Entity) {
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let away = DVec3::new(gaussian(rng), 0.0, gaussian(rng)) * SPREAD;
    if let Some(mut velocity) = world.get_mut::<Velocity>(horse) {
        velocity.0 += away;
    }
}

/// A storm's lightning is about to strike at `at`: now and then it leaves a
/// trap there and only flashes. Whether it did.
pub fn left_by_storm(world: &mut World, at: DVec3, rng: &mut impl Rng) -> bool {
    let spawning = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.do_mob_spawning);
    let chance = regional_difficulty(world) * TRAP_CHANCE;
    if !spawning || rng.r#gen::<f32>() >= chance {
        return false;
    }
    let reference = ActorReference {
        identifier: Arc::from(ActorType::SkeletonHorse.name()),
        event: Some(Arc::from(SET)),
    };
    match spawn_mob_as(world, &reference, at, 0.0, SpawnCause::Spawned) {
        Ok(_) => {
            lightning::flash(world, at);
            true
        }
        Err(error) => {
            warn!(%error, "a storm's skeleton trap could not be spawned");
            false
        }
    }
}
