//! Thrown eyes of ender (`minecraft:eye_of_ender_signal`).
//!
//! An eye flies towards the nearest stronghold and rises: it wants to be 12
//! blocks along the way and 8 up, or, nearer than that, at the stronghold's place
//! deep below. Then it drops as an item or shatters. Where a world has no
//! stronghold (a flat one, a Bedrock-style one, another dimension) it only rises.
//! No BDS capture of an eye exists yet; its flight, lifetime, chance to shatter
//! and the shattering's level event are public references (Java Edition's eye, the
//! published protocol).
//!
//! The stronghold is looked for off the tick ([`Strongholds`]), one search at a
//! time, and what was found is remembered. Until it is, the eye rises.

use std::collections::VecDeque;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use tokio::sync::oneshot;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;

use super::ProjectileFlight;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{Position, Rotation, Velocity};
use crate::entity::mob::constants::PLAYER_BOX_HEIGHT;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, spawn_item_drop};
use crate::item::ItemStack;
use crate::world::ecs::{ChunkManager, world_to_chunk_coords};
use crate::world::generator::Generator;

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

/// How far along the way an eye wants to be.
const ALONG: f64 = 12.0;
/// How fast it gains on that, and what it keeps of its speed when it is there.
const GAIN: f64 = 0.0025;
/// The places whose nearest stronghold is remembered.
const REMEMBERED: usize = 64;
/// A search samples biomes, as the generation workers do.
const SEARCH_STACK: usize = 16 * 1024 * 1024;

type Chunk = (i32, i32);

/// The nearest strongholds, by the chunk an eye was thrown in.
#[derive(Resource, Default)]
pub struct Strongholds {
    known: VecDeque<(Chunk, Option<Chunk>)>,
    running: Option<(Chunk, oneshot::Receiver<Option<Chunk>>)>,
}

impl Strongholds {
    /// The nearest stronghold to `from`, once it is known. Starts looking for it
    /// when nothing else is looked for.
    fn nearest(&mut self, from: Chunk, generator: &Arc<dyn Generator>) -> Option<Option<Chunk>> {
        self.take_answer();
        if let Some((_, found)) = self.known.iter().find(|(chunk, _)| *chunk == from) {
            return Some(*found);
        }
        if self.running.is_none() {
            let (answer, receiver) = oneshot::channel();
            let generator = Arc::clone(generator);
            let thread = std::thread::Builder::new()
                .name("unastar-stronghold".into())
                .stack_size(SEARCH_STACK)
                .spawn(move || {
                    let found = generator.nearest_stronghold(from.0 * 16 + 8, from.1 * 16 + 8);
                    let _ = answer.send(found);
                });
            if let Err(error) = thread {
                warn!(%error, "Looking for a stronghold failed");
                return Some(None);
            }
            self.running = Some((from, receiver));
        }
        None
    }

    /// As if the nearest stronghold to `from` had been found.
    #[cfg(test)]
    pub(crate) fn knowing(from: Chunk, found: Chunk) -> Self {
        Self {
            known: VecDeque::from([(from, Some(found))]),
            running: None,
        }
    }

    fn take_answer(&mut self) {
        let Some((from, answer)) = &mut self.running else {
            return;
        };
        let found = match answer.try_recv() {
            Ok(found) => found,
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => None,
        };
        if self.known.len() == REMEMBERED {
            self.known.pop_front();
        }
        self.known.push_back((*from, found));
        self.running = None;
    }
}

/// A flying eye of ender.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ThrownEye {
    /// Where it was thrown.
    from: DVec3,
    /// Where it wants to be; over where it was thrown until that is known.
    goal: DVec3,
    /// It waits for a stronghold to be found.
    asks: bool,
    /// What it drops, unless it shatters.
    drops: Option<ItemStack>,
}

/// The height `eye` rises to and what it drops, for its saved record.
pub(crate) fn saved(world: &World, eye: Entity) -> Option<(f64, Option<&ItemStack>)> {
    let eye = world.get::<ThrownEye>(eye)?;
    Some((eye.goal.y, eye.drops.as_ref()))
}

