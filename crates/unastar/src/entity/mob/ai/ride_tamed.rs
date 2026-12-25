//! The goals of a mount with a player on it.
//!
//! - `minecraft:behavior.run_around_like_crazy`: a wild mount
//!   (`minecraft:tamemount`) runs about with a player on it and now and then
//!   makes up its mind: it is tamed or throws its riders off
//!   (`mob::mounts::temper`). A mob rider does not set it off, or a zombie
//!   horseman would be on foot within seconds (provisional).
//! - `minecraft:behavior.player_ride_tamed`: the driver's keys move the mount
//!   (`mob::mounts::steer`): ahead and back, to both sides, and a jump that
//!   was charged. The mount turns with the driver's view at once. A mount that
//!   floats is driven by `super::soar` instead.
//!
//! A mount with `minecraft:free_camera_controlled` (the nautilus under water)
//! goes where its driver looks, up and down too, by its underwater speed.
//!
//! A driven mount is accelerated like a walking player, not like a walking
//! mob: 0.98 of its speed on normal ground, less sideways and backwards. That
//! gives the published speeds (Minecraft Wiki "Horse": 4.86 to 14.57 blocks a
//! second for the authored 0.1125 to 0.3375). The shares and the push of a
//! jump are Java Edition's: provisional.

use bevy_ecs::prelude::{Entity, EntityRef};
use glam::DVec3;
use rand::Rng;

use super::control::{Body, MoveControl, forward};
use super::goals::{Goal, GoalContext};
use crate::entity::components::{Player, Rotation};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::{
    FreeCameraControlled, RideTamedGoal, RunAroundGoal, TamemountConfig,
};
use crate::entity::mob::constants::{
    LIQUID_JUMP_IMPULSE, LIVING_FRICTION_FACTOR, MOVE_INPUT_DECAY, NORMAL_GROUND_FRICTION,
};
use crate::entity::mob::life::pets::is_tamed;
use crate::entity::mob::mounts::stats::JumpStrength;
use crate::entity::mob::mounts::steer::{Driving, driver, keys};
use crate::entity::riding::riders_of;

/// The chance a tick that a wild mount makes up its mind about its rider.
/// Provisional: Java Edition's.
const DECIDE_CHANCE: f64 = 1.0 / 50.0;
/// How far a wild mount runs for one turn. Provisional: Java Edition's.
const RUN_XZ: i32 = 5;
const RUN_Y: i32 = 4;
/// What the sideways and the backward key count for.
const SIDEWAYS: f64 = 0.5;
const BACKWARDS: f64 = 0.25;
/// The share of its speed a mount in the air is accelerated by.
const AIR_SHARE: f64 = 0.1;
/// The push ahead of a full jump with the forward key held.
const JUMP_PUSH: f64 = 0.4;
/// The share of the driver's pitch the mount's head takes.
const PITCH_SHARE: f32 = 0.5;

/// One tick of driving.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    pub yaw: f32,
    pub pitch: f32,
    /// The keys, together at most one long: left and ahead are positive.
    strafe: f64,
    ahead: f64,
    /// The speed off the ground, and the share of the full jump it is, of a
    /// jump that goes off now.
    jump: Option<(f64, f64)>,
    /// The view steers it up and down too, under water.
    dive: Option<Dive>,
}

/// How `minecraft:free_camera_controlled` steers.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Dive {
    /// The driver's whole pitch.
    pitch: f32,
    config: FreeCameraControlled,
}

impl Drive {
    /// Whether the mount goes where its driver looks, so that nothing pulls it
    /// down in water.
    pub(super) fn dives(&self) -> bool {
        self.dive.is_some()
    }

    /// The push of a mount under water that goes where its driver looks, at
    /// most one long.
    fn stroke(&self, dive: Dive) -> DVec3 {
        let along = forward(self.yaw);
        let left = DVec3::new(along.z, 0.0, -along.x);
        let (sin, cos) = f64::from(dive.pitch).to_radians().sin_cos();
        let ahead = if self.ahead < 0.0 {
            self.ahead * f64::from(dive.config.backwards)
        } else {
            self.ahead
        };
        (along * cos - DVec3::Y * sin) * ahead
            + left * (self.strafe * f64::from(dive.config.strafe))
    }

