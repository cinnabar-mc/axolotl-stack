//! `minecraft:behavior.aquatic_charge_attack` (the nautiluses): a mob in water
//! dashes at its target in a straight line, hits it once on its way and goes on
//! for `charge_overshoot_distance`. Then it rests for `charge_cooldown_time`.
//!
//! The way is set when the charge starts: a target that gets out of it is
//! missed. The mob keeps `charge_speed`, blocks a tick, against the drag of the
//! water; a charge ends early when a block stops it or the water ends.
//! Provisional: how BDS steers a charge is not measured, and that only its
//! target is hit, not others on the way.

use glam::DVec3;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::mob::components::AquaticChargeGoal;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// A charge that lost more than this share of its speed ran into something:
/// the water alone takes a fifth.
const STOPPED_SHARE: f64 = 0.5;
/// How far ahead of the mob its move control aims, to turn its body.
const AIM_AHEAD: f64 = 8.0;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct ChargeState {
    /// The next charge may start at this tick.
    ready_at: u64,
    charge: Option<Charge>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Charge {
    /// The way, one block long.
    way: DVec3,
    ticks_left: u32,
    /// It is on its way: a speed too low means that it was stopped.
    moving: bool,
    hit: bool,
}

impl GoalContext<'_> {
    fn charge_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    pub(super) fn aquatic_charge_can_start(&mut self) -> bool {
        let (Some(goal), Some(target)) = (self.config::<AquaticChargeGoal>(), self.charge_target())
        else {
            return false;
        };
        goal.speed > 0.0
            && self.tick >= self.states.charge.ready_at
            && self.body.liquid == Some(LiquidKind::Water)
            && self.body.feet.distance(target.feet()) <= goal.max_distance
            && self.sees(&target)
    }

    pub(super) fn aquatic_charge_start(&mut self) {
        self.nav.stop(self.movement);
        let (Some(goal), Some(target)) = (self.config::<AquaticChargeGoal>(), self.charge_target())
        else {
            return;
        };
        let middle = |aabb: Aabb| (aabb.min + aabb.max) / 2.0;
        let to = middle(target.aabb) - middle(self.aabb());
        let ticks = (to.length() + goal.overshoot) / goal.speed;
        self.states.charge.charge = Some(Charge {
            way: to.try_normalize().unwrap_or(DVec3::Y),
            ticks_left: ticks.ceil().max(1.0) as u32,
            moving: false,
            hit: false,
        });
    }

    pub(super) fn aquatic_charge_can_continue(&self) -> bool {
        let (Some(goal), Some(charge)) = (
            self.config::<AquaticChargeGoal>(),
            self.states.charge.charge,
        ) else {
            return false;
        };
        let stopped = charge.moving && self.velocity.length() < goal.speed * STOPPED_SHARE;
        charge.ticks_left > 0 && !stopped && self.body.liquid == Some(LiquidKind::Water)
    }

    pub(super) fn aquatic_charge_tick(&mut self) {
        let (Some(goal), Some(mut charge)) = (
            self.config::<AquaticChargeGoal>(),
            self.states.charge.charge,
        ) else {
            return;
        };
        let step = charge.way * goal.speed;
        if !charge.hit
            && let Some(target) = self.charge_target()
        {
            let reach = self.aabb().inflate(DVec3::splat(goal.reach));
            let path = reach.expand_towards(step);
            if path.intersects(&target.aabb) {
                charge.hit = true;
                self.effects.charged_into = Some(target.entity);
            }
        }
        charge.ticks_left = charge.ticks_left.saturating_sub(1);
        charge.moving = true;
        self.states.charge.charge = Some(charge);
        let ahead = self.body.feet + charge.way * AIM_AHEAD;
        self.movement.set_swim_wanted(ahead, 1.0, false);
        self.effects.leap = Some(step);
    }

    pub(super) fn aquatic_charge_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.charge.charge = None;
        let rest = self
            .config::<AquaticChargeGoal>()
            .map_or(0, |goal| goal.cooldown.draw(self.rng));
        self.states.charge.ready_at = self.tick + rest;
    }
}
