//! A floating mount and its driver (the happy ghast).
//!
//! **Driving.** `minecraft:behavior.player_ride_tamed` on a
//! `minecraft:free_camera_controlled` mount pushes it in all three dimensions,
//! once a tick, whatever the client sends: forward and back along the driver's
//! view, sideways level, and up with the jump key
//! (`minecraft:vertical_movement_action`). A push is the mount's own
//! `minecraft:flying_speed` times the keys, against the 0.91 of its motion the
//! air keeps: 0.016 makes 3.56 blocks a second (Minecraft Wiki "Happy Ghast":
//! about 3.6). There is no key to go down: the driver looks down and goes ahead.
//! The mount turns a share of the way to the driver's view each tick
//! ([`turned`]), and its head follows the view up and down ([`nod`]), as every
//! driven mount's. BDS 1.26.71 flew one through each of these
//! (docs/research/mounts-bds-1.26.71.md).
//!
//! **Tempting.** `minecraft:behavior.float_tempt` is `behavior.tempt` without a
//! path: straight to the player's eyes until `stop_distance` is left.
//!
//! **Standing still.** A mob with `minecraft:body_rotation_blocked` keeps its
//! yaw, one that is `minecraft:rotation_axis_aligned` the nearest quarter turn;
//! `minecraft:body_rotation_always_follows_head` turns the body with the head.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;

use super::control::{forward, wrap_degrees};
use super::goals::GoalContext;
use crate::entity::components::Rotation;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::soar::{FloatTemptGoal, VerticalMovement};
use crate::entity::mob::components::{
    FloatNavigation, FlyingSpeed, FreeCameraControlled, TemptGoal,
};
use crate::entity::mob::mounts::steer::{holds_jump, keys};

/// The share of the way to its driver's yaw a mount turns in a tick: the first
/// when it is nearly there, less with every degree it is off, never less than
/// the second (BDS 1.26.71, to four digits, on foot and in the air).
const TURN_NEAR: f32 = 0.35;
const TURN_FAR: f32 = 0.126;
/// The degrees off at which the first share would be nothing.
const TURN_RANGE: f32 = 45.0;
/// The share of its driver's pitch a mount's own takes, and the degrees that
/// are taken off that.
const PITCH_SHARE: f32 = 0.5;
const PITCH_REST: f32 = 10.0;

/// Where a mount that faces `yaw` faces a tick later, with a driver that looks
/// to `view`.
pub(super) fn turned(yaw: f32, view: f32) -> f32 {
    let off = wrap_degrees(view - yaw);
    let share = (TURN_NEAR * (1.0 - off.abs() / TURN_RANGE)).max(TURN_FAR);
    wrap_degrees(yaw + off * share)
}

/// The pitch of a mount whose driver looks up or down by `view`.
pub(super) fn nod(view: f32) -> f32 {
    (view.abs() * PITCH_SHARE - PITCH_REST).max(0.0) * view.signum()
}

/// One tick of driving through the air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Soar {
    pub yaw: f32,
    pub pitch: f32,
    pub push: DVec3,
}

/// What the driver holds down: left and ahead are positive, together at most
/// one long.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Keys {
    strafe: f32,
    ahead: f32,
    up: bool,
}

/// The push of `keys` on a mount facing `yaw` whose driver looks at `view`.
fn soar(
    yaw: f32,
    view: &Rotation,
    keys: Keys,
    config: FreeCameraControlled,
    climb: f32,
    speed: f64,
) -> Soar {
    let yaw = turned(yaw, view.yaw);
    let along = forward(yaw);
    let left = DVec3::new(along.z, 0.0, -along.x);
    let pitch = f64::from(view.pitch).to_radians();
    let ahead = f64::from(if keys.ahead < 0.0 {
        keys.ahead * config.backwards
    } else {
        keys.ahead
    });
    let climb = if keys.up { f64::from(climb) } else { 0.0 };
    let wanted = along * (pitch.cos() * ahead)
        + left * f64::from(keys.strafe * config.strafe)
        + DVec3::Y * (climb - pitch.sin() * ahead);
    // All keys together push no harder than one.
    let wanted = wanted / wanted.length().max(1.0);
    Soar {
        yaw,
        pitch: nod(view.pitch),
        push: wanted * speed,
    }
}

/// The nearest of the four directions.
fn aligned(yaw: f32) -> f32 {
    wrap_degrees((yaw / 90.0).round() * 90.0)
}

