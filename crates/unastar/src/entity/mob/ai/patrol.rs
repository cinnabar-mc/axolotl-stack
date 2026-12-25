//! What a pillager patrol does until it fights (`entity::spawning::delayed`
//! sends them; the goals are compiled in `mob::components::patrol`).
//!
//! - The captain walks to a random place far away, in legs of [`GO_HOME_LEG`]
//!   blocks, and then to the next (`behavior.move_to_random_block`). A place it
//!   finds no way to is given up.
//! - Its followers stay with the nearest captain they see within
//!   `within_radius` (`behavior.follow_target_captain`).
//! - A member with a target stands and faces it (`behavior.hold_ground`) until
//!   it is within `min_radius`; then the member and those of its kind around it
//!   turn on it (`within_radius_event`). A member that can shoot already does so:
//!   that goal comes first.
//!
//! Provisional: how the place is drawn, the legs, and how often a follower looks
//! for its captain and for a way.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::{Goal, GoalContext};
use super::provoke;
use super::targeting::Candidate;
use crate::entity::components::Position;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::SelfEvent;
use crate::entity::mob::components::patrol::{FollowCaptainGoal, HoldGroundGoal, RandomBlockGoal};
use crate::entity::mob::components::raider::{CelebrateGoal, MoveToVillageGoal};
use crate::entity::mob::components::ravager::KnockbackRoarGoal;
use crate::entity::mob::constants::{GO_HOME_LEG, RAID_HEAD_TURN};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::state::{AttackTarget, Dead};

/// Ticks between two looks for a captain, between two ways to it, and until a
/// captain without a way tries another place.
const LOOK_TICKS: u64 = 20;
const REPATH_TICKS: u64 = 10;
const NO_WAY_TICKS: u64 = 20;
/// The most of its kind a member that holds its ground alerts.
const MOST_ALERTED: usize = 32;

/// Runtime state of the patrol goals.
#[derive(Debug, Default)]
pub struct PatrolState {
    captain: Option<Entity>,
    /// The next tick it looks for a captain or for a way to it.
    next: u64,
    /// The target that came near already.
    met: Option<Entity>,
    /// Where the captain is going, and the next tick it may look for a way.
    place: Option<DVec3>,
    walk_at: u64,
}

/// A member's target came near: those around it learn of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Alarm {
    pub target: Entity,
    pub range: f64,
    pub event: Option<SelfEvent>,
}

/// The patrol's and the raider's goals (`super::raider`, `super::roar`) of
/// `entity`'s composition.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<FollowCaptainGoal>()
            .map(|g| (Goal::FollowCaptain, g.priority, g.controls)),
        entity
            .get::<HoldGroundGoal>()
            .map(|g| (Goal::HoldGround, g.priority, g.controls)),
        entity
            .get::<RandomBlockGoal>()
            .map(|g| (Goal::RandomBlock, g.priority, g.controls)),
        entity
            .get::<MoveToVillageGoal>()
            .map(|g| (Goal::MoveToVillage, g.priority, g.controls)),
        entity
            .get::<KnockbackRoarGoal>()
            .map(|g| (Goal::KnockbackRoar, g.priority, g.controls)),
        entity
            .get::<CelebrateGoal>()
            .map(|g| (Goal::Cheer, g.priority, g.controls)),
    ];
    out.extend(
        goals
            .into_iter()
            .flatten()
            .map(|(goal, priority, controls)| GoalSpec {
                id: goal.id(),
                kind: GoalKind::Normal,
                priority,
                controls,
            }),
    );
}

/// Whether `mob` leads: what `minecraft:is_illager_captain` shows.
fn leads(world: &World, mob: Entity) -> bool {
    world.get::<Dead>(mob).is_none()
        && world
            .get::<ActorFlags>(mob)
            .is_some_and(|flags| flags.get(actor_flags::IS_ILLAGER_CAPTAIN).unwrap_or(false))
}

