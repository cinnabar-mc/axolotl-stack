//! The push a firework rocket gives a gliding player.
//!
//! Measured on BDS 1.26.51 (`item_use/testdata/bds-rockets.jsonl`: two
//! rockets used in one glide, with 114 ticks of corrections BDS sent its
//! simulated player): the player's client gets `MovementEffect` `GlideBoost`
//! with the rocket's lifetime in ticks and its latest input tick, and as many
//! of its next inputs are boosted. In a boosted input the velocity goes
//! halfway to 1.5 times the look and gains a tenth of the look, after the
//! glide's steering and before its drag. Played back from one correction,
//! that rule meets the 19 later ones within 0.0001 blocks a tick.
//!
//! The server simulates each player's movement on its own copy
//! (`player_life::authority`) and corrects a client that moves otherwise. The
//! copy's glide knows no boost, so this module hands it the velocity from
//! which its plain glide ends where BDS's boosted one does ([`boosted`]). The
//! velocity it starts from is the copy's own move, not what the client
//! reports.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{ActorRuntimeId, EnumsMovementEffectType};
use jolyne::valentine::{McpePacket, MovementEffectPacket};

use super::launch::view_direction;
use crate::entity::components::{
    PlayerInput, PlayerSession, PlayerState, Position, RuntimeEntityId, input_tick_of,
};
use crate::entity::player_life::Dead;
use crate::entity::player_life::authority::PlayerMotion;

/// The share of the velocity a boosted input keeps, and what it gains along
/// the look: a tenth, and half of 1.5.
const KEPT: f64 = 0.5;
const GAINED: f64 = 0.1 + 0.5 * 1.5;
/// The fastest a boosted input can start from, per axis: a fall's terminal
/// 3.92 a tick. What the client reported is cut to it; a copy that moved
/// farther did not glide there.
const FASTEST: f64 = 4.0;

/// The glide's constants (`unastar_rules::movement`, whose step the tests
/// hold [`boosted`] against).
const GRAVITY: f64 = 0.08;
const LIFT: f64 = 0.75;

/// A glide being pushed by a rocket.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct GlideBoost {
    /// Boosted inputs still to come.
    left: u64,
    /// The input tick and the position (the eyes) the boost last saw.
    tick: i64,
    eyes: DVec3,
}

/// The glide's steering of `velocity` for the look vector `look` at `pitch`
/// degrees: its step before the drag.
fn steer(velocity: DVec3, look: DVec3, pitch: f32) -> DVec3 {
    let mut v = velocity;
    let speed = v.x.hypot(v.z);
    let level = look.x.hypot(look.z);
    let pitch = f64::from(pitch).to_radians();
    let lift = pitch.cos() * pitch.cos();
    v.y += (LIFT * lift - 1.0) * GRAVITY;
    if level <= 0.0 {
        return v;
    }
    let ahead = DVec3::new(look.x, 0.0, look.z) / level;
    if v.y < 0.0 {
        let gain = v.y * -0.1 * lift;
        v += ahead * gain + DVec3::Y * gain;
    }
    if pitch < 0.0 {
        let climb = speed * -pitch.sin() * 0.04;
        v += DVec3::Y * climb * 3.2 - ahead * climb;
    }
    v.x += (ahead.x * speed - v.x) * 0.1;
    v.z += (ahead.z * speed - v.z) * 0.1;
    v
}

/// The velocity whose next plain glide ends like BDS's boosted glide from
/// `velocity`, looking at `yaw` and `pitch` (degrees).
pub(crate) fn boosted(velocity: DVec3, yaw: f32, pitch: f32) -> DVec3 {
    let look = view_direction(yaw, pitch);
    let wanted = steer(velocity, look, pitch) * KEPT + look * GAINED;
    // The steering changes a velocity little, so taking off what it adds
    // closes in on the velocity it turns into `wanted`.
    let mut before = wanted;
    for _ in 0..12 {
        before += wanted - steer(before, look, pitch);
    }
    before
}

/// Boost `player`'s glide for its next `ticks` inputs and tell its client. A
/// second rocket starts the time over; it does not push twice as hard.
pub(super) fn start(world: &mut World, player: Entity, ticks: u64) {
    let (Some(input), Some(eyes)) = (
        world.get::<PlayerInput>(player),
        world.get::<Position>(player).map(|eyes| eyes.0),
    ) else {
        return;
    };
    let velocity = input
        .velocity
        .clamp(DVec3::splat(-FASTEST), DVec3::splat(FASTEST));
    let boost = GlideBoost {
        left: ticks,
        tick: input.tick,
        eyes,
    };
    if let (Some(session), Some(runtime_id)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeEntityId>(player),
    ) {
        let _ = session.send(McpePacket::from(MovementEffectPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id.0 as u64,
            },
            effect_id: EnumsMovementEffectType::GlideBoost,
            effect_duration: i32::try_from(ticks).unwrap_or(i32::MAX),
            tick: input_tick_of(world, player),
        }));
    }
    world.entity_mut(player).insert(boost);
    push(world, player, velocity);
}

/// Hand the server's copy of `player` the velocity its next, boosted input
/// starts from.
fn push(world: &mut World, player: Entity, velocity: DVec3) {
    let Some(look) = world
        .get::<crate::entity::components::Rotation>(player)
        .copied()
    else {
        return;
    };
    if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
        motion.pushed(boosted(velocity, look.yaw, look.pitch));
    }
}

/// System (exclusive, after this tick's inputs moved the players): boost the
/// next input of every pushed glide, until the rocket is spent, the glide
/// ends or something else moved the player (a teleport).
#[allow(clippy::type_complexity)]
pub fn tick_boosts(
    world: &mut World,
    players: &mut QueryState<(
        Entity,
        &GlideBoost,
        &PlayerInput,
        &PlayerState,
        &Position,
        Has<Dead>,
    )>,
    mut due: Local<Vec<(Entity, Option<(GlideBoost, DVec3)>)>>,
) {
    for (player, boost, input, state, eyes, dead) in players.iter(world) {
        if dead || !state.gliding {
            due.push((player, None));
            continue;
        }
        let Ok(inputs @ 1..) = u64::try_from(input.tick.saturating_sub(boost.tick)) else {
            // No input since: the last push still waits for one.
            continue;
        };
        let next = GlideBoost {
            left: boost.left.saturating_sub(inputs),
            tick: input.tick,
            eyes: eyes.0,
        };
        let velocity = (eyes.0 - boost.eyes) / inputs as f64;
        let glided = velocity.abs().max_element() <= FASTEST;
        due.push((
            player,
            (glided && next.left > 0).then_some((next, velocity)),
        ));
    }
    for (player, boost) in due.drain(..) {
        match boost {
            Some((boost, velocity)) => {
                world.entity_mut(player).insert(boost);
                push(world, player, velocity);
            }
            None => {
                world.entity_mut(player).remove::<GlideBoost>();
            }
        }
    }
}
