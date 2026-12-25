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
//! Provisional: the goal's place among the authored ones
//! ([`LEASH_GOAL_PRIORITY`]) and how near it stops ([`STOP_DISTANCE`]).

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
/// Ticks between two path searches: to a holder that moves, and after one
/// that found no way.
const REPATH_TICKS: u64 = 10;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct LeashWalk {
    /// No path is searched before this tick.
    next_search: u64,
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

    /// Search a path to the holder into the staging buffer, at most once in
    /// [`REPATH_TICKS`]. A knot is inside its fence, so the way leads to the
    /// side of the fence nearest to the mob that it can reach.
    fn path_to_holder(&mut self, holder: Entity, at: DVec3) -> bool {
        if self.tick < self.states.leash.next_search {
            return false;
        }
        self.states.leash.next_search = self.tick + REPATH_TICKS;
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
        self.config::<WalkNavigationConfig>().is_some()
            && self.past_soft_distance(at)
            && self.path_to_holder(holder, at)
    }

    pub(super) fn leash_can_continue(&self) -> bool {
        !self.nav.is_done()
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
