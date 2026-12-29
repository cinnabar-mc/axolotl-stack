//! Gliders: mobs with `minecraft:movement.glide` (the phantom). This module
//! holds their move control and the goals `behavior.circle_around_anchor`
//! and `behavior.swoop_attack`. A glider never searches a path: its goals set
//! the point it glides at.
//!
//! Measured on BDS 1.26.71 (`docs/research/flyers-bds-1.26.71.md`):
//!
//! - **Control.** It turns at most [`GLIDE_TURN`] degrees a tick toward its
//!   point. Going straight it speeds up, slower the faster it is; turning hard
//!   it slows down. Its motion follows the heading and the speed it had before
//!   the turn by a fifth of the difference a tick. The air takes 0.09 of its
//!   motion sideways and nothing up or down. A wall turns it around.
//! - **Circling.** High above the target it last dived at, or, without one,
//!   above the ground where it appeared. Every 80 to 120 ticks with a target it
//!   draws another height over it.
//! - **Swooping.** It dives at the middle of its first target as it finds it,
//!   and later once in a while, until it hits it, a wall beside it or a hit
//!   stops it. An actor of its `behavior.avoid_mob_type` (a cat) within that
//!   goal's distance on every axis ends the dive; the goal itself has no path
//!   to flee on and does nothing.
//!
//! Java Edition's, not measured: how often the circle's radius, angle and
//! height change, and that it rises over ground right below and sinks under a
//! ceiling.

use std::f64::consts::TAU;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use rand::rngs::StdRng;

use super::control::{forward, rotate_towards, wrap_degrees, yaw_toward};
use super::fly::solid;
use super::goals::{Goal, GoalContext};
use super::targeting::Candidate;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::{
    AvoidMobTypeGoal, CircleAnchorGoal, GlideMovement, SwoopGoal,
};
use crate::entity::mob::constants::{
    GLIDE_FOLLOW, GLIDE_GAIN, GLIDE_LEAST_HEIGHT, GLIDE_REANGLE_CHANCE, GLIDE_SLOWING,
    GLIDE_STEADY_TURN, GLIDE_STEEPNESS, GLIDE_TURN, REANCHOR_TICKS, SWOOP_CHANCE,
};
use crate::entity::mob::state::LastHurt;
use crate::world::weather::sky::rain_height;

/// The circle a glider flies.
#[derive(Debug, Clone, Copy, Default)]
struct Circle {
    /// Its middle; `None` until one is chosen.
    anchor: Option<DVec3>,
    radius: f64,
    height: f64,
    /// Radians.
    angle: f64,
    clockwise: bool,
}

/// What a glider keeps between ticks.
#[derive(Debug, Default)]
pub struct GlideState {
    speed: Option<f64>,
    /// Where it glides to, and how fast at most (a goal's multiplier).
    course: Option<(DVec3, f64)>,
    /// The velocity it asked for last tick, to notice a wall.
    asked: DVec3,
    circle: Circle,
    /// Ticks until the next dive, once it has a target.
    next_swoop: Option<u32>,
    diving: bool,
}

/// The control's result for one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Glide {
    pub yaw: f32,
    pub pitch: f32,
    pub velocity: DVec3,
}

/// `value` moved toward `goal` by at most `step`.
fn approach(value: f64, goal: f64, step: f64) -> f64 {
    value + (goal - value).clamp(-step, step)
}

impl GlideState {
    /// Whether the last move ran into a wall: an axis it asked for motion on
    /// has none left.
    fn hit_wall(&self, velocity: DVec3) -> bool {
        let stopped = |asked: f64, now: f64| asked.abs() > 1.0e-4 && now == 0.0;
        stopped(self.asked.x, velocity.x) || stopped(self.asked.z, velocity.z)
    }

