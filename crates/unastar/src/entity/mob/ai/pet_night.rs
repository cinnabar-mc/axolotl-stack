//! A cat and its owner's night: `minecraft:behavior.pet_sleep_with_owner`,
//! `minecraft:on_wake_with_owner` and `minecraft:behavior.drop_item_for`.
//!
//! A tamed cat that was not told to sit walks to the bed its owner sleeps in
//! and lies down (the `RESTING` flag) on its foot, until the owner gets up.
//! Then `on_wake_with_owner` fires on it, which gives it the goal of the
//! morning gift. In the hours that goal names it teleports to the nearest
//! player, drops one roll of its table the next tick with the goal's chance, and
//! fires `on_drop_attempt`, which takes the goal away: one gift for a night.
//!
//! Of 30 cats on BDS 1.26.71 every one lay down on the foot of its owner's bed,
//! was told the tick its owner woke, teleported the tick after and dropped the
//! gift the one after that, 25 of them something
//! (`docs/research/animals-bds-1.26.71.md`). All landed on the same place, 2 and
//! 4 blocks from the owner's cell on x and z; how it is chosen, and what a cat
//! does that finds none, is not known: here it is one of those a pet's teleport
//! takes, and without one the cat walks.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::{Goal, GoalContext};
use super::nearby::PlayerView;
use super::turns::next_turn;
use crate::entity::EntityRandom;
use crate::entity::components::{Player, Position};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::pet_night::{
    DropItemForGoal, SleepWithOwnerGoal, WakesWithOwner,
};
use crate::entity::mob::constants::LOOK_AT_PLAYER_HEAD_TURN;
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::mob::life::pets;
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::sleep::{Sleeping, bed_foot};
use crate::world::rules::WorldTime;

/// Ticks between two looks for the owner's bed or for somebody to give to.
const LOOK_TICKS: u64 = 20;
/// Ticks a walk to either may take.
const WALK_TICKS: u64 = 400;
/// How far from the bed the pet may be: what one path reaches.
const REACH: f64 = 16.0;
/// How far from the player a cat with a gift lands.
const GIFT_LANDS: i32 = 4;
/// The part of a day the clock's zero lies after noon.
const SUNRISE: f64 = 0.75;

/// Runtime state of both goals.
#[derive(Debug, Default)]
pub struct PetNight {
    bed: Option<DVec3>,
    lies: bool,
    until: u64,
    /// Whom the present is for.
    to: Option<Entity>,
    /// Ticks it stood before them.
    stood: u64,
    given: bool,
    gift_ready: u64,
}

/// The pet lies by its sleeping owner.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LiesByOwner(pub Entity);

/// The goals of this module that `entity` has.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<SleepWithOwnerGoal>()
            .map(|g| (Goal::SleepWithOwner, g.base.priority, g.controls)),
        entity
            .get::<DropItemForGoal>()
            .map(|g| (Goal::DropItemFor, g.base.priority, g.controls)),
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

/// The part of the day it is, from noon on.
fn hour(world: &World) -> f32 {
    let day = world.get_resource::<WorldTime>().map_or(0.0, |time| {
        time.ticks.rem_euclid(WorldTime::DAY_TICKS) as f64 / WorldTime::DAY_TICKS as f64
    });
    ((day + SUNRISE) % 1.0) as f32
}

