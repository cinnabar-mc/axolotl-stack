//! `minecraft:behavior.ram_attack`: a mob lowers its head and charges its
//! target (the goat). Measured on BDS 1.26.51 with `sweep.py goat`
//! (`docs/research/tadpole-and-vex-bds-1.26.51.md`).
//!
//! The goal may start once its cooldown ran out, with a target it sees at
//! least `min_ram_distance` away. The first cooldown is drawn before the
//! first ram: BDS's goats never rammed at once, and those with the 30 to 300
//! second cooldown not at all in 30 seconds. Then the mob
//!
//! 1. runs closer at `run_speed` while its target is beyond `ram_distance`;
//! 2. stands with its head down (`RAM_ATTACK`) for [`RAM_WINDUP_TICKS`],
//!    having played `pre_ram_sound` and fired `on_start`;
//! 3. charges at `ram_speed` along the straight line to where the target
//!    stands at that moment, hopping blocks it can jump, until its box
//!    touches the target's or another mob's (`mob::combat::ram` deals the hit), it runs into
//!    a wall (which can cost it a horn) or it is [`RAM_OVERRUN`] past that
//!    spot.
//!
//! The flag goes down on the tick after the charge ends, the next cooldown
//! starts and the mob forgets its target; the goat's `minecraft:attack_cooldown`
//! keeps it from taking a new one (BDS's goats rammed at most once in 600
//! ticks, although their ram cooldown is shorter). Whoever is
//! in the charge's way is hit in the target's place (`data/measured/mobs/wilds.json`).
//! That a target can step out of its line is not measured.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::components::Velocity;
use crate::entity::mob::combat::ram::RamWork;
use crate::entity::mob::components::RamAttackGoal;
use crate::entity::mob::constants::{
    LOOK_AT_PLAYER_HEAD_TURN, RAM_HOP_TICKS, RAM_MAX_CHARGE_TICKS, RAM_OVERRUN, RAM_REPATH_TICKS,
    RAM_WALL_PROBE, RAM_WINDUP_TICKS,
};
use crate::entity::systems::physics::collides_with_blocks;

/// How far ahead of the mob the charge's course points.
const COURSE_LENGTH: f64 = 16.0;
/// A hop clears blocks up to this high.
const HOP_HEIGHT: f64 = 1.1;
/// The look ahead moves in steps this long, and counts on at most this speed
/// (a pushed mob can be faster than it runs).
const PROBE_STEP: f64 = 0.5;
const PROBE_MAX_SPEED: f64 = 2.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Over,
    Approach {
        repath: u32,
    },
    WindUp {
        left: u32,
    },
    Charge {
        direction: DVec3,
        end: DVec3,
        left: u32,
    },
}

/// Runtime state of the ram goal.
#[derive(Debug, Default)]
pub struct RamState {
    /// The tick the goal may start again; drawn when first asked.
    ready_tick: Option<u64>,
    target: Option<Entity>,
    phase: Phase,
    /// `RAM_ATTACK` is raised.
    lowered: bool,
}