/// Make a loaded `eye` fly on as it was saved: to the height `goal`, and from
/// where it is now towards the stronghold it asks for again.
pub(crate) fn restore(world: &mut World, eye: Entity, goal: f64, drops: Option<ItemStack>) {
    let at = world.get::<Position>(eye).map_or(DVec3::ZERO, |at| at.0);
    world.entity_mut(eye).insert(ThrownEye {
        from: at.with_y(goal - RISE),
        goal: at.with_y(goal),
        asks: true,
        drops,
    });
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
        from,
        goal: from + DVec3::Y * RISE,
        asks: true,
        drops: (!shatters).then_some(one),
    });
    record_spawn_state(world, eye, Some(false));
    let yaw = world.get::<Rotation>(player).map_or(0.0, |look| look.yaw);
    super::launch::hear_throw(world, player, eyes, yaw);
    true
}

/// Gives the eyes that wait for one the stronghold they fly to, if it is known.
fn direct(world: &mut World, eyes: &mut QueryState<&mut ThrownEye>) {
    if !eyes.iter(world).any(|eye| eye.asks) {
        return;
    }
    let Some(generator) = world
        .get_resource::<ChunkManager>()
        .map(|manager| Arc::clone(manager.pipeline().generator()))
    else {
        return;
    };
    let mut strongholds = std::mem::take(&mut *world.get_resource_or_init::<Strongholds>());
    for mut eye in eyes.iter_mut(world).filter(|eye| eye.asks) {
        let block = eye.from.floor().as_ivec3();
        let Some(found) = strongholds.nearest(world_to_chunk_coords(block.x, block.z), &generator)
        else {
            continue;
        };
        eye.asks = false;
        if let Some((x, z)) = found {
            eye.goal = goal(eye.from, x * 16, z * 16);
        }
    }
    *world.resource_mut::<Strongholds>() = strongholds;
}

/// Where an eye thrown at `from` wants to be for a stronghold at this column.
fn goal(from: DVec3, x: i32, z: i32) -> DVec3 {
    let there = DVec3::new(f64::from(x), 0.0, f64::from(z));
    let way = (there - from).with_y(0.0);
    let far = way.length();
    if far > ALONG {
        from + way / far * ALONG + DVec3::Y * RISE
    } else {
        there
    }
}

/// The velocity after one tick of an eye at `at` that wants to be at `goal`.
fn steer(at: DVec3, velocity: DVec3, goal: DVec3) -> DVec3 {
    let way = (goal - at).with_y(0.0);
    let far = way.length();
    let level = velocity.with_y(0.0).length();
    let mut speed = level + (far - level) * GAIN;
    let mut rise = velocity.y;
    if far < 1.0 {
        speed *= KEPT;
        rise *= KEPT;
    }
    let up = if at.y < goal.y { 1.0 } else { -1.0 };
    let along = way.try_normalize().unwrap_or(DVec3::ZERO) * speed;
    along.with_y(rise + (up - rise) * DRAW)
}

/// System (exclusive): fly every eye one tick; one whose time is over drops
/// or shatters.
#[allow(clippy::type_complexity)]
pub fn tick_eyes(
    world: &mut World,
    eyes: &mut QueryState<
        (
            Entity,
            &ThrownEye,
            &ProjectileFlight,
            &mut Position,
            &mut Velocity,
        ),
        Without<crate::entity::births::Newborn>,
    >,
    asking: &mut QueryState<&mut ThrownEye>,
    mut over: Local<Vec<(Entity, DVec3)>>,
) {
    let now = world.resource::<TickCounter>().current;
    direct(world, asking);
    for (entity, eye, flight, mut position, mut velocity) in eyes.iter_mut(world) {
        position.0 += velocity.0;
        velocity.0 = steer(position.0, velocity.0, eye.goal);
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
