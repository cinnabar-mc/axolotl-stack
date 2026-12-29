//! `minecraft:behavior.avoid_mob_type`: walk away from nearby actors of the
//! listed types.
//!
//! The goal may start when an actor matching one of the entries' filters
//! (the actor as `other`) is within that entry's `max_dist` of the mob, a mob
//! moreover nearer than [`MOB_NOTICED`], and, unless `ignore_visibility`, in the mob's sight; the nearest such
//! actor is avoided. A random position up to `avoid_target_xz` away
//! horizontally and `avoid_target_y` vertically, not toward the avoided
//! actor, becomes the flee target when it is at least the entry's
//! `max_flee` from the actor and a path reaches it. The mob walks there at the entry's walk
//! speed, at its sprint speed while the actor is within the goal's
//! `sprint_distance`, until the path ends, which may be past `max_flee`
//! (BDS 1.26.51 skeletons fled a wolf to 14 to 18 blocks; `max_flee` is
//! 10).
//!
//! An entry with `check_if_outnumbered` counts only actors whose group is
//! larger than the mob's (`super::group`). `remove_target`, the flee sound
//! and `on_escape_event` are the hoglin's and the piglin's: BDS 1.26.71's piglin
//! forgot the player it hunted in the tick it set off, and fired the event as it
//! arrived. That it forgets one it took on the way is not measured.
//!
//! A swimmer that saw no one to avoid looks again on its turn, once in
//! [`SWIM_SEARCH_TICKS`]; the others look every tick (that skeleton was off
//! on its third).

use bevy_ecs::prelude::Entity;
use glam::DVec3;
use rand::Rng;

use super::goals::GoalContext;
use super::sensing::can_see;
use super::targeting::Candidate;
use super::turns::next_turn;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::components::Player;
use crate::entity::mob::components::caravan::strength_of;
use crate::entity::mob::components::{AvoidEntry, AvoidMobTypeGoal};
use crate::entity::mob::constants::SWIM_SEARCH_TICKS;
use crate::entity::mob::events::MobFacts;

/// These flee a mob only when it is nearer than this, whatever `max_dist` says (BDS
/// 1.26.71, `mob/testdata/bds-1.26.71-nether.json`, `flees_at`: piglins with 6 and
/// hoglins with 10 ran from mobs 3 and 3.5 blocks away at once and never from 4.5 to
/// 10.5, whichever way they looked; spiders with 6 ran from an armadillo at 2.5, 3.5
/// and 3.9 in two runs of two each, and at 4.5, 5.5 and 7.5 in none).
///
/// Two more kinds were tried and fit no such line, so they keep `max_dist`: creepers
/// ran from a cat in two runs of two at 2.5, one of two at 3.5 and none from 3.9 on;
/// villagers from a zombie in both at 2.5 and 3.5, none at 3.9 and 4.5, and one of two
/// at 5.5 and at 7.5. The others were not compared and keep it too, as all do for
/// players.
const MOB_NOTICED: f64 = 4.0;
const NOTICES_LATE: [ActorType; 3] = [ActorType::Piglin, ActorType::Hoglin, ActorType::Spider];

/// Runtime state of the avoid goal.
#[derive(Debug, Default)]
pub struct AvoidState {
    /// The actor fled from and the entry it matched.
    avoided: Option<(Entity, usize)>,
    /// The last look found an actor to avoid.
    alarmed: bool,
    /// The goal runs (`is_avoiding_mobs`).
    pub(super) fleeing: bool,
}