impl GoalContext<'_> {
    fn ram_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.ram.target?)
    }

    fn distance_across(&self, target: &Candidate) -> f64 {
        (target.feet() - self.body.feet).with_y(0.0).length()
    }

    pub(super) fn ram_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RamAttackGoal>() else {
            return false;
        };
        let ready = match self.states.ram.ready_tick {
            Some(ready) => ready,
            None => {
                let ready = self.tick + goal.cooldown.draw(self.rng);
                *self.states.ram.ready_tick.insert(ready)
            }
        };
        if self.tick < ready || !self.body.on_ground {
            return false;
        }
        let Some(target) = self
            .states
            .targets
            .target
            .and_then(|target| Candidate::of(self.world, target))
        else {
            return false;
        };
        if self.distance_across(&target) < goal.min_ram_distance || !self.sees(&target) {
            return false;
        }
        self.states.ram.target = Some(target.entity);
        true
    }

    pub(super) fn ram_can_continue(&self) -> bool {
        self.config::<RamAttackGoal>().is_some() && self.states.ram.phase != Phase::Over
    }

    pub(super) fn ram_start(&mut self) {
        self.states.ram.phase = Phase::Approach { repath: 0 };
    }

    pub(super) fn ram_stop(&mut self) {
        self.nav.stop(self.movement);
        let rammed = self.states.ram.target.take();
        if std::mem::take(&mut self.states.ram.lowered) {
            self.effects.flags.push((actor_flags::RAM_ATTACK, false));
            if self.states.targets.target == rammed {
                self.set_target(None);
            }
        }
        self.states.ram.phase = Phase::Over;
        self.states.ram.ready_tick = self
            .config::<RamAttackGoal>()
            .map(|goal| self.tick + goal.cooldown.draw(self.rng));
    }

    pub(super) fn ram_tick(&mut self) {
        let Some(goal) = self.config::<RamAttackGoal>() else {
            return;
        };
        self.states.ram.phase = match self.states.ram.phase {
            Phase::Over => Phase::Over,
            Phase::Approach { repath } => self.ram_approach(goal, repath),
            Phase::WindUp { left } => self.ram_wind_up(left),
            Phase::Charge {
                direction,
                end,
                left,
            } => self.ram_charge(goal, direction, end, left),
        };
    }

    fn ram_approach(&mut self, goal: &RamAttackGoal, repath: u32) -> Phase {
        let Some(target) = self.ram_target() else {
            return Phase::Over;
        };
        self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
        let distance = self.distance_across(&target);
        if distance < goal.min_ram_distance {
            return Phase::Over;
        }
        if distance <= goal.ram_distance && self.sees(&target) {
            self.nav.stop(self.movement);
            self.states.ram.lowered = true;
            self.effects.flags.push((actor_flags::RAM_ATTACK, true));
            self.effects.sounds.extend(goal.pre_ram_sound.clone());
            self.effects.events.extend(goal.on_start.iter().cloned());
            return Phase::WindUp {
                left: RAM_WINDUP_TICKS,
            };
        }
        if repath > 0 && !self.nav.is_done() {
            return Phase::Approach { repath: repath - 1 };
        }
        if self.path_toward(target.feet()) {
            self.follow_staged(goal.run_speed);
        } else if self.nav.is_done() {
            return Phase::Over;
        }
        Phase::Approach {
            repath: RAM_REPATH_TICKS,
        }
    }

    fn ram_wind_up(&mut self, left: u32) -> Phase {
        let Some(target) = self.ram_target() else {
            return Phase::Over;
        };
        self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
        if left > 1 {
            return Phase::WindUp { left: left - 1 };
        }
        let direction = (target.feet() - self.body.feet)
            .with_y(0.0)
            .normalize_or_zero();
        if direction == DVec3::ZERO {
            return Phase::Over;
        }
        Phase::Charge {
            direction,
            end: target.feet() + direction * RAM_OVERRUN,
            left: RAM_MAX_CHARGE_TICKS,
        }
    }

    fn ram_charge(
        &mut self,
        goal: &RamAttackGoal,
        direction: DVec3,
        end: DVec3,
        left: u32,
    ) -> Phase {
        if let Some(target) = self.ram_target()
            && self.aabb().intersects(&target.aabb)
        {
            self.effects.ram = Some(RamWork::Hit(target.entity));
            return Phase::Over;
        }
        // Whoever stands in the way takes the hit, and the ram is over (measured).
        let in_the_way = self.nearby.mobs_in(self.aabb());
        if let Some(mob) = in_the_way
            .map(|mob| mob.entity)
            .find(|&mob| mob != self.entity)
        {
            self.effects.ram = Some(RamWork::Hit(mob));
            return Phase::Over;
        }
        match self.barrier(direction) {
            Some(Barrier::Wall) => {
                self.effects.ram = Some(RamWork::Wall(direction));
                return Phase::Over;
            }
            Some(Barrier::Hop) => self.jump = true,
            None => {}
        }
        if left == 0 || (end - self.body.feet).dot(direction) <= 0.0 {
            return Phase::Over;
        }
        // Level with the feet, so neither a step nor a drop slows the charge.
        let course = (end + direction * COURSE_LENGTH).with_y(self.body.feet.y);
        self.movement.set_wanted(course, goal.ram_speed, false);
        Phase::Charge {
            direction,
            end,
            left: left - 1,
        }
    }

    /// What the charge meets before the mob could hop it: a block it can
    /// jump, or a wall it stands against.
    fn barrier(&self, direction: DVec3) -> Option<Barrier> {
        let speed = self
            .world
            .get::<Velocity>(self.entity)
            .map_or(0.0, |velocity| velocity.0.with_y(0.0).length());
        let reach = RAM_WALL_PROBE + speed.min(PROBE_MAX_SPEED) * RAM_HOP_TICKS;
        let body = self.aabb();
        let hits = |ahead: f64, lift: f64| {
            collides_with_blocks(self.world, body.offset(direction * ahead + DVec3::Y * lift))
        };
        let mut ahead = RAM_WALL_PROBE;
        loop {
            // What the mob steps up without jumping is no barrier.
            if hits(ahead, self.body.step_height + 1.0e-3) {
                return if !hits(ahead, HOP_HEIGHT) {
                    Some(Barrier::Hop)
                } else {
                    (ahead <= RAM_WALL_PROBE).then_some(Barrier::Wall)
                };
            }
            if ahead >= reach {
                return None;
            }
            ahead = (ahead + PROBE_STEP).min(reach);
        }
    }
}

enum Barrier {
    Hop,
    Wall,
}
