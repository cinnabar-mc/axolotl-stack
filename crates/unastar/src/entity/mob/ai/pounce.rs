//! `minecraft:behavior.stalk_and_pounce_on_target`: a fox hunting.
//!
//! The mob creeps up on its target (`STALKING`, at `stalk_speed`) while it is
//! within `max_stalk_dist`. Within `pounce_max_dist`, and with the target in
//! sight, it stops and stares for `interest_time` (`INTERESTED`: the client
//! wiggles the fox), then leaps. Landing within `strike_dist` of the target
//! hits it with the mob's `minecraft:attack`; landing elsewhere in a block
//! `stuck_blocks` passes leaves it head down in it (`STUNNED`) for
//! `stuck_time`.
//!
//! `leap_height` is the leap's speed up and `leap_dist` the most it has
//! forward. The published description calls both a distance in blocks, but the
//! Minecraft Wiki has a fox leap about four blocks up: as a speed, the fox's
//! 0.9 lifts it nearly five, as a height it would not clear one. That a
//! shorter leap goes slower, to come down on the target, is ours.

use glam::DVec3;
use jolyne::valentine::actor_flags;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::mob::components::block_filter::BlockFacts;
use crate::entity::mob::components::fox::PounceGoal;
use crate::entity::mob::constants::{
    LIVING_FRICTION_FACTOR, LIVING_GRAVITY, LIVING_VERTICAL_DRAG, POUNCE_HEAD_TURN,
    POUNCE_MAX_AIR_TICKS, POUNCE_REPATH_TICKS,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::systems::BlockSource;

/// What a hunting mob is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Done,
    Stalking,
    /// Staring until the tick.
    Interested(u64),
    /// In the air since the tick.
    Leaping(u64),
    /// Head down in the snow until the tick.
    Stuck(u64),
}

/// Runtime state of the pounce.
#[derive(Debug, Default)]
pub struct PounceState {
    phase: Phase,
    repath: u32,
    /// No search for a way to far prey before this tick: the last one found
    /// none.
    retry: u64,
}

/// The velocity of a leap from `from` that comes down at `to`: `up` at the
/// start and at most `forward` along the ground.
fn leap_velocity(from: DVec3, to: DVec3, up: f64, forward: f64) -> DVec3 {
    // It is added to the speed a standing mob is pressed down with: BDS 1.26.51's
    // foxes rise 4.17 blocks at 0.9 (`measured/mobs/hands.json`, `pounces`).
    let up = up - LIVING_GRAVITY * LIVING_VERTICAL_DRAG;
    // How long the leap is in the air, and how far one block a tick goes in
    // that time.
    let (mut height, mut speed) = (0.0, up);
    let (mut reach, mut pace) = (0.0, 1.0);
    for _ in 0..POUNCE_MAX_AIR_TICKS {
        height += speed;
        reach += pace;
        if speed < 0.0 && height <= to.y - from.y {
            break;
        }
        speed = (speed - LIVING_GRAVITY) * LIVING_VERTICAL_DRAG;
        pace *= LIVING_FRICTION_FACTOR;
    }
    let ground = (to - from).with_y(0.0);
    let velocity = ground.normalize_or_zero() * (ground.length() / reach).min(forward);
    velocity.with_y(up)
}

