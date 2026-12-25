//! The squids (`NativeTraits::squid`): their class swims in strokes along a
//! course its `minecraft:behavior.squid_*` goals pick, instead of walking a
//! path, whatever its walk navigation says.
//!
//! - `squid_idle` drifts on a random course, changed now and then;
//! - `squid_dive` turns a course that leads out of the water downward;
//! - `squid_move_away_from_ground` rises off the ground;
//! - `squid_flee` swims away from who hurt it;
//! - `squid_out_of_water` lets a stranded squid lie where it fell.
//!
//! A hurt squid squirts ink ([`ink`]).
//!
//! How a squid falls out of the water is BDS 1.26.51's (`mobs/census.json`).
//! Provisional: the rest, for none is measured in the water. The strokes, courses
//! and chances are Java Edition's squid, with the pack's movement speed as
//! the length of a course; the ink is the protocol's `SquidFleeing` actor
//! event, sent on the tick of the hit.

use std::f32::consts::{PI, TAU};

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;
use rand::rngs::StdRng;

use super::control::{Body, wrap_degrees, yaw_toward};
use super::goals::{Goal, GoalContext};
use super::swim::{Stroke, water_at};
use crate::entity::components::Position;
use crate::entity::mob::MobKind;
use crate::entity::mob::constants::{
    LIVING_GRAVITY, LIVING_VERTICAL_DRAG, SQUID_FLEE_RANGE, SQUID_FLEE_TICKS,
    SQUID_RATE_CHANGE_CHANCE, SQUID_STROKE_RATE, SQUID_THRUST_DECAY, SQUID_THRUST_POINT,
    SQUID_TURN_CHANCE, SQUID_TURN_SHARE,
};
use crate::entity::mob::state::LastHurt;

/// A squid's course and stroke.
#[derive(Debug, Default)]
pub struct SquidState {
    /// Blocks a tick at full thrust; zero before the first course.
    course: DVec3,
    /// Where in the stroke the tentacles are, `0..TAU`.
    phase: f32,
    /// How far the phase moves a tick; zero before the first stroke.
    rate: f32,
    /// Share of the course swum this tick.
    thrust: f64,
}

fn stroke_rate(rng: &mut StdRng) -> f32 {
    SQUID_STROKE_RATE / (rng.r#gen::<f32>() + 1.0)
}

impl SquidState {
    /// One tick of a squid's motion.
    pub(super) fn stroke(
        &mut self,
        body: &Body,
        yaw: f32,
        velocity: DVec3,
        extra_fall: bool,
        rng: &mut StdRng,
    ) -> Stroke {
        let in_water = body.liquid == Some(crate::registry::block::LiquidKind::Water);
        if !in_water {
            // It falls and lies still. Gravity and drag take it twice a tick,
            // here and in its physics (BDS 1.26.51, `mobs/census.json`).
            self.thrust = 0.0;
            let fall = if extra_fall && body.liquid.is_none() {
                (velocity.y - LIVING_GRAVITY) * LIVING_VERTICAL_DRAG
            } else {
                velocity.y
            };
            return Stroke {
                yaw,
                pitch: 0.0,
                velocity: DVec3::new(0.0, fall, 0.0),
                in_water,
                flopped: false,
            };
        }
        if self.rate == 0.0 {
            self.rate = stroke_rate(rng);
        }
        self.phase += self.rate;
        if self.phase > TAU {
            self.phase -= TAU;
            if rng.r#gen::<f32>() < SQUID_RATE_CHANGE_CHANCE {
                self.rate = stroke_rate(rng);
            }
        }
        if self.phase >= PI {
            self.thrust *= SQUID_THRUST_DECAY;
        } else if self.phase / PI > SQUID_THRUST_POINT {
            self.thrust = 1.0;
        }
        let velocity = self.course * self.thrust;
        let across = velocity.x.hypot(velocity.z);
        let yaw = if across > 1.0e-4 {
            wrap_degrees(yaw + wrap_degrees(yaw_toward(velocity) - yaw) * SQUID_TURN_SHARE)
        } else {
            yaw
        };
        Stroke {
            yaw,
            pitch: -velocity.y.atan2(across).to_degrees() as f32,
            velocity,
            in_water,
            flopped: false,
        }
    }
}