impl GoalContext<'_> {
    // ----- behavior.pet_sleep_with_owner -----

    /// The owner, if it sleeps, and the foot of its bed.
    fn owners_bed(&self) -> Option<(Entity, DVec3)> {
        if self.held_back() {
            return None;
        }
        let owner = pets::present_owner(self.world, self.entity)?;
        let sleeping = self.world.get::<Sleeping>(owner)?;
        let foot = bed_foot(self.world, sleeping.head)?;
        Some((owner, foot.as_dvec3() + DVec3::new(0.5, 0.5625, 0.5)))
    }

    pub(super) fn bed_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SleepWithOwnerGoal>() else {
            return false;
        };
        if next_turn(self.world, self.entity, self.tick, LOOK_TICKS) != self.tick {
            return false;
        }
        let Some((_, bed)) = self.owners_bed() else {
            return false;
        };
        let way = bed - self.body.feet;
        if way.y.abs() > goal.height || way.length() > REACH {
            return false;
        }
        self.states.staging.clear();
        if way.length() > goal.radius && !self.path_toward(bed) {
            return false;
        }
        self.states.pet_night.bed = Some(bed);
        true
    }

    pub(super) fn bed_start(&mut self) {
        let speed = self
            .config::<SleepWithOwnerGoal>()
            .map_or(1.0, |goal| goal.base.speed_multiplier);
        self.follow_staged(speed);
        self.states.pet_night.lies = false;
        self.states.pet_night.until = self.tick + WALK_TICKS;
    }

    pub(super) fn bed_can_continue(&self) -> bool {
        let state = &self.states.pet_night;
        (state.lies || self.tick < state.until)
            && self
                .owners_bed()
                .is_some_and(|(_, bed)| state.bed == Some(bed))
    }

    pub(super) fn bed_tick(&mut self) {
        let (Some(goal), Some((owner, bed))) =
            (self.config::<SleepWithOwnerGoal>(), self.owners_bed())
        else {
            return;
        };
        if self.states.pet_night.lies {
            return;
        }
        if self.body.feet.distance(bed) <= goal.radius && self.body.on_ground {
            self.nav.stop(self.movement);
            self.states.pet_night.lies = true;
            self.effects.flags.push((actor_flags::RESTING, true));
            self.effects.lies_by = Some(Some(owner));
        } else if self.nav.is_done() {
            self.repath_toward(bed, goal.base.speed_multiplier);
        }
    }

    pub(super) fn bed_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.pet_night.bed = None;
        if std::mem::take(&mut self.states.pet_night.lies) {
            self.effects.flags.push((actor_flags::RESTING, false));
            self.effects.lies_by = Some(None);
        }
    }

    // ----- behavior.drop_item_for -----

    pub(super) fn gift_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<DropItemForGoal>() else {
            return false;
        };
        if self.tick < self.states.pet_night.gift_ready
            || !(goal.hours.0..=goal.hours.1).contains(&hour(self.world))
            || self.held_back()
        {
            return false;
        }
        let feet = self.body.feet;
        let to = self
            .nearby
            .players_within(feet, goal.area.length())
            .filter(|player| {
                let way = (player.feet - feet).abs();
                way.cmple(goal.area).all()
            })
            .filter(|player| {
                let facts = MobFacts {
                    world: self.world,
                    entity: self.entity,
                    other: Some(player.entity),
                };
                goal.entries
                    .iter()
                    .any(|entry| entry.filter.evaluate(&facts))
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|player| player.entity);
        if to.is_none() {
            self.states.pet_night.gift_ready = self.tick + goal.cooldown_ticks;
            return false;
        }
        self.states.pet_night.to = to;
        true
    }

    pub(super) fn gift_start(&mut self) {
        let to = self.states.pet_night.to;
        if let Some(player) = to.and_then(|to| PlayerView::of(self.world, to)) {
            self.teleport_beside(player.feet, GIFT_LANDS);
        }
        let state = &mut self.states.pet_night;
        state.until = self.tick + WALK_TICKS;
        state.stood = 0;
        state.given = false;
    }

    pub(super) fn gift_can_continue(&self) -> bool {
        let state = &self.states.pet_night;
        self.config::<DropItemForGoal>().is_some() && !state.given && self.tick < state.until
    }

    pub(super) fn gift_tick(&mut self) {
        let Some(goal) = self.config::<DropItemForGoal>() else {
            return;
        };
        let to = self.states.pet_night.to;
        let Some(player) = to.and_then(|to| PlayerView::of(self.world, to)) else {
            self.states.pet_night.until = 0;
            return;
        };
        self.look.look_at(player.eye, LOOK_AT_PLAYER_HEAD_TURN);
        if player.feet.distance(self.body.feet) > goal.offers_at {
            if self.nav.is_done() {
                self.repath_toward(player.feet, goal.base.speed_multiplier);
            }
            return;
        }
        self.nav.stop(self.movement);
        if self.states.pet_night.stood >= goal.wait_ticks {
            self.states.pet_night.given = true;
            self.effects.gift = to;
        }
        self.states.pet_night.stood += 1;
    }

    pub(super) fn gift_stop(&mut self) {
        self.nav.stop(self.movement);
        let rest = self
            .config::<DropItemForGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        self.states.pet_night.to = None;
        self.states.pet_night.gift_ready = self.tick + rest;
    }
}

/// `mob` drops its present for `to`, with the goal's chance, and is done with it.
pub(crate) fn give(world: &mut World, mob: Entity, to: Entity) {
    let Some(goal) = world.get::<DropItemForGoal>(mob).cloned() else {
        return;
    };
    if world.get::<Dead>(mob).is_some() {
        return;
    }
    let toward = world
        .get::<Position>(to)
        .filter(|_| world.get::<Player>(to).is_some())
        .map(|position| position.0);
    let drops = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<f32>()
        < goal.chance;
    if drops && toward.is_some() {
        let stacks = super::barter::roll(world, &goal.loot);
        super::barter::throw(world, mob, toward, stacks);
    }
    if let Some(event) = &goal.on_drop {
        fire_named(world, mob, event, Some(to), "behavior.drop_item_for");
    }
    // Saved with what it dropped, or a crash could have it drop another.
    mark_exchanged(world, mob);
}

/// `player` wakes: the pets that lay by it are told.
pub(crate) fn owner_woke(world: &mut World, player: Entity) {
    let mut pets = world.query::<(Entity, &LiesByOwner, &WakesWithOwner)>();
    let woken: Vec<_> = pets
        .iter(world)
        .filter(|(_, by, _)| by.0 == player)
        .map(|(pet, _, wakes)| (pet, wakes.0.clone()))
        .collect();
    for (pet, event) in woken {
        world.entity_mut(pet).remove::<LiesByOwner>();
        if world.get::<Dead>(pet).is_none() {
            fire_named(world, pet, &event, Some(player), "on_wake_with_owner");
        }
    }
}
