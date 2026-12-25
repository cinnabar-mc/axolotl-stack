//! `minecraft:behavior.go_home`: walk back to where the mob spawned
//! ([`Home`]).
//!
//! One tick in `interval` a mob farther than `goal_radius` from its home
//! sets off. A path reaches 16 blocks, so a longer way home is walked in
//! legs: at most [`GO_HOME_LEG`] blocks straight toward it, the next one
//! made within `calculate_new_path_radius` of the leg's end. A leg without
//! a path is tried shorter twice, then the goal fails (`on_failed`; the
//! piglin brute gives up going home for good). `on_home` fires when it
//! arrives, or when a mob that is home already draws its tick. BDS's legs are
//! not measured.

use glam::DVec3;
use rand::Rng;

use super::goals::GoalContext;
use crate::entity::mob::components::{GoHomeGoal, Home};
use crate::entity::mob::constants::GO_HOME_LEG;

impl GoalContext<'_> {
    /// The way home, `None` when the mob is there or has none.
    fn way_home(&self, goal: &GoHomeGoal) -> Option<DVec3> {
        let way = self.config::<Home>()?.0 - self.body.feet;
        (way.length() > goal.goal_radius).then_some(way)
    }

    /// Stage a path along `way`; when none is found, the goal has failed.
    fn stage_leg(&mut self, goal: &GoHomeGoal, way: DVec3) -> bool {
        let length = way.length();
        let feet = self.body.feet;
        let found = [1.0, 0.75, 0.5].into_iter().any(|share| {
            let leg = way * (GO_HOME_LEG * share / length).min(1.0);
            self.path_toward(feet + leg)
        });
        if !found {
            self.effects.events.extend(goal.on_failed.iter().cloned());
        }
        found
    }

    pub(super) fn go_home_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<GoHomeGoal>() else {
            return false;
        };
        if self.rng.gen_range(0..goal.interval) != 0 {
            return false;
        }
        let Some(way) = self.way_home(goal) else {
            // There already: a turtle that mated on its own beach.
            if self.config::<Home>().is_some() {
                self.effects.events.extend(goal.on_home.iter().cloned());
            }
            return false;
        };
        self.stage_leg(goal, way)
    }

    pub(super) fn go_home_start(&mut self) {
        let speed = self
            .config::<GoHomeGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn go_home_can_continue(&mut self) -> bool {
        self.config::<GoHomeGoal>()
            .is_some_and(|goal| self.way_home(goal).is_some())
            && !self.nav.is_done()
    }

    pub(super) fn go_home_tick(&mut self) {
        let Some(goal) = self.config::<GoHomeGoal>() else {
            return;
        };
        let leg_end = self
            .nav
            .current()
            .and_then(|(_, path)| path.last())
            .map(|waypoint| waypoint.feet);
        let near_end =
            leg_end.is_some_and(|end| end.distance(self.body.feet) <= goal.new_path_radius);
        if near_end
            && let Some(way) = self.way_home(goal)
            && way.length() > goal.new_path_radius
            && self.stage_leg(goal, way)
        {
            self.follow_staged(goal.speed_multiplier);
        }
    }

    pub(super) fn go_home_stop(&mut self) {
        self.nav.stop(self.movement);
        if let Some(goal) = self.config::<GoHomeGoal>()
            && self.way_home(goal).is_none()
        {
            self.effects.events.extend(goal.on_home.iter().cloned());
        }
    }
}
