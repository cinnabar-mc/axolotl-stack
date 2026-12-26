//! What a pillager patrol does until it fights (`entity::spawning::delayed`
//! sends them; the goals are compiled in `mob::components::patrol`).
//!
//! - The captain walks to a random place far away, diagonally as long as it lies
//!   off on both axes, and then to the next (`behavior.move_to_random_block`). A
//!   place it finds no way to is given up.
//! - Its followers keep about the nearest captain within `within_radius`
//!   (`behavior.follow_target_captain`): one farther than `follow_distance` walks
//!   [`FOLLOW_WALK`] blocks toward where the captain stands, past it, and turns to it
//!   again as it leaves that distance or at the end of its walk.
//! - A member with a target stands and faces it (`behavior.hold_ground`) until
//!   it is within `min_radius`; then the member and those of its kind around it
//!   turn on it (`within_radius_event`). A member that can shoot already does so:
//!   that goal comes first.
//!
//! The walks are those of BDS 1.26.71 (`docs/research/illagers-bds-1.26.71.md`).
//! Provisional: how the captain's place is drawn, and that it goes diagonally as long
//! as it can. Nine of ten captains of BDS set out so, but some took to an axis sooner.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::{Goal, GoalContext};
use super::provoke;
use super::targeting::Candidate;
use crate::entity::components::{PhysicsBody, Position};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::SelfEvent;
use crate::entity::mob::components::patrol::{FollowCaptainGoal, HoldGroundGoal, RandomBlockGoal};
use crate::entity::mob::components::raider::{CelebrateGoal, MoveToVillageGoal};
use crate::entity::mob::components::ravager::KnockbackRoarGoal;
use crate::entity::mob::constants::RAID_HEAD_TURN;
use crate::entity::mob::events::fire_named;
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::registry::collision::Aabb;

/// Ticks between two looks for a captain, and until a member without a way tries
/// again.
const LOOK_TICKS: u64 = 20;
const NO_WAY_TICKS: u64 = 20;
/// How far a follower walks at a time: the five whole walks recorded are 45 to 47
/// blocks long.
const FOLLOW_WALK: f64 = 47.0;
/// A walk is over this near its end.
const ARRIVED: f64 = 1.0;
/// The most of its kind a member that holds its ground alerts.
const MOST_ALERTED: usize = 32;

/// Runtime state of the patrol goals.
#[derive(Debug, Default)]
pub struct PatrolState {
    captain: Option<Entity>,
    /// The next tick it looks for a captain or for a way.
    next: u64,
    /// Where its walk toward the captain ends, and whether it came near the
    /// captain on it.
    walk: Option<DVec3>,
    near: bool,
    /// The target came near: the goal is over.
    met: bool,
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
        if self.has_target() {
            return false;
        }
        if self.captain_feet(goal).is_none() {
            if self.tick < self.states.patrol.next {
                return false;
            }
            self.states.patrol.next = self.tick + LOOK_TICKS;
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
        self.captain_feet(goal)
            .is_some_and(|captain| captain.distance(self.body.feet) > goal.follow_distance)
    }

    pub(super) fn captain_can_continue(&self) -> bool {
        !self.has_target()
            && self.states.patrol.walk.is_some()
            && self
                .config::<FollowCaptainGoal>()
                .is_some_and(|goal| self.captain_feet(goal).is_some())
    }

    pub(super) fn captain_start(&mut self) {
        self.states.patrol.next = self.tick;
        self.turn_to_captain();
    }

    /// The next walk goes toward where the captain stands now, however near it is.
    fn turn_to_captain(&mut self) {
        let captain = self
            .config::<FollowCaptainGoal>()
            .and_then(|goal| self.captain_feet(goal));
        let feet = self.body.feet;
        self.states.patrol.near = false;
        self.states.patrol.walk = captain
            .and_then(|captain| (captain - feet).with_y(0.0).try_normalize())
            .map(|way| feet + way * FOLLOW_WALK);
        self.nav.stop(self.movement);
    }

