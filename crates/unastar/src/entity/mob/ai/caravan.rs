//! `minecraft:behavior.follow_caravan`: llamas walk in a row behind a leashed
//! one.
//!
//! A mob without a lead joins the nearest matching mob that nobody follows
//! yet and that is leashed itself or walks behind one that is, while the
//! caravan has room. It follows until the row in front of it loses its lead,
//! its head or itself. The `in_caravan` filter is true in between: a llama in a
//! row is not angered by a hit, and is again once it left. The events
//! `minecraft:join_caravan` and `minecraft:leave_caravan` the packs define are
//! fired by nothing, as on BDS (docs/quirks/bds.md).
//!
//! A follower that fell far behind hurries, a fifth faster three times over,
//! until it is back in the row.
//!
//! A row is a chain of [`CaravanHead`]s that ends at a leashed mob, and only a
//! mob without a lead and without a head joins one, so no row is a ring. A
//! walk along it is as long as the caravan may be at most.
//!
//! What BDS 1.26.71 showed is in docs/research/mounts-bds-1.26.71.md.
//! Provisional: how long one that cannot catch up tries.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::EnumsActorEvent;

use super::goals::{Goal, GoalContext};
use super::targeting::Candidate;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::combat::send_actor_event;
use crate::entity::mob::components::FollowCaravanGoal;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::state::Dead;

/// Ticks between two looks for a caravan, and between two paths along one.
const SEARCH_TICKS: u64 = 10;
/// Blocks a follower stays behind the one before it.
const GAP: f64 = 2.0;
/// Blocks behind from which it hurries: 25 are walked at the goal's own speed.
const FAR: f64 = 26.0;
/// It gets this much faster a tick, this often.
const HURRY: f32 = 1.2;
const HURRIES: i32 = 3;
/// Ticks one that is far behind goes on for before it has lost the caravan.
const LOST_TICKS: u64 = 40;
/// Blocks it looks for a way in one go: a path search covers no more.
const LEG: f64 = 15.0;
/// Blocks behind from which it no longer comes, the llamas' `follow_range`: on
/// BDS 1.26.71 one came from 34, none from 45.
const REACH: f64 = 40.0;
/// The most of a row that is counted: a bound on the walk along it.
const LONGEST: usize = 64;

/// The mob this one walks behind.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
#[relationship(relationship_target = CaravanTail)]
pub struct CaravanHead(pub Entity);

/// The mob that walks behind this one.
#[derive(Component, Debug)]
#[component(storage = "SparseSet")]
#[relationship_target(relationship = CaravanHead)]
pub struct CaravanTail(Entity);

/// The mob joined a caravan and has not left it (the `in_caravan` filter). It
/// outlives a head that vanished until the goal ends.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct InCaravan;

/// What the goal asks for, done after every mob has thought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaravanWork {
    Join(Entity),
    Leave,
}

/// Runtime state of the caravan goal.
#[derive(Debug, Default)]
pub struct CaravanState {
    head: Option<Entity>,
    /// No look and no path before this tick.
    next: u64,
    /// How often it got faster, and when it gives up unless it came near.
    hurries: i32,
    gives_up: u64,
}

/// How many mobs walk in the row that ends with `last`, its leashed head
/// included; `None` when nobody leads it or it is longer than `most`.
fn row(world: &World, last: Entity, most: usize) -> Option<usize> {
    let mut at = last;
    for length in 1..=most {
        if world.get::<Leashed>(at).is_some() {
            return Some(length);
        }
        at = world.get::<CaravanHead>(at)?.0;
    }
    None
}

/// The goal of this module, if `entity` has it.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    out.extend(entity.get::<FollowCaravanGoal>().map(|goal| GoalSpec {
        id: Goal::FollowCaravan.id(),
        kind: GoalKind::Normal,
        priority: goal.base.priority,
        controls: goal.controls,
    }));
}

/// Whether any mob of the world is on a lead; without one no row can form.
/// Leads are stored apart from the mobs, so this counts nothing.
fn any_led(world: &World) -> bool {
    world
        .component_id::<Leashed>()
        .and_then(|id| world.storages().sparse_sets.get(id))
        .is_some_and(|leads| !leads.is_empty())
}

