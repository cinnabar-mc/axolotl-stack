//! `minecraft:behavior.follow_mob`: the mob tags along with another one (the
//! wild parrot with any, the ghastling with players and grown animals).
//!
//! Once in [`SEARCH_TICKS`] a mob without a companion looks around within
//! `search_range` and takes the nearest of its `preferred_actor_type`, else any
//! of those the `filters` let through; without filters, whom the published
//! description names. It goes after its companion until it is within
//! `stop_distance`, and lets go when that is reached, gone or out of range.
//!
//! Provisional: how often it looks, that it lets go once it is there (so the
//! next companion may be another), and that it looks at whom it follows.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use rand::seq::SliceRandom;

use super::goals::{Goal, GoalContext};
use super::targeting::Candidate;
use crate::entity::components::Player;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::MobKind;
use crate::entity::mob::archetype::MobArchetype;
use crate::entity::mob::components::FollowMobGoal;
use crate::entity::mob::constants::{PET_HEAD_TURN, PET_REPATH_TICKS};
use crate::entity::mob::events::MobFacts;
use unastar_data::actor_identifiers::ActorType;

/// Ticks between two looks around for a companion. A bound on search work, not
/// a behaviour value.
const SEARCH_TICKS: u64 = 20;

/// Runtime state of the goal.
#[derive(Debug, Default)]
pub struct FollowState {
    companion: Option<Entity>,
    next_search: u64,
    /// Ticks until the path is searched again.
    repath: u32,
}

/// The spec of the goal `entity` carries.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    out.extend(entity.get::<FollowMobGoal>().map(|goal| GoalSpec {
        id: Goal::FollowMob.id(),
        kind: GoalKind::Normal,
        priority: goal.priority,
        controls: goal.controls,
    }));
}

/// The published default: no player, no water animal, none of `own` kind.
fn follows_by_default(world: &World, own: &MobArchetype, other: Entity) -> bool {
    use ActorType as A;
    world.get::<MobKind>(other).is_some_and(|kind| {
        !kind.0.is_same_kind(own)
            && !matches!(
                kind.0.actor_type,
                Some(
                    A::Squid
                        | A::GlowSquid
                        | A::Cod
                        | A::Salmon
                        | A::Pufferfish
                        | A::Tropicalfish
                        | A::Tadpole
                        | A::Dolphin
                )
            )
    })
}

impl GoalContext<'_> {
    /// Whether the mob may tag along with `other`.
    fn accompanies(&self, goal: &FollowMobGoal, other: Entity) -> bool {
        match &goal.filter {
            Some(filter) => filter.evaluate(&MobFacts {
                world: self.world,
                entity: self.entity,
                other: Some(other),
            }),
            None => follows_by_default(self.world, self.archetype, other),
        }
    }

    fn is_preferred(&self, goal: &FollowMobGoal, other: Entity) -> bool {
        goal.preferred.as_deref().is_some_and(|wanted| {
            if self.world.get::<Player>(other).is_some() {
                return wanted == ActorType::Player.name();
            }
            self.world
                .get::<MobKind>(other)
                .is_some_and(|kind| &*kind.0.identifier == wanted)
        })
    }

    /// The companion to go after now, if there is one.
    fn find_companion(&mut self, goal: &FollowMobGoal) -> Option<Entity> {
        let feet = self.body.feet;
        let reach = goal.stop_distance..=goal.search_range;
        let mobs = self
            .nearby
            .mobs_in(self.aabb().inflate(DVec3::splat(goal.search_range)))
            .filter(|mob| !mob.dead && mob.entity != self.entity)
            .map(|mob| (mob.entity, mob.feet));
        let players = self
            .nearby
            .players_within(feet, goal.search_range)
            .map(|player| (player.entity, player.feet));
        let found: Vec<(Entity, f64)> = mobs
            .chain(players)
            .map(|(other, at)| (other, at, at.distance(feet)))
            .filter(|(_, _, distance)| reach.contains(distance))
            .filter(|(other, at, _)| {
                (!goal.keeps_home || self.within_home(*at, false)) && self.accompanies(goal, *other)
            })
            .map(|(other, _, distance)| (other, distance))
            .collect();
        found
            .iter()
            .filter(|(other, _)| self.is_preferred(goal, *other))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .or_else(|| found.choose(self.rng))
            .map(|(other, _)| *other)
    }

    pub(super) fn follow_mob_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FollowMobGoal>() else {
            return false;
        };
        if self.tick < self.states.follow.next_search || !self.may_search() {
            return false;
        }
        // Spread, so that a flock does not look around in one tick.
        self.states.follow.next_search =
            self.tick + SEARCH_TICKS + self.rng.gen_range(0..SEARCH_TICKS / 4);
        self.states.follow.companion = self.find_companion(goal);
        self.states.follow.companion.is_some()
    }

    /// The companion while it is to be followed.
    fn companion(&self, goal: &FollowMobGoal) -> Option<Candidate> {
        let companion = Candidate::of(self.world, self.states.follow.companion?)?;
        let distance = companion.feet().distance(self.body.feet);
        (distance > goal.stop_distance
            && distance <= goal.search_range
            && (!goal.keeps_home || self.within_home(companion.feet(), false)))
        .then_some(companion)
    }

    pub(super) fn follow_mob_can_continue(&self) -> bool {
        self.config::<FollowMobGoal>()
            .is_some_and(|goal| self.companion(goal).is_some())
    }

    pub(super) fn follow_mob_start(&mut self) {
        self.states.follow.repath = 0;
    }

    pub(super) fn follow_mob_tick(&mut self) {
        let Some(goal) = self.config::<FollowMobGoal>() else {
            return;
        };
        let Some(companion) = self.companion(goal) else {
            return;
        };
        self.look.look_at(companion.pos, PET_HEAD_TURN);
        if self.states.follow.repath > 0 {
            self.states.follow.repath -= 1;
            return;
        }
        self.states.follow.repath = PET_REPATH_TICKS;
        self.repath_toward(companion.feet(), goal.speed_multiplier);
    }

    pub(super) fn follow_mob_stop(&mut self) {
        self.states.follow.companion = None;
        self.nav.stop(self.movement);
    }
}