    /// It walks on past the captain, and turns when it leaves it again or is at the
    /// end of its walk.
    pub(super) fn captain_tick(&mut self) {
        let Some(goal) = self.config::<FollowCaptainGoal>() else {
            return;
        };
        let Some(captain) = self.captain_feet(goal) else {
            return;
        };
        let feet = self.body.feet;
        let away = captain.distance(feet) > goal.follow_distance;
        let ended = self
            .states
            .patrol
            .walk
            .is_none_or(|end| (end - feet).with_y(0.0).length() <= ARRIVED);
        if away && (self.states.patrol.near || ended) {
            self.turn_to_captain();
        } else if ended {
            self.states.patrol.walk = None;
            return;
        }
        self.states.patrol.near |= !away;
        if self.nav.is_done() && self.tick >= self.states.patrol.next && self.may_search() {
            let way = self.states.patrol.walk.map(|end| end.with_y(feet.y));
            if way.is_some_and(|end| self.leg_toward(end)) {
                self.follow_staged(goal.speed_multiplier);
            } else {
                self.states.patrol.next = self.tick + NO_WAY_TICKS;
            }
        }
    }

    // ----- behavior.hold_ground -----

    /// Its target, and whether that is farther than `min_radius`.
    fn held_off(&self, goal: &HoldGroundGoal) -> Option<(Candidate, bool)> {
        let target = self.config::<AttackTarget>()?;
        let target = Candidate::of(self.world, target.0)?;
        let far = target.feet().distance(self.body.feet) > goal.min_radius;
        Some((target, far))
    }

    /// A target that is near from the start is none to hold the ground against.
    pub(super) fn hold_can_start(&mut self) -> bool {
        self.config::<HoldGroundGoal>()
            .and_then(|goal| self.held_off(goal))
            .is_some_and(|(_, far)| far)
    }

    pub(super) fn hold_can_continue(&mut self) -> bool {
        self.config::<HoldGroundGoal>()
            .is_some_and(|goal| self.held_off(goal).is_some())
            && !std::mem::take(&mut self.states.patrol.met)
    }

    pub(super) fn hold_tick(&mut self) {
        self.nav.stop(self.movement);
        let Some(goal) = self.config::<HoldGroundGoal>() else {
            return;
        };
        let Some((target, far)) = self.held_off(goal) else {
            return;
        };
        self.look.look_at(target.eye, RAID_HEAD_TURN);
        if far {
            return;
        }
        self.states.patrol.met = true;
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
        // It walks as far as the place lies on both axes, then along the longer one.
        let place = self.states.patrol.place.map(|place| {
            let way = place - feet;
            let both = way.x.abs().min(way.z.abs());
            if both < 1.0 {
                return place.with_y(feet.y);
            }
            feet + DVec3::new(way.x.signum(), 0.0, way.z.signum()) * both
        });
        let found = place.is_some_and(|place| self.leg_toward(place));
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

/// `mob`'s target came near: its event is fired on the others of its kind within
/// `alarm`'s range of its box, and those without a target take it.
pub(super) fn alert(world: &mut World, mob: Entity, alarm: &Alarm) {
    let (Some(kind), Some(feet)) = (
        world.get::<MobKind>(mob).map(|kind| Arc::clone(&kind.0)),
        world.get::<Position>(mob).map(|position| position.0),
    ) else {
        return;
    };
    // BDS 1.26.71: one 8.1 blocks off heard, one 9 off did not.
    let Some(own) = world.get::<PhysicsBody>(mob) else {
        return;
    };
    let reach = Aabb::from_feet(feet, own.width, own.height).inflate(DVec3::splat(alarm.range));
    let mut mobs =
        world.query_filtered::<(Entity, &MobKind, &Position, &PhysicsBody), Without<Dead>>();
    let others: Vec<Entity> = mobs
        .iter(world)
        .filter(|(other, other_kind, position, body)| {
            *other != mob
                && *other != alarm.target
                && other_kind.0.is_same_kind(&kind)
                && reach.intersects(&Aabb::from_feet(position.0, body.width, body.height))
        })
        .map(|(other, ..)| other)
        .take(MOST_ALERTED)
        .collect();
    for other in others {
        // Those that have a target keep it.
        if world.get::<AttackTarget>(other).is_none() && !provoke(world, other, alarm.target) {
            continue;
        }
        if let Some(event) = &alarm.event {
            fire_named(world, other, event, Some(alarm.target), "hold_ground");
        }
    }
}