impl GoalContext<'_> {
    /// The nearest end of a row with room for one more.
    fn nearest_row(&self, goal: &FollowCaravanGoal) -> Option<Entity> {
        let reach = goal
            .entries
            .iter()
            .map(|entry| f64::from(entry.max_dist))
            .fold(0.0, f64::max);
        let feet = self.body.feet;
        self.nearby
            .mobs_in(self.aabb().inflate(DVec3::splat(reach)))
            .filter(|mob| {
                let distance = mob.feet.distance(feet);
                mob.entity != self.entity
                    && !mob.dead
                    && self.world.get::<CaravanTail>(mob.entity).is_none()
                    && row(self.world, mob.entity, goal.most.saturating_sub(1)).is_some()
                    && goal.entries.iter().any(|entry| {
                        distance <= f64::from(entry.max_dist)
                            && entry.filter.evaluate(&MobFacts {
                                world: self.world,
                                entity: self.entity,
                                other: Some(mob.entity),
                            })
                    })
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|mob| mob.entity)
    }

    pub(super) fn caravan_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<FollowCaravanGoal>() else {
            return false;
        };
        if self.tick < self.states.caravan.next
            || self.config::<Leashed>().is_some()
            || self.config::<CaravanHead>().is_some()
            || !any_led(self.world)
        {
            return false;
        }
        self.states.caravan.next = self.tick + SEARCH_TICKS;
        self.states.caravan.head = self.nearest_row(goal);
        self.states.caravan.head.is_some()
    }

    pub(super) fn caravan_start(&mut self) {
        self.states.caravan.next = self.tick;
        self.states.caravan.hurries = 0;
        self.states.caravan.gives_up = u64::MAX;
        self.effects.caravan = self.states.caravan.head.map(CaravanWork::Join);
    }

    pub(super) fn caravan_can_continue(&self) -> bool {
        let (Some(goal), Some(head)) =
            (self.config::<FollowCaravanGoal>(), self.states.caravan.head)
        else {
            return false;
        };
        // Another mob may have taken the place in the tick it was found.
        self.config::<CaravanHead>() == Some(&CaravanHead(head))
            && row(self.world, head, goal.most).is_some()
            && Candidate::of(self.world, head).is_some()
            && self.tick < self.states.caravan.gives_up
    }

    pub(super) fn caravan_tick(&mut self) {
        let Some(goal) = self.config::<FollowCaravanGoal>() else {
            return;
        };
        let Some(head) = self
            .states
            .caravan
            .head
            .and_then(|head| Candidate::of(self.world, head))
            .map(|head| head.feet())
        else {
            return;
        };
        let behind = head.distance(self.body.feet);
        let state = &mut self.states.caravan;
        if behind <= FAR {
            state.gives_up = u64::MAX;
        } else if state.hurries < HURRIES {
            state.hurries += 1;
            state.next = self.tick;
            state.gives_up = self.tick + LOST_TICKS;
        }
        let speed = goal.base.speed_multiplier * HURRY.powi(state.hurries);
        if behind <= GAP {
            self.nav.stop(self.movement);
        } else if behind <= REACH && (self.tick >= self.states.caravan.next || self.nav.is_done()) {
            self.states.caravan.next = self.tick + SEARCH_TICKS;
            let way = head - self.body.feet;
            let leg = self.body.feet + way * (LEG / behind).min(1.0);
            self.repath_toward(leg, speed);
        }
    }

    pub(super) fn caravan_stop(&mut self) {
        self.states.caravan.head = None;
        self.states.caravan.next = self.tick + SEARCH_TICKS;
        self.nav.stop(self.movement);
        self.effects.caravan = Some(CaravanWork::Leave);
    }
}

/// Tells whoever sees the first of the row `joined` belongs to how long it is now, as
/// BDS 1.26.51 does for each llama that joins (2 to 10).
fn grew(world: &World, joined: Entity) {
    let next = |mob| world.get::<CaravanHead>(mob).map(|head| head.0);
    let ahead: Vec<Entity> = std::iter::successors(Some(joined), |mob| next(*mob))
        .take(LONGEST)
        .collect();
    let first = ahead.last().copied().unwrap_or(joined);
    // Whoever is ahead, and the one that joined.
    let length = ahead.len() as i32 + 1;
    send_actor_event(world, first, EnumsActorEvent::CaravanUpdated, length);
}

/// `mob` joins or leaves a caravan.
pub(super) fn finish(world: &mut World, mob: Entity, work: CaravanWork) {
    match work {
        CaravanWork::Join(head) => {
            let free = world.get::<CaravanTail>(head).is_none()
                && world.get_entity(mob).is_ok()
                && world.get_entity(head).is_ok()
                && world.get::<Dead>(head).is_none();
            if !free {
                return;
            }
            world.entity_mut(mob).insert((CaravanHead(head), InCaravan));
            grew(world, head);
        }
        CaravanWork::Leave => {
            let Ok(mut left) = world.get_entity_mut(mob) else {
                return;
            };
            left.remove::<(CaravanHead, InCaravan)>();
        }
    }
}
