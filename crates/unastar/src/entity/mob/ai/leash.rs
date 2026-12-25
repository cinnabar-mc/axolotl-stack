//! Walking after the holder of a lead.
//!
//! A mob farther from its holder than its lead's `soft_distance` "starts
//! pathfinding toward the leash holder, if able"
//! (`minecraft_leashable.form.json`). No definition authors this goal; every
//! mob with `minecraft:leashable` has it. On BDS 1.26.51
//! (`mob/testdata/bds-1.26.51-lead-name-tag.jsonl`) a cow tied to a fence
//! 4.48 blocks away set off with the next tick at speed 1 (its full movement
//! speed, faster than its stroll at 0.8), kept walking inside the soft
//! distance and kept its head on the player it was looking at, so the goal
//! takes the mob's movement and not its look. It walked towards the side of
//! the fence nearest to it.
//!
//! A sitting pet stays seated: the goal comes before
//! `behavior.stay_while_sitting` and would walk it otherwise.
//!
//! Provisional: the goal's place among the authored ones
//! ([`LEASH_GOAL_PRIORITY`]), how near it stops ([`STOP_DISTANCE`]) and how
//! often it looks for a way ([`LeashWalk::wait`]).

use bevy_ecs::prelude::Entity;
use glam::DVec3;

use super::goals::GoalContext;
use crate::entity::mob::components::WalkNavigationConfig;
use crate::entity::mob::leash::knot::LeashKnot;
use crate::entity::mob::leash::{Leashed, holder_feet};

/// After panicking (1 for the vanilla animals), before everything else.
pub const LEASH_GOAL_PRIORITY: i32 = 2;
/// The mob walks at its full speed.
const SPEED: f32 = 1.0;
/// The walk ends this close to the holder: Java Edition's distance. The BDS
/// cow was held up by the player 3.1 blocks from its knot.
const STOP_DISTANCE: f64 = 2.0;
/// Ticks between two path searches to a holder that can be reached.
const REPATH_TICKS: u64 = 10;
/// The most often that wait doubles while no way is found: a mob penned up
/// away from its knot looks every 8 seconds, four searches (one per side of
/// the fence) each time.
const MAX_DOUBLINGS: u32 = 4;
/// A holder that moved farther than this since the last search may be
/// reachable now.
const HOLDER_MOVED: f64 = 1.0;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct LeashWalk {
    last: Option<Search>,
}

/// A path search, for the wait until the next one.
#[derive(Debug, Clone, Copy)]
struct Search {
    tick: u64,
    /// Where the holder was.
    holder: DVec3,
    /// Searches in a row, this one included, that found no way to it.
    failures: u32,
}

impl LeashWalk {
    /// Ticks from the last search to the next one, to a holder at `at`:
    /// doubled with every search that found no way to where it still is.
    fn wait(last: &Search, at: DVec3) -> u64 {
        if last.holder.distance_squared(at) > HOLDER_MOVED * HOLDER_MOVED {
            REPATH_TICKS
        } else {
            REPATH_TICKS << last.failures.min(MAX_DOUBLINGS)
        }
    }

    fn may_search(&self, tick: u64, at: DVec3) -> bool {
        self.last
            .is_none_or(|last| tick >= last.tick + Self::wait(&last, at))
    }

    fn searched(&mut self, tick: u64, at: DVec3, found: bool) {
        let before = self
            .last
            .filter(|last| last.holder.distance_squared(at) <= HOLDER_MOVED * HOLDER_MOVED)
            .map_or(0, |last| last.failures);
        self.last = Some(Search {
            tick,
            holder: at,
            failures: if found { 0 } else { before.saturating_add(1) },
        });
    }
}

impl GoalContext<'_> {
    /// The holder and where it is.
    fn leash_holder(&self) -> Option<(Entity, DVec3)> {
        let holder = self.config::<Leashed>()?.holder?;
        Some((holder, holder_feet(self.world, holder)?))
    }

    fn past_soft_distance(&self, holder: DVec3) -> bool {
        self.config::<Leashed>().is_some_and(|lead| {
            holder.distance_squared(self.body.feet)
                > lead.rules.soft_distance * lead.rules.soft_distance
        })
    }

    /// Search a path to the holder into the staging buffer, unless the last
    /// search was too short a while ago ([`LeashWalk::wait`]).
    fn path_to_holder(&mut self, holder: Entity, at: DVec3) -> bool {
        if !self.states.leash.may_search(self.tick, at) {
            return false;
        }
        let found = self.search_holder(holder, at);
        self.states.leash.searched(self.tick, at, found);
        found
    }

    /// A knot is inside its fence, so the way leads to the side of the fence
    /// nearest to the mob that it can reach.
    fn search_holder(&mut self, holder: Entity, at: DVec3) -> bool {
        if self.world.get::<LeashKnot>(holder).is_none() {
            return self.path_toward(at);
        }
        let feet = self.body.feet;
        let mut sides = [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z].map(|side| at + side);
        sides.sort_by(|a, b| {
            a.distance_squared(feet)
                .total_cmp(&b.distance_squared(feet))
        });
        sides.into_iter().any(|side| self.path_toward(side))
    }

    pub(super) fn leash_can_start(&mut self) -> bool {
        let Some((holder, at)) = self.leash_holder() else {
            return false;
        };
        !self.sitting()
            && self.config::<WalkNavigationConfig>().is_some()
            && self.past_soft_distance(at)
            && self.path_to_holder(holder, at)
    }

    pub(super) fn leash_can_continue(&self) -> bool {
        !self.sitting()
            && !self.nav.is_done()
            && self.leash_holder().is_some_and(|(_, at)| {
                at.distance_squared(self.body.feet) > STOP_DISTANCE * STOP_DISTANCE
            })
    }

    pub(super) fn leash_start(&mut self) {
        self.follow_staged(SPEED);
    }

    pub(super) fn leash_tick(&mut self) {
        if let Some((holder, at)) = self.leash_holder()
            && self.past_soft_distance(at)
            && self.path_to_holder(holder, at)
        {
            self.follow_staged(SPEED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ticks at which a mob looks for a way to `holder`.
    fn searches(walk: &mut LeashWalk, holder: DVec3, ticks: std::ops::Range<u64>) -> Vec<u64> {
        ticks
            .filter(|&tick| {
                let search = walk.may_search(tick, holder);
                if search {
                    walk.searched(tick, holder, false);
                }
                search
            })
            .collect()
    }

    #[test]
    fn a_mob_that_finds_no_way_looks_ever_less_often_until_its_holder_moves() {
        let mut walk = LeashWalk::default();
        let knot = DVec3::new(0.5, 64.25, 0.5);
        let tried = searches(&mut walk, knot, 0..1_000);
        assert_eq!(tried, [0, 20, 60, 140, 300, 460, 620, 780, 940]);
        assert!(!walk.may_search(1_000, knot));
        // The holder went somewhere else: a new way may be there.
        let elsewhere = knot + DVec3::X * 2.0;
        assert!(walk.may_search(1_000, elsewhere));
        // A way found starts over.
        walk.searched(1_000, elsewhere, true);
        assert!(!walk.may_search(1_009, elsewhere));
        assert!(walk.may_search(1_010, elsewhere));
    }
}