    /// One tick of the move control; `top` is the mob's movement speed.
    pub(super) fn control(
        &mut self,
        config: &GlideMovement,
        top: f64,
        feet: DVec3,
        yaw: f32,
        velocity: DVec3,
    ) -> Glide {
        let mut glide = Glide {
            yaw,
            pitch: 0.0,
            velocity,
        };
        let mut speed = self.speed.unwrap_or(config.start_speed);
        if self.hit_wall(velocity) {
            glide.yaw = wrap_degrees(yaw + 180.0);
            speed = config.start_speed;
        }
        if let Some((point, multiplier)) = self.course {
            let mut way = point - feet;
            let across = way.x.hypot(way.z);
            if across > 1.0e-5 {
                // The steeper the way, the less it goes across.
                let flat = 1.0 - (way.y * GLIDE_STEEPNESS).abs() / across;
                way.x *= flat;
                way.z *= flat;
                let from = glide.yaw;
                glide.yaw = rotate_towards(from, yaw_toward(way), GLIDE_TURN.min(config.max_turn));
                let top = top * multiplier;
                // The heading and the speed it had move it this tick.
                let before = speed;
                speed = if wrap_degrees(glide.yaw - from).abs() < GLIDE_STEADY_TURN {
                    approach(speed, top, GLIDE_GAIN * top / speed.max(GLIDE_GAIN))
                } else {
                    approach(speed, config.speed_when_turning, GLIDE_SLOWING)
                };
                let climb = way.y.atan2(way.x.hypot(way.z));
                // Up is positive, as on no other actor.
                glide.pitch = climb.to_degrees() as f32;
                let share = way.normalize_or_zero().abs();
                let ahead = forward(from);
                let wanted = DVec3::new(ahead.x, climb.sin(), ahead.z) * share * before;
                glide.velocity += (wanted - glide.velocity) * GLIDE_FOLLOW;
            }
        }
        self.speed = Some(speed);
        self.asked = glide.velocity;
        glide
    }
}

/// The specs of the gliding goals `entity` carries.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<CircleAnchorGoal>()
            .map(|g| (Goal::CircleAnchor, g.priority, g.controls)),
        entity
            .get::<SwoopGoal>()
            .map(|g| (Goal::Swoop, g.priority, g.controls)),
    ];
    out.extend(
        goals
            .into_iter()
            .flatten()
            .map(|(goal, priority, controls)| GoalSpec {
                id: goal.id(),
                kind: GoalKind::Normal,
                priority,
                controls,
            }),
    );
}

fn draw(rng: &mut StdRng, (min, max): (f64, f64)) -> f64 {
    min + rng.r#gen::<f64>() * (max - min)
}