impl GoalContext<'_> {
    /// The nearest actor the goal avoids, with the entry it matches.
    fn avoid_candidate(&self, goal: &AvoidMobTypeGoal) -> Option<(Candidate, usize)> {
        let reach = goal
            .entries
            .iter()
            .map(|entry| f64::from(entry.max_dist))
            .fold(0.0, f64::max);
        let own = self.aabb();
        let area = own.inflate(DVec3::new(reach, 3.0, reach));
        let eye = self.self_eye();
        let late = self
            .archetype
            .actor_type
            .is_some_and(|actor| NOTICES_LATE.contains(&actor));
        let mobs = self.nearby.mobs_in(area).map(|m| m.entity);
        let players = self
            .nearby
            .players_within(self.body.feet, reach + 3.0)
            .map(|p| p.entity);
        mobs.chain(players)
            .filter(|&other| other != self.entity)
            .filter_map(|other| Candidate::of(self.world, other))
            .filter_map(|candidate| {
                let distance = self.body.feet.distance(candidate.pos);
                let entry = goal.entries.iter().position(|entry| {
                    distance <= f64::from(entry.max_dist)
                        && (!late
                            || distance < MOB_NOTICED
                            || self.world.get::<Player>(candidate.entity).is_some())
                        && self.avoids(entry, candidate.entity)
                        && (!entry.check_if_outnumbered || self.outnumbered_by(candidate.entity))
                })?;
                (goal.ignore_visibility || can_see(self.world, eye, candidate.eye))
                    .then_some((candidate, entry))
            })
            .min_by(|(a, _), (b, _)| {
                self.body
                    .feet
                    .distance_squared(a.pos)
                    .total_cmp(&self.body.feet.distance_squared(b.pos))
            })
    }

    pub(super) fn avoids(&self, entry: &AvoidEntry, other: Entity) -> bool {
        let facts = MobFacts {
            world: self.world,
            entity: self.entity,
            other: Some(other),
        };
        entry.filter.evaluate(&facts)
    }

    /// Whether a swimmer looks for actors to avoid this tick: only when it
    /// may search a path away from them, and on its turn unless one is near.
    fn swimmer_looks_out(&self) -> bool {
        self.swimming()
            && self.tick >= self.states.swimmer.search_at
            && (self.states.avoid.alarmed
                || next_turn(self.world, self.entity, self.tick, SWIM_SEARCH_TICKS) == self.tick)
    }

    pub(super) fn avoid_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<AvoidMobTypeGoal>() else {
            return false;
        };
        if self.swims_only() && !self.swimmer_looks_out() {
            return false;
        }
        // A glider has no path to flee on (`glide`): it only stops diving.
        if self.glides() || !self.may_search() {
            return false;
        }
        let found = self.avoid_candidate(goal);
        self.states.avoid.alarmed = found.is_some();
        let Some((avoided, entry)) = found else {
            return false;
        };
        // `probability_per_strength`: how likely it runs, each tick, for each
        // point of the other's strength (a llama's). All 60 wolves of BDS
        // 1.26.71 ran within 22 ticks, those before llamas of strength 3 and
        // more within 7.
        let strength = strength_of(self.world, avoided.entity).max(0) as f32;
        if strength > 0.0 && self.rng.r#gen::<f32>() >= goal.caution * strength {
            return false;
        }
        let (xz, y) = (goal.avoid_target_xz, goal.avoid_target_y);
        let Some(target) = self.prepare_random_path(xz, y, Some(avoided.pos)) else {
            return false;
        };
        // The flight must end at least `max_flee` from the actor (measured:
        // 23 BDS 1.26.51 skeletons fleeing a wolf from 2 blocks all stopped
        // 12 to 21 blocks from it; `max_flee` is 10).
        let max_flee = f64::from(goal.entries[entry].max_flee);
        if target.distance(avoided.pos) < max_flee {
            return false;
        }
        self.states.avoid.avoided = Some((avoided.entity, entry));
        true
    }

    pub(super) fn avoid_start(&mut self) {
        self.states.avoid.fleeing = true;
        let speed = self.avoid_entry().map_or(1.0, |e| e.walk_speed_multiplier);
        self.follow_staged(speed);
        if self
            .config::<AvoidMobTypeGoal>()
            .is_some_and(|goal| goal.remove_target)
        {
            self.forget_target();
        }
    }

    fn avoid_entry(&self) -> Option<&AvoidEntry> {
        let (_, index) = self.states.avoid.avoided?;
        self.config::<AvoidMobTypeGoal>()?.entries.get(index)
    }

    fn avoided_distance(&self) -> Option<f64> {
        let (avoided, _) = self.states.avoid.avoided?;
        Some(
            self.body
                .feet
                .distance(Candidate::of(self.world, avoided)?.pos),
        )
    }

    /// The mob flees until its path ends, past `max_flee` (measured: BDS
    /// 1.26.51 skeletons fled a wolf to 14 to 18 blocks, `max_flee` 10).
    pub(super) fn avoid_can_continue(&mut self) -> bool {
        self.avoid_entry().is_some() && self.avoided_distance().is_some() && !self.nav.is_done()
    }

    pub(super) fn avoid_tick(&mut self) {
        let (Some(entry), Some(distance)) = (self.avoid_entry(), self.avoided_distance()) else {
            return;
        };
        let speed = if distance < f64::from(entry.sprint_distance) {
            entry.sprint_speed_multiplier
        } else {
            entry.walk_speed_multiplier
        };
        self.nav.set_speed(speed);
        if let Some(goal) = self.config::<AvoidMobTypeGoal>() {
            self.flee_sound(&goal.sound);
        }
    }

    /// The flight ends (its path did, or another goal took over): with
    /// `remove_target` the mob forgets a target it took on the way, and
    /// `on_escape_event` fires.
    pub(super) fn avoid_stop(&mut self) {
        self.states.avoid.avoided = None;
        self.states.avoid.fleeing = false;
        self.nav.stop(self.movement);
        let Some(goal) = self.config::<AvoidMobTypeGoal>().filter(|_| !self.dying()) else {
            return;
        };
        if goal.remove_target {
            self.forget_target();
        }
        self.effects.events.extend(goal.on_escape.iter().cloned());
    }
}