/// The body and head yaw of `mob` once its rotation components had their say:
/// it faced `before` and would face `yaw` with its head at `head`.
pub(super) fn settled(mob: EntityRef<'_>, before: f32, yaw: f32, head: f32) -> (f32, f32) {
    let up = |flag| {
        mob.get::<ActorFlags>()
            .is_some_and(|flags| flags.get(flag).unwrap_or(false))
    };
    if up(actor_flags::BODY_ROTATION_BLOCKED) {
        if up(actor_flags::ROTATION_AXIS_ALIGNED) {
            let yaw = aligned(before);
            return (yaw, yaw);
        }
        return (before, head);
    }
    if up(actor_flags::BODY_ROTATION_ALWAYS_FOLLOWS_HEAD) {
        return (head, head);
    }
    (yaw, head)
}

impl<'a> GoalContext<'a> {
    /// The goal that tempts the mob, on foot or floating.
    pub(super) fn tempt_goal(&self) -> Option<&'a TemptGoal> {
        self.config::<TemptGoal>()
            .or_else(|| self.config::<FloatTemptGoal>().map(|goal| &goal.0))
    }

    /// Float straight to `point`; whether the mob can.
    pub(super) fn float_to(&mut self, point: DVec3) -> bool {
        let floats = self.config::<FloatNavigation>().is_some();
        if floats {
            self.states.fly.fly_at(point);
        }
        floats
    }

    /// Drive a floating mount by `driver`'s keys; whether it is one. A mount
    /// without a flying speed (the nautilus) dives instead
    /// (`super::ride_tamed`).
    pub(super) fn soar_tick(&mut self, driver: Entity, view: &Rotation) -> bool {
        let (Some(&config), Some(speed)) = (
            self.config::<FreeCameraControlled>(),
            self.config::<FlyingSpeed>().map(|speed| f64::from(speed.0)),
        ) else {
            return false;
        };
        let (strafe, ahead) = keys(self.world, driver);
        let held = Keys {
            strafe,
            ahead,
            up: holds_jump(self.world, driver),
        };
        let climb = self.config::<VerticalMovement>().map_or(0.0, |up| up.0);
        self.states.mount.soar = Some(soar(self.yaw, view, held, config, climb, speed));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::constants::LIVING_FRICTION_FACTOR;

    const GHAST: FreeCameraControlled = FreeCameraControlled {
        backwards: 0.5,
        strafe: 1.0,
    };
    const SPEED: f64 = 0.016;

    fn push(pitch: f32, strafe: f32, ahead: f32, up: bool) -> DVec3 {
        let view = Rotation::new(0.0, pitch);
        let keys = Keys { strafe, ahead, up };
        soar(0.0, &view, keys, GHAST, 0.5, SPEED).push / SPEED
    }

    fn close(a: DVec3, b: DVec3) {
        assert!(a.distance(b) < 1.0e-6, "{a}, not {b}");
    }

    /// Ahead is where the driver looks, up and down too; backwards is half of
    /// it, sideways level, and the jump key adds half a push up.
    #[test]
    fn the_keys_push_along_the_view() {
        close(push(0.0, 0.0, 1.0, false), DVec3::Z);
        close(push(90.0, 0.0, 1.0, false), DVec3::NEG_Y);
        close(push(-90.0, 0.0, -1.0, false), DVec3::NEG_Y * 0.5);
        close(push(60.0, 1.0, 0.0, false), DVec3::X);
        close(push(0.0, 0.0, 0.0, true), DVec3::Y * 0.5);
        close(push(45.0, 0.0, 0.0, false), DVec3::ZERO);
    }

    /// A key held for good makes the published 3.6 blocks a second.
    #[test]
    fn a_ridden_happy_ghast_flies_at_the_published_speed() {
        let step = (push(0.0, 0.0, 1.0, false) * SPEED).length();
        let mut speed = 0.0;
        for _ in 0..200 {
            speed = (speed + step) * LIVING_FRICTION_FACTOR;
        }
        let moved = (speed + step) * 20.0;
        assert!((moved - 3.6).abs() < 0.1, "{moved} blocks a second");
    }

    #[test]
    fn a_mount_turns_a_share_of_the_way_to_the_view() {
        let still = Keys {
            strafe: 0.0,
            ahead: 0.0,
            up: false,
        };
        let turned =
            |from: f32, to: f32| soar(from, &Rotation::new(to, 40.0), still, GHAST, 0.5, SPEED).yaw;
        // Far off 0.126 of the way, 26.782 off (as recorded) 0.1417 of it.
        assert!((turned(0.0, 100.0) - 12.6).abs() < 1.0e-4);
        assert!((turned(0.0, 26.782) - 26.782 * 0.1417).abs() < 1.0e-2);
        // The short way around.
        assert!((turned(170.0, -170.0) - 173.889).abs() < 1.0e-3);
        assert_eq!(
            [-50.0, 44.0, 46.0, 179.0].map(aligned),
            [-90.0, 0.0, 90.0, 180.0]
        );
    }
}