impl GoalContext<'_> {
    /// Whether the mob glides and never paths.
    pub(super) fn glides(&self) -> bool {
        self.config::<GlideMovement>().is_some()
    }

    fn glide_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    /// Whether a mob it avoids is close: within its distance on every axis, not
    /// around it (BDS 1.26.71: a cat 15 blocks beside the target ends a dive 16
    /// blocks up as one at its feet does, and one 17 blocks beside it does not).
    fn scared(&self) -> bool {
        let Some(goal) = self.config::<AvoidMobTypeGoal>() else {
            return false;
        };
        let feet = self.body.feet;
        goal.entries.iter().any(|entry| {
            let reach = f64::from(entry.max_dist);
            self.nearby
                .mobs_in(self.aabb().inflate(DVec3::splat(reach)))
                .any(|mob| {
                    mob.entity != self.entity
                        && !mob.dead
                        && (mob.feet - feet).abs().max_element() <= reach
                        && self.avoids(entry, mob.entity)
                })
        })
    }

    /// The middle of the circles of a mob that never had a target: over where it
    /// is, as high above the highest block there as above a target.
    fn anchor_over_ground(&mut self, goal: &CircleAnchorGoal) -> DVec3 {
        let feet = self.body.feet;
        let cell = feet.floor().as_ivec3();
        let ground = rain_height(self.world, cell.x, cell.z).map_or(feet.y, f64::from);
        let height = ground + draw(self.rng, goal.height_above_target_range);
        feet.with_y(height.max(GLIDE_LEAST_HEIGHT))
    }

    /// Head for the circle's next point.
    fn next_circle_point(&mut self, goal: &CircleAnchorGoal) {
        let anchor = match self.states.glide.circle.anchor {
            Some(anchor) => anchor,
            None => self.anchor_over_ground(goal),
        };
        let circle = &mut self.states.glide.circle;
        circle.anchor = Some(anchor);
        let step = goal.angle_change.to_radians();
        circle.angle += if circle.clockwise { step } else { -step };
        let point = anchor
            + DVec3::new(
                circle.radius * circle.angle.cos(),
                circle.height,
                circle.radius * circle.angle.sin(),
            );
        self.states.glide.course = Some((point, goal.speed_multiplier));
    }

    pub(super) fn circle_can_start(&self) -> bool {
        self.config::<CircleAnchorGoal>().is_some() && !self.states.glide.diving
    }

    pub(super) fn circle_start(&mut self) {
        let Some(goal) = self.config::<CircleAnchorGoal>() else {
            return;
        };
        let circle = Circle {
            anchor: self.states.glide.circle.anchor,
            radius: draw(self.rng, goal.radius_range),
            height: draw(self.rng, goal.height_offset_range),
            angle: draw(self.rng, (0.0, TAU)),
            clockwise: self.rng.r#gen(),
        };
        self.states.glide.circle = circle;
        self.next_circle_point(goal);
    }

    pub(super) fn circle_tick(&mut self) {
        let Some(goal) = self.config::<CircleAnchorGoal>() else {
            return;
        };
        let mut next = false;
        if self.rng.r#gen::<f64>() < goal.height_adjustment_chance {
            self.states.glide.circle.height = draw(self.rng, goal.height_offset_range);
        }
        if self.rng.r#gen::<f64>() < goal.radius_adjustment_chance {
            let circle = &mut self.states.glide.circle;
            circle.radius += goal.radius_change;
            if circle.radius > goal.radius_range.1 {
                circle.radius = goal.radius_range.0;
                circle.clockwise = !circle.clockwise;
            }
        }
        if self.rng.r#gen::<f64>() < GLIDE_REANGLE_CHANCE {
            self.states.glide.circle.angle = draw(self.rng, (0.0, TAU));
            next = true;
        }
        let feet = self.body.feet;
        let Some((point, _)) = self.states.glide.course else {
            self.next_circle_point(goal);
            return;
        };
        next |= point.distance(feet) < goal.goal_radius;
        let blocked =
            |step: IVec3| solid(self.world, feet.floor().as_ivec3() + step).unwrap_or(false);
        let (floor, ceiling) = (
            point.y < feet.y && blocked(IVec3::NEG_Y),
            point.y > feet.y && blocked(IVec3::Y),
        );
        let circle = &mut self.states.glide.circle;
        if floor {
            circle.height = circle.height.max(1.0);
        }
        if ceiling {
            circle.height = circle.height.min(-1.0);
        }
        if next || floor || ceiling {
            self.next_circle_point(goal);
        }
    }

    /// Circle high above the target from now on.
    fn anchor_above(&mut self, target: &Candidate) {
        let Some(goal) = self.config::<CircleAnchorGoal>() else {
            return;
        };
        let height = draw(self.rng, goal.height_above_target_range);
        let over = target.feet() + DVec3::Y * height;
        self.states.glide.circle.anchor = Some(over.with_y(over.y.max(GLIDE_LEAST_HEIGHT)));
    }

    pub(super) fn swoop_can_start(&mut self) -> bool {
        if self.config::<SwoopGoal>().is_none() {
            return false;
        }
        let Some(target) = self.glide_target() else {
            return false;
        };
        let first = match self.states.glide.next_swoop {
            None => true,
            Some(0) => false,
            Some(left) => {
                self.states.glide.next_swoop = Some(left - 1);
                return false;
            }
        };
        self.states.glide.next_swoop = Some(self.rng.gen_range(REANCHOR_TICKS));
        self.anchor_above(&target);
        (first || self.rng.r#gen::<f64>() < SWOOP_CHANCE) && !self.scared()
    }

    pub(super) fn swoop_start(&mut self) {
        self.states.glide.diving = true;
        self.effects.sounds.push(Arc::from("swoop"));
    }

    pub(super) fn swoop_can_continue(&mut self) -> bool {
        self.states.glide.diving && self.glide_target().is_some() && !self.scared()
    }

    pub(super) fn swoop_tick(&mut self) {
        let (Some(goal), Some(target)) = (self.config::<SwoopGoal>(), self.glide_target()) else {
            return;
        };
        let middle = (target.aabb.min + target.aabb.max) / 2.0;
        self.states.glide.course = Some((middle, goal.speed_multiplier));
        let reach = self.aabb().inflate(DVec3::splat(goal.damage_reach));
        let hurt = self
            .config::<LastHurt>()
            .is_some_and(|hurt| self.tick.saturating_sub(hurt.tick) <= 1);
        if reach.intersects(&target.aabb) {
            self.effects.attack = Some(target.entity);
            self.states.glide.diving = false;
        } else if hurt || self.states.glide.hit_wall(self.velocity) {
            self.states.glide.diving = false;
        }
    }

    pub(super) fn swoop_stop(&mut self) {
        self.states.glide.diving = false;
        self.states.glide.course = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::constants::LIVING_FRICTION_FACTOR;

    const PHANTOM: GlideMovement = GlideMovement {
        max_turn: 30.0,
        start_speed: 0.1,
        speed_when_turning: 0.2,
    };

    /// Glide at `point` for `ticks` from rest, facing +z; feet and yaw.
    fn glide(point: DVec3, ticks: usize) -> Vec<(DVec3, f32)> {
        let mut state = GlideState::default();
        let (mut feet, mut yaw, mut velocity) = (DVec3::ZERO, 0.0, DVec3::ZERO);
        (0..ticks)
            .map(|_| {
                state.course = Some((point, 1.0));
                let next = state.control(&PHANTOM, 1.8, feet, yaw, velocity);
                yaw = next.yaw;
                feet += next.velocity;
                velocity =
                    next.velocity * DVec3::new(LIVING_FRICTION_FACTOR, 1.0, LIVING_FRICTION_FACTOR);
                (feet, yaw)
            })
            .collect()
    }

    #[derive(serde::Deserialize)]
    struct Table {
        glides: Glides,
    }

    #[derive(serde::Deserialize)]
    struct Glides {
        flown: Vec<Glided>,
    }

    /// A stretch of a phantom's flight on BDS at one point: its feet, motion, yaw
    /// and speed before it, then its feet and pitch on every tick.
    #[derive(serde::Deserialize)]
    struct Glided {
        feet: [f64; 3],
        velocity: [f64; 3],
        yaw: f32,
        speed: f64,
        point: [f64; 3],
        way: Vec<[f64; 3]>,
        pitches: Vec<f32>,
    }

    /// Phantoms glide the way they did on BDS 1.26.71, and look the other way up.
    #[test]
    fn phantoms_glide_as_on_bds() {
        let table: Table =
            serde_json::from_str(include_str!("../testdata/bds-1.26.71-flyers.json"))
                .expect("the flyers of BDS");
        assert!(table.glides.flown.len() >= 8);
        let air = DVec3::new(LIVING_FRICTION_FACTOR, 1.0, LIVING_FRICTION_FACTOR);
        for glided in table.glides.flown {
            let mut state = GlideState {
                speed: Some(glided.speed),
                course: Some((DVec3::from_array(glided.point), 1.0)),
                ..GlideState::default()
            };
            let (mut feet, mut yaw) = (DVec3::from_array(glided.feet), glided.yaw);
            let mut velocity = DVec3::from_array(glided.velocity) * air;
            for (on_bds, pitch) in glided.way.iter().zip(&glided.pitches) {
                let next = state.control(&PHANTOM, 1.8, feet, yaw, velocity);
                let on_bds = DVec3::from_array(*on_bds);
                feet += next.velocity;
                yaw = next.yaw;
                velocity = next.velocity * air;
                assert!(feet.distance(on_bds) < 0.04, "{feet}, on BDS {on_bds}");
                assert!((next.pitch - pitch).abs() < 2.5, "{} {pitch}", next.pitch);
            }
        }
    }

    /// Straight on it speeds up for as long as it flies, and never past its
    /// movement speed.
    #[test]
    fn a_glide_speeds_up_on_a_straight_way() {
        let path = glide(DVec3::new(0.0, 0.0, 4000.0), 600);
        let step = |tick: usize| path[tick].0.distance(path[tick - 1].0);
        assert!(step(5) < step(60) && step(60) < step(300), "{}", step(300));
        assert!(step(599) < 1.8, "{}", step(599));
    }

    /// It turns a few degrees a tick, so it comes around in a curve.
    #[test]
    fn a_glide_turns_slowly() {
        let path = glide(DVec3::new(0.0, 0.0, -400.0), 60);
        let sharpest = path
            .windows(2)
            .map(|step| wrap_degrees(step[1].1 - step[0].1).abs())
            .fold(0.0, f32::max);
        assert!((sharpest - GLIDE_TURN).abs() < 0.01, "{sharpest}");
        assert!(path[59].0.z < path[30].0.z, "it came around");
    }

    /// A wall in its way turns it around and takes its speed.
    #[test]
    fn a_wall_turns_a_glider_around() {
        let mut state = GlideState {
            course: Some((DVec3::new(50.0, 0.0, 0.0), 1.0)),
            ..GlideState::default()
        };
        let first = state.control(&PHANTOM, 1.8, DVec3::ZERO, -90.0, DVec3::X);
        assert!(first.velocity.x > 0.0);
        state.course = None;
        let stopped = DVec3::ZERO;
        let turned = state.control(&PHANTOM, 1.8, DVec3::ZERO, -90.0, stopped);
        assert_eq!(turned.yaw, 90.0);
        assert_eq!(state.speed, Some(PHANTOM.start_speed));
    }
}