    /// The mount's velocity after this tick's keys.
    pub(super) fn travel(
        &self,
        body: &Body,
        movement: &mut MoveControl,
        block_friction: f64,
        mut velocity: DVec3,
    ) -> DVec3 {
        movement.wanted = None;
        movement.speed = 0.0;
        if let Some(dive) = self.dive
            && body.liquid.is_some()
        {
            let push = f64::from(body.underwater) * f64::from(MOVE_INPUT_DECAY);
            return velocity + self.stroke(dive) * push;
        }
        let along = forward(self.yaw);
        let left = DVec3::new(along.z, 0.0, -along.x);
        if let Some((speed, share)) = self.jump {
            if body.liquid.is_some() {
                velocity.y += LIQUID_JUMP_IMPULSE;
            } else {
                velocity.y = velocity.y.max(speed * body.jump_scale);
                if self.ahead > 0.0 {
                    velocity += along * (JUMP_PUSH * share);
                }
            }
        }
        let speed = f64::from(body.movement);
        let amount = if body.liquid.is_some() {
            f64::from(body.underwater)
        } else if body.on_ground {
            speed * (NORMAL_GROUND_FRICTION / (block_friction * LIVING_FRICTION_FACTOR)).powi(3)
        } else {
            speed * AIR_SHARE
        };
        let ahead = if self.ahead < 0.0 {
            self.ahead * BACKWARDS
        } else {
            self.ahead
        };
        let push = along * ahead + left * (self.strafe * SIDEWAYS);
        velocity + push * (amount * f64::from(MOVE_INPUT_DECAY))
    }
}

/// The selector entries of `entity`'s goals of this module.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let mut push = |goal: Goal, priority, controls| {
        out.push(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority,
            controls,
        });
    };
    if let Some(goal) = entity.get::<RunAroundGoal>() {
        push(Goal::RunAround, goal.priority, goal.controls);
    }
    if let Some(goal) = entity.get::<RideTamedGoal>() {
        push(Goal::RideTamed, goal.priority, goal.controls);
    }
}

impl GoalContext<'_> {
    // --- behavior.run_around_like_crazy ---

    fn wild_and_ridden(&self) -> bool {
        self.config::<TamemountConfig>().is_some()
            && !is_tamed(self.world, self.entity)
            && riders_of(self.world, self.entity)
                .iter()
                .any(|rider| self.world.get::<Player>(*rider).is_some())
    }

    pub(super) fn run_around_can_run(&self) -> bool {
        self.config::<RunAroundGoal>().is_some() && self.wild_and_ridden()
    }

    pub(super) fn run_around_tick(&mut self) {
        let Some(goal) = self.config::<RunAroundGoal>() else {
            return;
        };
        if self.rng.gen_bool(DECIDE_CHANCE) {
            self.effects.decided = true;
        }
        if self.nav.is_done() && self.prepare_random_path(RUN_XZ, RUN_Y, None).is_some() {
            self.follow_staged(goal.speed_multiplier);
        }
    }

    // --- behavior.player_ride_tamed ---

    fn driver(&self) -> Option<Entity> {
        self.config::<RideTamedGoal>()?;
        driver(self.world, self.entity)
    }

    pub(super) fn ride_tamed_can_run(&self) -> bool {
        self.driver().is_some()
    }

    pub(super) fn ride_tamed_tick(&mut self) {
        let Some(player) = self.driver() else {
            return;
        };
        let Some(view) = self.world.get::<Rotation>(player) else {
            return;
        };
        self.nav.stop(self.movement);
        if self.soar_tick(player, view) {
            return;
        }
        let (strafe, ahead) = keys(self.world, player, self.tick);
        let jump = self.charged_jump(player);
        let dive = self.config::<FreeCameraControlled>().map(|&config| Dive {
            pitch: view.pitch,
            config,
        });
        self.states.mount.drive = Some(Drive {
            yaw: view.yaw,
            pitch: if dive.is_some() {
                view.pitch
            } else {
                view.pitch * PITCH_SHARE
            },
            strafe: f64::from(strafe),
            ahead: f64::from(ahead),
            jump,
            dive,
        });
    }

    /// The jump the driver let go of, once the mount can jump: every charge
    /// gives one jump, at the latest when the mount lands.
    fn charged_jump(&mut self, player: Entity) -> Option<(f64, f64)> {
        if !(self.body.on_ground || self.body.liquid.is_some()) {
            return None;
        }
        let strength = self.config::<JumpStrength>()?.0;
        let powered = self
            .world
            .get::<crate::entity::definition::flags::ActorFlags>(self.entity)?
            .get(jolyne::valentine::actor_flags::CAN_POWER_JUMP)
            .unwrap_or(false);
        let (released, share) = self.world.get::<Driving>(player)?.released?;
        if !powered || self.states.mount.jumped_for == Some((player, released)) {
            return None;
        }
        self.states.mount.jumped_for = Some((player, released));
        self.effects.leapt = self.body.on_ground;
        Some((f64::from(strength * share), f64::from(share)))
    }
}