impl GoalContext<'_> {
    fn has_target(&self) -> bool {
        self.config::<AttackTarget>().is_some()
    }

    // ----- behavior.follow_target_captain -----

    /// Where the captain it follows stands, if that still leads within reach.
    fn captain_feet(&self, goal: &FollowCaptainGoal) -> Option<DVec3> {
        let captain = self.states.patrol.captain?;
        let feet = self.world.get::<Position>(captain)?.0;
        let near = feet.distance(self.body.feet) <= goal.within_radius;
        (near && leads(self.world, captain)).then_some(feet)
    }

    pub(super) fn captain_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FollowCaptainGoal>() else {
            return false;
        };
        if self.has_target() || self.tick < self.states.patrol.next {
            return false;
        }
        self.states.patrol.next = self.tick + LOOK_TICKS;
        if self.captain_feet(goal).is_none() {
            let (world, feet) = (self.world, self.body.feet);
            let reach = self.aabb().inflate(DVec3::splat(goal.within_radius));
            let captain = self
                .nearby
                .mobs_in(reach)
                .filter(|mob| mob.entity != self.entity && leads(world, mob.entity))
                .min_by(|a, b| {
                    let distance = |mob: DVec3| mob.distance_squared(feet);
                    distance(a.feet).total_cmp(&distance(b.feet))
                })
                .map(|mob| mob.entity);
            self.states.patrol.captain = captain;
        }
        self.captain_feet(goal).is_some()
    }

    pub(super) fn captain_can_continue(&self) -> bool {
        !self.has_target()
            && self
                .config::<FollowCaptainGoal>()
                .is_some_and(|goal| self.captain_feet(goal).is_some())
    }

    pub(super) fn captain_start(&mut self) {
        self.states.patrol.next = self.tick;
    }

    pub(super) fn captain_tick(&mut self) {
        let Some(goal) = self.config::<FollowCaptainGoal>() else {
            return;
        };
        let Some(captain) = self.captain_feet(goal) else {
            return;
        };
        let way = captain - self.body.feet;
        if way.length() <= goal.follow_distance {
            self.nav.stop(self.movement);
        } else if self.tick >= self.states.patrol.next {
            self.states.patrol.next = self.tick + REPATH_TICKS;
            let leg = self.body.feet + way.clamp_length_max(GO_HOME_LEG);
            self.repath_toward(leg, goal.speed_multiplier);
        }
    }

    // ----- behavior.hold_ground -----

    pub(super) fn hold_can_start(&mut self) -> bool {
        let target = self.config::<AttackTarget>().map(|target| target.0);
        if target.is_none() {
            self.states.patrol.met = None;
        }
        self.config::<HoldGroundGoal>().is_some()
            && target.is_some()
            && target != self.states.patrol.met
    }

    pub(super) fn hold_can_continue(&mut self) -> bool {
        self.hold_can_start()
    }

    pub(super) fn hold_tick(&mut self) {
        self.nav.stop(self.movement);
        let (Some(goal), Some(target)) = (
            self.config::<HoldGroundGoal>(),
            self.config::<AttackTarget>()
                .and_then(|target| Candidate::of(self.world, target.0)),
        ) else {
            return;
        };
        self.look.look_at(target.eye, RAID_HEAD_TURN);
        if target.feet().distance(self.body.feet) > goal.min_radius {
            return;
        }
        self.states.patrol.met = Some(target.entity);
        self.effects.events.extend(goal.event.clone());
        self.effects.alarm = goal.broadcast.map(|range| Alarm {
            target: target.entity,
            range,
            event: goal.event.clone(),
        });
    }

    // ----- behavior.move_to_random_block -----

    pub(super) fn random_block_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RandomBlockGoal>() else {
            return false;
        };
        if self.has_target() || self.tick < self.states.patrol.walk_at || !self.may_search() {
            return false;
        }
        let feet = self.body.feet;
        let there = |place: &DVec3| (*place - feet).with_y(0.0).length() <= goal.within_radius;
        if self.states.patrol.place.as_ref().is_none_or(there) {
            let reach = goal.block_distance;
            let away = DVec3::new(
                self.rng.gen_range(-reach..=reach),
                0.0,
                self.rng.gen_range(-reach..=reach),
            );
            self.states.patrol.place = Some(feet + away);
        }
        // The land may lie higher or lower there: each leg starts from here.
        let place = self.states.patrol.place;
        let found = place.is_some_and(|place| self.leg_toward(place.with_y(feet.y)));
        if !found {
            self.states.patrol.place = None;
            self.states.patrol.walk_at = self.tick + NO_WAY_TICKS;
        }
        found
    }

    pub(super) fn random_block_start(&mut self) {
        let speed = self
            .config::<RandomBlockGoal>()
            .map_or(1.0, |goal| goal.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn random_block_can_continue(&self) -> bool {
        self.config::<RandomBlockGoal>().is_some() && !self.has_target() && !self.nav.is_done()
    }
}

/// `mob`'s target came near: the others of its kind in `alarm`'s range that have
/// no target take it, and its event is fired on them.
pub(super) fn alert(world: &mut World, mob: Entity, alarm: &Alarm) {
    let (Some(kind), Some(feet)) = (
        world.get::<MobKind>(mob).map(|kind| Arc::clone(&kind.0)),
        world.get::<Position>(mob).map(|position| position.0),
    ) else {
        return;
    };
    let mut mobs = world
        .query_filtered::<(Entity, &MobKind, &Position), (Without<Dead>, Without<AttackTarget>)>();
    let others: Vec<Entity> = mobs
        .iter(world)
        .filter(|(other, other_kind, position)| {
            *other != mob
                && *other != alarm.target
                && other_kind.0.is_same_kind(&kind)
                && position.0.distance(feet) <= alarm.range
        })
        .map(|(other, ..)| other)
        .take(MOST_ALERTED)
        .collect();
    for other in others {
        if !provoke(world, other, alarm.target) {
            continue;
        }
        if let Some(event) = &alarm.event {
            fire_named(world, other, event, Some(alarm.target), "hold_ground");
        }
    }
}
