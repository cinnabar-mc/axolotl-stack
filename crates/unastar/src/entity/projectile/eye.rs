//! Thrown eyes of ender (`minecraft:eye_of_ender_signal`).
//!
//! An eye points to the nearest stronghold, and this server's worlds have
//! none: it rises over its thrower, hangs there, and drops as an item or
//! shatters. No BDS capture of an eye exists yet; its flight, lifetime,
//! chance to shatter and the shattering's level event are public references
//! (Java Edition's eye, the published protocol).

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;

use super::ProjectileFlight;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{Position, Velocity};
use crate::entity::mob::constants::PLAYER_BOX_HEIGHT;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, spawn_item_drop};
use crate::item::ItemStack;

/// How far above where it was thrown from an eye wants to be.
const RISE: f64 = 8.0;
/// What an eye right under its goal keeps of its speed each tick, and how
/// hard it is drawn to its height.
const KEPT: f64 = 0.8;
const DRAW: f64 = 0.015;
/// Ticks an eye flies.
const LIFETIME: u64 = 80;
/// One eye in this many shatters instead of dropping.
const SHATTERS: u32 = 5;
/// `LevelEvent` of a shattering eye.
const SHATTERED: i32 = 2003;

/// A flying eye of ender.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ThrownEye {
    goal: f64,
    /// What it drops, unless it shatters.
    drops: Option<ItemStack>,
}

/// The height `eye` rises to and what it drops, for its saved record.
pub(crate) fn saved(world: &World, eye: Entity) -> Option<(f64, Option<&ItemStack>)> {
    let eye = world.get::<ThrownEye>(eye)?;
    Some((eye.goal, eye.drops.as_ref()))
}

/// Make a loaded `eye` fly on as it was saved.
pub(crate) fn restore(world: &mut World, eye: Entity, goal: f64, drops: Option<ItemStack>) {
    world.entity_mut(eye).insert(ThrownEye { goal, drops });
}

/// Throw one eye of `stack` from `player`; whether it flew.
pub fn throw(world: &mut World, player: Entity, stack: &ItemStack) -> bool {
    let Some(eyes) = world.get::<Position>(player).map(|eyes| eyes.0) else {
        return false;
    };
    let from = eyes + DVec3::Y * (PLAYER_BOX_HEIGHT / 2.0 - PLAYER_EYE_HEIGHT);
    let eye = match spawn_mob(
        world,
        ActorType::EyeOfEnderSignal.name(),
        from,
        0.0,
        SpawnCause::Spawned,
    ) {
        Ok(eye) => eye,
        Err(error) => {
            warn!(%error, "Throwing an eye of ender failed");
            return false;
        }
    };
    let shatters = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0..SHATTERS)
        == 0;
    let mut one = stack.clone();
    one.count = 1;
    world.entity_mut(eye).insert(ThrownEye {
        goal: from.y + RISE,
        drops: (!shatters).then_some(one),
    });
    record_spawn_state(world, eye, Some(false));
    true
}

/// System (exclusive): fly every eye one tick; one whose time is over drops
/// or shatters.
#[allow(clippy::type_complexity)]
pub fn tick_eyes(
    world: &mut World,
    eyes: &mut QueryState<(
        Entity,
        &ThrownEye,
        &ProjectileFlight,
        &mut Position,
        &mut Velocity,
    )>,
    mut over: Local<Vec<(Entity, DVec3)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (entity, eye, flight, mut position, mut velocity) in eyes.iter_mut(world) {
        position.0 += velocity.0;
        let up = if position.0.y < eye.goal { 1.0 } else { -1.0 };
        let kept = velocity.0.y * KEPT;
        velocity.0 = DVec3::Y * (kept + (up - kept) * DRAW);
        if now.saturating_sub(flight.launched_tick) > LIFETIME {
            over.push((entity, position.0));
        }
    }
    for (entity, at) in over.drain(..) {
        let drops = world
            .get::<ThrownEye>(entity)
            .and_then(|eye| eye.drops.clone());
        world.despawn(entity);
        match drops {
            Some(stack) => {
                spawn_item_drop(world, at, stack, None);
            }
            None => level_event(world, at, SHATTERED, 0),
        }
    }
}
