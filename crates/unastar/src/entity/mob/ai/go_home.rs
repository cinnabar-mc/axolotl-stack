//! `minecraft:behavior.go_home`: walk (or fly) back to where the mob spawned
//! ([`Home`]), and `minecraft:behavior.move_towards_home_restriction`: come
//! back within the [`HomeRestriction`] around it.
//!
//! One tick in `interval` a mob farther than `goal_radius` from its home
//! sets off. A path reaches 16 blocks, so a longer way home is walked in
//! legs: at most [`GO_HOME_LEG`] blocks straight toward it, the next one
//! made within `calculate_new_path_radius` of the leg's end. A leg without
//! a path is tried shorter twice, then the goal fails (`on_failed`; the
//! piglin brute gives up going home for good). A flyer searches one path in a
//! few ticks (`super::flight`), so its first leg without one fails the goal; a
//! tick in which it may not search counts for nothing. `on_home` fires when
//! the mob arrives, also when it is home already as its tick comes; its filters
//! are about the block the home is in. BDS's legs are not measured.

use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::GoalContext;
use crate::entity::mob::components::block_trigger::{BlockEvent, BlockTrigger};
use crate::entity::mob::components::{GoHomeGoal, Home, HomeRestriction, HomeRestrictionGoal};
use crate::entity::mob::constants::GO_HOME_LEG;
use crate::entity::systems::BlockSource;

/// Ticks between two searches for a way back into the restriction.
const HOME_SEARCH_TICKS: u64 = 20;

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
        // A flyer that may not search now has not failed.
        if self.rng.gen_range(0..goal.interval) != 0 || !self.may_search() {
            return false;
        }
        let Some(way) = self.way_home(goal) else {
            // Home already: what waits there happens without a path.
            self.states.staging.clear();
            return self.home_awaits(goal);
        };
        self.stage_leg(goal, way)
    }

    /// Whether an event is due where the mob's home is.
    fn home_awaits(&self, goal: &GoHomeGoal) -> bool {
        self.config::<Home>().is_some_and(|home| {
            let block = home.0.floor().as_ivec3();
            goal.on_home
                .iter()
                .any(|trigger| trigger.passes(self.world, self.entity, block))
        })
    }

    /// Ask for the events of `triggers` that are due at the block `pos`.
    pub(super) fn fire_at_block(&mut self, triggers: &[BlockTrigger], pos: IVec3) {
        for trigger in triggers {
            if !trigger.passes(self.world, self.entity, pos) {
                continue;
            }
            match &trigger.event {
                BlockEvent::Mob(event) => self.effects.events.push(event.clone()),
                BlockEvent::EnterHive => self.effects.hive = Some(pos),
            }
        }
    }

    /// The middle of the restriction, `None` while it does not hold.
    pub(super) fn home_centre(&self, restriction: &HomeRestriction) -> Option<DVec3> {
        let home = self.config::<Home>()?.0;
        let Some(blocks) = &restriction.blocks else {
            return Some(home);
        };
        let state = self.world.block_at(home.floor().as_ivec3())?;
        let there = |&(first, last): &(u32, u32)| (first..=last).contains(&state);
        blocks.iter().any(there).then_some(home)
    }

    /// The way back into the restriction for a mob outside of it.
    fn way_back(&self) -> Option<DVec3> {
        let restriction = self.config::<HomeRestriction>()?;
        let way = self.home_centre(restriction)? - self.body.feet;
        (way.length() > restriction.radius).then_some(way)
    }

    pub(super) fn restriction_can_start(&mut self) -> bool {
        if self.config::<HomeRestrictionGoal>().is_none() || !self.may_search() {
            return false;
        }
        // One look a second is enough for a mob that cannot get back.
        if self.tick < self.states.home_search {
            return false;
        }
        let Some(way) = self.way_back() else {
            return false;
        };
        self.states.home_search = self.tick + HOME_SEARCH_TICKS;
        self.path_toward(self.body.feet + way.clamp_length_max(GO_HOME_LEG))
    }

    pub(super) fn restriction_start(&mut self) {
        let speed = self
            .config::<HomeRestrictionGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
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
            && self.may_search()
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
            && let Some(home) = self.config::<Home>()
        {
            self.fire_at_block(&goal.on_home, home.0.floor().as_ivec3());
        }
    }
}
