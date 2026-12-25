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
//! copy's glide knows no boost, so before each boosted input the copy takes
//! the velocity from which its plain glide ends where BDS's boosted one does
//! ([`boosted`]). The copy counts the inputs itself and starts from its own
//! velocity: nothing the client reports makes a rocket faster.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{ActorRuntimeId, EnumsMovementEffectType};
use jolyne::valentine::{McpePacket, MovementEffectPacket};

use super::launch::view_direction;
use crate::entity::components::{PlayerSession, RuntimeEntityId, input_tick_of};
use crate::entity::player_life::authority::PlayerMotion;

/// The share of the velocity a boosted input keeps, and what it gains along
/// the look: a tenth, and half of 1.5.
const KEPT: f64 = 0.5;
const GAINED: f64 = 0.1 + 0.5 * 1.5;

/// The glide's constants (`unastar_rules::movement`, whose step the tests
/// hold [`boosted`] against).
const GRAVITY: f64 = 0.08;
const LIFT: f64 = 0.75;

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
pub(crate) fn boosted(velocity: [f32; 3], yaw: f32, pitch: f32) -> [f32; 3] {
    let [x, y, z] = velocity.map(f64::from);
    let look = view_direction(yaw, pitch);
    let wanted = steer(DVec3::new(x, y, z), look, pitch) * KEPT + look * GAINED;
    // The steering changes a velocity little, so taking off what it adds
    // closes in on the velocity it turns into `wanted`.
    let mut before = wanted;
    for _ in 0..12 {
        before += wanted - steer(before, look, pitch);
    }
    before.as_vec3().to_array()
}

/// Boost `player`'s glide for its next `ticks` inputs and tell its client. A
/// second rocket starts the count over; it does not push twice as hard.
pub(super) fn start(world: &mut World, player: Entity, ticks: u64) {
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
    if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
        motion.boost(ticks);
    }
}