impl GoalContext<'_> {
    /// The mob's target while it is close enough to be hunted.
    fn stalked(&self, goal: &PounceGoal) -> Option<Candidate> {
        let target = Candidate::of(self.world, self.states.targets.target?)?;
        (target.feet().distance(self.body.feet) <= goal.max_stalk_dist).then_some(target)
    }

    pub(super) fn pounce_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<PounceGoal>() else {
            return false;
        };
        if !self.body.on_ground || self.body.liquid.is_some() {
            return false;
        }
        let Some(prey) = self.stalked(goal) else {
            return false;
        };
        if prey.feet().distance(self.body.feet) <= goal.pounce_max_dist {
            return true;
        }
        if self.tick < self.states.pounce.retry {
            return false;
        }
        // A search that fails has looked at everything the mob can reach.
        let found = self.path_toward(prey.feet());
        if !found {
            self.states.pounce.retry = self.tick + u64::from(POUNCE_REPATH_TICKS);
        }
        found
    }

    pub(super) fn pounce_start(&mut self) {
        let Some(goal) = self.config::<PounceGoal>() else {
            return;
        };
        self.states.pounce = PounceState {
            phase: Phase::Stalking,
            repath: POUNCE_REPATH_TICKS,
            retry: 0,
        };
        self.effects.flags.push((actor_flags::STALKING, true));
        let prey = self.stalked(goal);
        if goal.set_persistent && prey.is_some_and(|prey| prey.player) {
            self.effects.persistent = true;
        }
        if prey.is_some_and(|prey| prey.feet().distance(self.body.feet) > goal.pounce_max_dist) {
            self.follow_staged(goal.stalk_speed);
        } else {
            self.nav.stop(self.movement);
        }
    }

    pub(super) fn pounce_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<PounceGoal>() else {
            return false;
        };
        match self.states.pounce.phase {
            Phase::Done => false,
            Phase::Stalking | Phase::Interested(_) => {
                self.body.liquid.is_none() && self.stalked(goal).is_some()
            }
            Phase::Leaping(since) => self.tick - since <= u64::from(POUNCE_MAX_AIR_TICKS),
            Phase::Stuck(until) => self.tick < until,
        }
    }

    pub(super) fn pounce_tick(&mut self) {
        let Some(goal) = self.config::<PounceGoal>() else {
            return;
        };
        match self.states.pounce.phase {
            Phase::Done | Phase::Stuck(_) => {}
            Phase::Stalking => self.stalk(goal),
            Phase::Interested(until) => {
                let Some(prey) = self.stalked(goal) else {
                    return;
                };
                self.look.look_at(prey.eye, POUNCE_HEAD_TURN);
                if self.tick >= until && self.body.on_ground {
                    self.states.pounce.phase = Phase::Leaping(self.tick);
                    self.effects.leap = Some(leap_velocity(
                        self.body.feet,
                        prey.feet(),
                        goal.leap_height,
                        goal.leap_dist,
                    ));
                }
            }
            // The tick of the leap it still stands on the ground.
            Phase::Leaping(since) if self.tick > since + 1 && self.landed() => self.land(goal),
            Phase::Leaping(_) => {}
        }
    }

    fn landed(&self) -> bool {
        self.body.on_ground || self.body.liquid.is_some()
    }

    fn stalk(&mut self, goal: &PounceGoal) {
        let Some(prey) = self.stalked(goal) else {
            return;
        };
        self.look.look_at(prey.eye, POUNCE_HEAD_TURN);
        let near = prey.feet().distance(self.body.feet) <= goal.pounce_max_dist;
        if near && self.body.on_ground && self.sees(&prey) {
            self.nav.stop(self.movement);
            self.states.pounce.phase = Phase::Interested(self.tick + goal.interest_ticks);
            self.effects.flags.push((actor_flags::INTERESTED, true));
            return;
        }
        self.states.pounce.repath = self.states.pounce.repath.saturating_sub(1);
        if self.states.pounce.repath == 0 {
            self.states.pounce.repath = POUNCE_REPATH_TICKS;
            if self.path_toward(prey.feet()) {
                self.follow_staged(goal.stalk_speed);
            }
        }
    }

    /// The leap is over: hit what is near, or get stuck.
    fn land(&mut self, goal: &PounceGoal) {
        self.states.pounce.phase = Phase::Done;
        let struck = self
            .stalked(goal)
            .filter(|prey| prey.feet().distance(self.body.feet) <= goal.strike_dist);
        if let Some(prey) = struck {
            self.effects.attack = Some(prey.entity);
            return;
        }
        let facts = BlockFacts {
            mob: MobFacts {
                world: self.world,
                entity: self.entity,
                other: None,
            },
            block: self.world.block_at(self.body.feet.floor().as_ivec3()),
        };
        let stuck = goal
            .stuck_blocks
            .as_ref()
            .is_some_and(|filter| filter.evaluate(&facts));
        if stuck {
            self.nav.stop(self.movement);
            self.states.pounce.phase = Phase::Stuck(self.tick + goal.stuck_ticks);
            self.effects.flags.push((actor_flags::STUNNED, true));
        }
    }

    pub(super) fn pounce_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.pounce = PounceState::default();
        for flag in [
            actor_flags::STALKING,
            actor_flags::INTERESTED,
            actor_flags::STUNNED,
        ] {
            self.effects.flags.push((flag, false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follow a leap until it is back at the height it aims for.
    fn fly(from: DVec3, to: DVec3) -> (f64, DVec3) {
        let mut velocity = leap_velocity(from, to, 0.9, 0.8);
        let (mut at, mut highest) = (from, from.y);
        for _ in 0..POUNCE_MAX_AIR_TICKS {
            at += velocity;
            highest = highest.max(at.y);
            if velocity.y < 0.0 && at.y <= to.y {
                break;
            }
            velocity = DVec3::new(
                velocity.x * LIVING_FRICTION_FACTOR,
                (velocity.y - LIVING_GRAVITY) * LIVING_VERTICAL_DRAG,
                velocity.z * LIVING_FRICTION_FACTOR,
            );
        }
        (highest - from.y, at)
    }

    #[test]
    fn a_leap_rises_over_four_blocks_and_comes_down_on_the_prey() {
        let hands: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/hands.json"
        )))
        .unwrap();
        let bds = hands["pounces"]["highest"].as_f64().unwrap();
        for to in [
            DVec3::new(5.0, 0.0, 0.0),
            DVec3::new(-1.0, 0.0, 2.0),
            DVec3::new(3.0, 1.0, -3.0),
        ] {
            let (rise, end) = fly(DVec3::ZERO, to);
            assert!((rise - bds).abs() < 0.01, "{rise} blocks up, BDS {bds}");
            assert!((end - to).with_y(0.0).length() < 0.01, "{end} for {to}");
        }
        // Straight up onto prey it stands on.
        assert_eq!(leap_velocity(DVec3::ZERO, DVec3::ZERO, 0.9, 0.8).x, 0.0);
    }
}
