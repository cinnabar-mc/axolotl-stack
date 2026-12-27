//! The iron golem's goals `minecraft:behavior.target_when_pushed` and
//! `minecraft:behavior.move_towards_target`.
//!
//! What they do follows their published descriptions; the per-tick chance of
//! the first and the random point of the second are Java Edition's (one monster
//! in twenty per tick it is pushed by, and a random position up to 16 blocks off
//! toward the target). Measured on BDS 1.26.71: a golem that a monster pushes
//! from a ledge it can't get to never takes it, in 18 golems and 10,800 ticks
//! (`testdata/bds-1.26.71-golems.json`, `pushed`).

use glam::DVec3;
use rand::Rng;

use super::goals::GoalContext;
use super::targeting::{Candidate, TargetSource};
use crate::entity::mob::components::{MoveTowardsTargetGoal, TargetWhenPushedGoal};
use crate::entity::mob::constants::{
    ENTITY_PUSH_REACH, MOVE_TOWARDS_TARGET_XZ, MOVE_TOWARDS_TARGET_Y,
};

/// A pusher higher than this over the golem's feet is out of its reach: a way that
/// ends below it counts as one (`must_reach`) for the other goals.
const LEDGE: f64 = 1.5;

impl GoalContext<'_> {
    /// A living mob whose box touches this mob's push reach, drawn by the
    /// goal's chance and passing its entries.
    pub(super) fn pushed_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<TargetWhenPushedGoal>() else {
            return false;
        };
        let reach = DVec3::new(ENTITY_PUSH_REACH, 0.0, ENTITY_PUSH_REACH);
        let area = self.aabb().inflate(reach);
        let nearby = self.nearby;
        for mob in nearby.mobs_in(area) {
            if mob.entity == self.entity || mob.dead || self.rng.r#gen::<f32>() >= goal.chance {
                continue;
            }
            let Some(candidate) = Candidate::of(self.world, mob.entity) else {
                continue;
            };
            if !candidate.aabb.intersects(&area)
                || candidate.feet().y - self.body.feet.y > LEDGE
            {
                continue;
            }
            if let Some(entry) = self.can_attack(&goal.base, &candidate, false) {
                self.stage_target(candidate.entity, entry);
                return true;
            }
        }
        false
    }

    pub(super) fn pushed_start(&mut self) {
        if let Some(goal) = self.config::<TargetWhenPushedGoal>() {
            self.start_staged_target(&goal.base, TargetSource::Pushed);
        }
    }

    pub(super) fn pushed_can_continue(&mut self) -> bool {
        self.config::<TargetWhenPushedGoal>()
            .is_some_and(|goal| self.keep_target(&goal.base))
    }

    /// The target, while it is within the goal's radius.
    fn target_to_approach(&self) -> Option<(Candidate, f32)> {
        let goal = self.config::<MoveTowardsTargetGoal>()?;
        let target = Candidate::of(self.world, self.states.targets.target?)?;
        let near = target.feet().distance_squared(self.body.feet)
            <= goal.within_radius * goal.within_radius;
        near.then_some((target, goal.speed_multiplier))
    }

    pub(super) fn approach_can_start(&mut self) -> bool {
        let Some((target, _)) = self.target_to_approach() else {
            return false;
        };
        // Away from the point opposite the target is toward the target.
        let opposite = self.body.feet * 2.0 - target.feet();
        self.prepare_random_path(
            MOVE_TOWARDS_TARGET_XZ,
            MOVE_TOWARDS_TARGET_Y,
            Some(opposite),
        )
        .is_some()
    }

    pub(super) fn approach_start(&mut self) {
        let speed = self
            .config::<MoveTowardsTargetGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn approach_can_continue(&self) -> bool {
        !self.nav.is_done() && self.target_to_approach().is_some()
    }
}