impl GoalContext<'_> {
    pub(super) fn in_water(&self) -> bool {
        self.body.liquid == Some(crate::registry::block::LiquidKind::Water)
    }

    /// Who hurt the squid lately, from within the flee range.
    fn squid_attacker(&self) -> Option<DVec3> {
        let hurt = self.world.get::<LastHurt>(self.entity)?;
        if self.tick.saturating_sub(hurt.tick) > SQUID_FLEE_TICKS {
            return None;
        }
        let at = self.world.get::<Position>(hurt.attacker?)?.0;
        (at.distance_squared(self.body.feet) < SQUID_FLEE_RANGE * SQUID_FLEE_RANGE).then_some(at)
    }

    /// Whether the block over the squid's back is not water.
    fn squid_surfaced(&self) -> bool {
        let above = self.body.feet + DVec3::Y * (self.body.height + 0.5);
        !water_at(self.world, above.floor().as_ivec3())
    }

    pub(super) fn squid_can_start(&mut self, goal: Goal) -> bool {
        if goal == Goal::SquidStranded {
            return !self.in_water();
        }
        if !self.in_water() {
            return false;
        }
        match goal {
            Goal::SquidLeaveGround => self.body.on_ground,
            Goal::SquidDive => self.states.swimmer.squid.course.y > 0.0 && self.squid_surfaced(),
            Goal::SquidFlee => self.squid_attacker().is_some(),
            Goal::SquidIdle => {
                self.states.swimmer.squid.course == DVec3::ZERO
                    || (self.rng.r#gen::<f32>() < SQUID_TURN_CHANCE
                        && self.squid_attacker().is_none())
            }
            _ => false,
        }
    }

    /// Fleeing and lying stranded last; the others set a course once.
    pub(super) fn squid_can_continue(&mut self, goal: Goal) -> bool {
        matches!(goal, Goal::SquidFlee | Goal::SquidStranded) && self.squid_can_start(goal)
    }

    pub(super) fn squid_start(&mut self, goal: Goal) {
        let speed = f64::from(self.body.movement);
        match goal {
            Goal::SquidIdle => {
                let angle = self.rng.gen_range(0.0..std::f64::consts::TAU);
                let rise = self.rng.gen_range(-0.5..0.5);
                self.states.swimmer.squid.course =
                    DVec3::new(angle.cos(), rise, angle.sin()) * speed;
            }
            Goal::SquidDive => {
                let course = &mut self.states.swimmer.squid.course;
                course.y = -course.y.abs();
            }
            Goal::SquidLeaveGround => {
                self.states.swimmer.squid.course.y = speed / 2.0;
            }
            Goal::SquidFlee | Goal::SquidStranded => self.squid_tick(goal),
            _ => {}
        }
    }

    pub(super) fn squid_tick(&mut self, goal: Goal) {
        match goal {
            Goal::SquidFlee => {
                let Some(from) = self.squid_attacker() else {
                    return;
                };
                let mut away = (self.body.feet - from).normalize_or(DVec3::NEG_Y);
                if away.y > 0.0 && self.squid_surfaced() {
                    away.y = 0.0;
                }
                self.states.swimmer.squid.course = away * f64::from(self.body.movement);
            }
            Goal::SquidStranded => self.states.swimmer.squid.course = DVec3::ZERO,
            _ => {}
        }
    }
}

/// A squid hurt by an actor squirts ink: its viewers get the `SquidFleeing`
/// actor event, which makes the client draw the cloud.
pub(crate) fn ink(world: &World, mob: Entity, attacker: Option<Entity>) {
    if attacker.is_some()
        && world
            .get::<MobKind>(mob)
            .is_some_and(|kind| kind.0.native.squid)
    {
        crate::entity::mob::interaction::interact::broadcast_actor_event(
            world,
            mob,
            EnumsActorEvent::SquidFleeing,
            0,
        );
    }
}
