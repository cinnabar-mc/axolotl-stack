//! A poppy from an iron golem: `minecraft:behavior.offer_flower` and
//! `minecraft:behavior.take_flower`.
//!
//! With its chance a tick an iron golem stops to hold a poppy out for
//! `max_offer_flower_duration`, whoever is near. A mob that would take one looks
//! on for its `min_wait_time` to `max_wait_time`, walks up and has it: its
//! `on_take_flower` fires. The golem stands there until its time is over.
//!
//! Clients show the golem's arm and the flower from the actor event
//! `StartOfferFlower` to `StopOfferFlower` (the `offer_flower_tick` of its animations):
//! that comes when the flower is taken, and again when the golem's time is over.
//!
//! Measured on BDS 1.26.71 (`testdata/bds-1.26.71-golems.json`): golems alone, beside
//! children, grown villagers and copper golems all offer them. Its 29 offers in
//! 368,000 golem ticks are fewer than the authored one in 8,000 gives (46): what keeps
//! a golem from it is not known.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;

use unastar_rules::filter::Filter;

use super::goals::GoalContext;
use super::turns::next_turn;
use crate::entity::components::Position;
use crate::entity::mob::combat::send_actor_event;
use crate::entity::mob::components::copper_golem::{OfferFlowerGoal, TakeFlowerGoal};
use crate::entity::mob::constants::PICKUP_HEAD_TURN;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::state::Dead;
use crate::registry::collision::Aabb;

/// A mob looks for somebody who holds a flower out once in this many ticks: a
/// bound on the work.
const LOOK_TICKS: u64 = 10;

/// Runtime state of both goals.
#[derive(Debug, Default)]
pub struct FlowerState {
    /// Whom the mob offers to, or takes from.
    other: Option<Entity>,
    /// The offer ends, or the wait is over.
    until: u64,
}

/// The mob holds a flower out, and nobody has taken it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Offers;

/// What the flower goals ask of the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowerWork {
    HoldOut,
    PutAway,
    /// The mob has the flower of this one.
    TakeFrom(Entity),
}

/// Do what a flower goal of `mob` asked for.
pub(super) fn finish(world: &mut World, mob: Entity, work: FlowerWork) {
    let giver = match work {
        FlowerWork::HoldOut | FlowerWork::PutAway => mob,
        FlowerWork::TakeFrom(giver) => giver,
    };
    let holds = work == FlowerWork::HoldOut;
    show(world, giver, holds);
    if let Ok(mut giver) = world.get_entity_mut(giver) {
        if holds {
            giver.insert(Offers);
        } else {
            giver.remove::<Offers>();
        }
    }
}

/// Tells the viewers of `mob` that it starts or ends to hold a flower out: BDS 1.26.51
/// sends the start with the ticks of the goal, 400 for an iron golem.
pub(crate) fn show(world: &World, mob: Entity, offers: bool) {
    if offers {
        let ticks = world
            .get::<OfferFlowerGoal>(mob)
            .map_or(0, |goal| goal.ticks);
        let ticks = i32::try_from(ticks).unwrap_or(i32::MAX);
        send_actor_event(world, mob, EnumsActorEvent::StartOfferFlower, ticks);
    } else {
        send_actor_event(world, mob, EnumsActorEvent::StopOfferFlower, 0);
    }
}

fn passes(world: &World, mob: Entity, filter: Option<&Filter>) -> bool {
    filter.is_none_or(|filter| {
        filter.evaluate(&MobFacts {
            world,
            entity: mob,
            other: None,
        })
    })
}

impl GoalContext<'_> {
    pub(super) fn offer_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<OfferFlowerGoal>() else {
            return false;
        };
        if self.rng.r#gen::<f32>() >= goal.chance
            || !passes(self.world, self.entity, goal.filter.as_ref())
        {
            return false;
        }
        // Whom it looks at.
        let feet = self.body.feet;
        self.states.flower.other = self
            .nearby
            .mobs_in(Aabb::new(feet - goal.search, feet + goal.search))
            .filter(|mob| mob.entity != self.entity && !mob.dead)
            .filter(|mob| {
                self.world
                    .get::<TakeFlowerGoal>(mob.entity)
                    .is_some_and(|take| passes(self.world, mob.entity, take.filter.as_ref()))
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|mob| mob.entity);
        true
    }

    pub(super) fn offer_start(&mut self) {
        let ticks = self
            .config::<OfferFlowerGoal>()
            .map_or(0, |goal| goal.ticks);
        self.nav.stop(self.movement);
        self.states.flower.until = self.tick + ticks;
        self.effects.offers = Some(FlowerWork::HoldOut);
    }

    pub(super) fn offer_can_continue(&self) -> bool {
        self.tick < self.states.flower.until
    }

    pub(super) fn offer_stop(&mut self) {
        self.states.flower = FlowerState::default();
        self.effects.offers = Some(FlowerWork::PutAway);
    }

    /// Look at the other mob of the flower; how far it is.
    fn look_at_flower(&mut self) -> Option<f64> {
        let other = self.world.get::<Position>(self.states.flower.other?)?.0;
        self.look
            .look_at(other + glam::DVec3::Y * self.body.height, PICKUP_HEAD_TURN);
        Some(other.distance(self.body.feet) - self.body.width / 2.0)
    }

    pub(super) fn offer_tick(&mut self) {
        self.look_at_flower();
    }

    /// Whether `giver` still holds a flower out.
    fn offered_by(&self, giver: Entity) -> bool {
        self.world.get::<Offers>(giver).is_some() && self.world.get::<Dead>(giver).is_none()
    }

    pub(super) fn take_flower_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<TakeFlowerGoal>() else {
            return false;
        };
        if next_turn(self.world, self.entity, self.tick, LOOK_TICKS) != self.tick {
            return false;
        }
        let feet = self.body.feet;
        let giver = self
            .nearby
            .mobs_in(Aabb::new(feet - goal.search, feet + goal.search))
            .map(|mob| mob.entity)
            .find(|mob| self.offered_by(*mob));
        if giver.is_none() || !passes(self.world, self.entity, goal.filter.as_ref()) {
            return false;
        }
        self.states.flower.other = giver;
        true
    }

    pub(super) fn take_flower_start(&mut self) {
        let Some(goal) = self.config::<TakeFlowerGoal>() else {
            return;
        };
        let (least, most) = goal.wait;
        self.nav.stop(self.movement);
        self.states.flower.until = self.tick + self.rng.gen_range(least..=most.max(least));
    }

    pub(super) fn take_flower_can_continue(&self) -> bool {
        self.states
            .flower
            .other
            .is_some_and(|giver| self.offered_by(giver))
    }

    pub(super) fn take_flower_tick(&mut self) {
        let (Some(goal), Some(away)) = (self.config::<TakeFlowerGoal>(), self.look_at_flower())
        else {
            return;
        };
        if self.tick < self.states.flower.until {
            return;
        }
        if away <= goal.touch {
            self.effects.events.extend(goal.on_take.clone());
            self.effects.offers = self.states.flower.other.take().map(FlowerWork::TakeFrom);
        } else if self.nav.is_done() {
            let giver = self.states.flower.other;
            if let Some(place) = giver.and_then(|giver| self.world.get::<Position>(giver)) {
                let place = place.0;
                // No way: it waits for the next offer.
                if self.path_toward(place) {
                    self.follow_staged(goal.speed);
                } else {
                    self.states.flower.other = None;
                }
            }
        }
    }

    pub(super) fn take_flower_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.flower = FlowerState::default();
    }
}
