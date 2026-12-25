//! The skeleton trap (`minecraft:behavior.skeleton_horse_trap`): a skeleton
//! horse a thunderstorm left behind. When a player comes near, lightning
//! strikes, and four skeletons on skeleton horses are there.
//!
//! The packs give the radius, how long the trap waits, and the
//! `minecraft:spring_trap` event of the horse and of the skeleton, which makes
//! both immune to lightning. What happens besides, and how often a storm
//! leaves a trap, is Java Edition's: provisional.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::ActorComponent;
use unastar_data::actor_identifiers::ActorType;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Health, Player, Position, Velocity};
use crate::entity::definition::{GroupChange, queue_group_change};
use crate::entity::mob::components::mount::SkeletonTrap;
use crate::entity::mob::events::fire_event;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::mob::{ActorReference, MobKind, SpawnCause, spawn_mob_as};
use crate::entity::riding::jockeys::spawn_rider;
use crate::server::game::world_stack;
use crate::world::regional_difficulty::regional_difficulty;
use crate::world::rules::GameRules;
use crate::world::weather::lightning;

/// The event that springs the trap, of the horse and of its rider.
const SPRING: &str = "minecraft:spring_trap";
/// The event that makes a skeleton horse a trap.
const SET: &str = "minecraft:set_trap";
/// Horsemen that come besides the one on the trap.
const COMPANIONS: usize = 3;
/// How far apart they start, in blocks a tick.
const SPREAD: f64 = 0.55;
const HELMET: &str = "minecraft:iron_helmet";
/// The chance that a natural strike leaves a trap, per point of regional
/// difficulty.
const TRAP_CHANCE: f32 = 0.01;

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

fn spring(world: &mut World, horse: Entity) {
    let Some(feet) = world.get::<Position>(horse).map(|position| position.0) else {
        return;
    };
    disarm(world, horse);
    let event = world
        .get::<MobKind>(horse)
        .and_then(|kind| kind.0.events.event(SPRING));
    if let Some(event) = event
        && let Err(error) = fire_event(world, horse, &event, None)
    {
        warn!(%error, "a skeleton trap's event failed");
    }
    // Seen and heard; it hurts nobody and lights nothing.
    lightning::flash(world, feet);
    seat_skeleton(world, horse);
    for _ in 0..COMPANIONS {
        let horse = reference(ActorType::SkeletonHorse);
        match spawn_mob_as(world, &horse, feet, 0.0, SpawnCause::Spawned) {
            Ok(companion) => {
                seat_skeleton(world, companion);
                world.entity_mut(companion).insert(Persistent);
                push(world, companion);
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

/// The trap goes off once: its component group goes, also from the mob's
/// record.
fn disarm(world: &mut World, horse: Entity) {
    world.entity_mut(horse).remove::<SkeletonTrap>();
    let Some(kind) = world.get::<MobKind>(horse).map(|kind| Arc::clone(&kind.0)) else {
        return;
    };
    let name = ActorComponent::BehaviorSkeletonHorseTrap.name();
    let groups = &kind.source.component_groups;
    for (group, _) in groups.iter().filter(|(_, body)| body.contains_key(name)) {
        if let Some(group) = kind.definition.group(group) {
            queue_group_change(world, horse, GroupChange::Remove(group))
                .expect("the group comes from the mob's own definition");
        }
    }
}

/// A skeleton with a helmet on `horse`.
fn seat_skeleton(world: &mut World, horse: Entity) {
    let Some(skeleton) = spawn_rider(world, horse, &reference(ActorType::Skeleton)) else {
        return;
    };
    let Some(helmet) = world_stack(world, HELMET, 1) else {
        return;
    };
    let mut skeleton = world.entity_mut(skeleton);
    skeleton.insert(Persistent);
    let mut equipment = skeleton.take::<MobEquipment>().unwrap_or_default();
    if equipment.get(GearSlot::Head).is_empty() {
        equipment.set(GearSlot::Head, helmet, false);
    }
    skeleton.insert(equipment);
}

/// The horsemen start in different directions.
fn push(world: &mut World, horse: Entity) {
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let away = DVec3::new(
        rng.gen_range(-SPREAD..=SPREAD),
        0.0,
        rng.gen_range(-SPREAD..=SPREAD),
    );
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
