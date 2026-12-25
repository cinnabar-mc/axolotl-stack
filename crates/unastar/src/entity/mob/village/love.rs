//! Villagers having children (`behavior.make_love`, `behavior.receive_love`;
//! the goals are in `mob::ai::courtship`).
//!
//! Two grown villagers of a village with more beds than villagers have a child
//! when both are willing. A villager is willing after a trade, or once it has
//! eaten: 12 points of food, a loaf counting 4 and a carrot, potato or
//! beetroot 1. It eats when it finds a mate, never for nothing. After the
//! birth neither is willing, and both rest for five minutes.
//!
//! The beds are those of the last census with room above them
//! ([`super::census`]). The child counts from its birth on, so a village is
//! never fuller than its beds.
//!
//! BDS keeps `Willing` in a villager's record, and so does this server. The
//! food, the rest and that trades make villagers willing are the Minecraft
//! Wiki's; none of it is measured.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::EnumsActorEvent;
use tracing::warn;

use super::is_child;
use super::settlement::{Member, Role, Village, Villages, enrol};
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::components::OffspringConfig;
use crate::entity::mob::components::village_life::ReceiveLoveGoal;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::interaction::interact::broadcast_actor_event;
use crate::entity::mob::state::{BreedCooldown, Dead};
use crate::entity::mob::{Inherited, MobKind, spawn_offspring};

/// What each food is worth, best first.
const FOOD: [(&str, u32); 4] = [
    ("minecraft:bread", 4),
    ("minecraft:carrot", 1),
    ("minecraft:potato", 1),
    ("minecraft:beetroot", 1),
];
/// What makes a villager willing.
const MEAL: u32 = 12;
/// The rest after a birth.
const COOLDOWN_TICKS: u64 = 6000;
/// How long a courted villager waits for the other one.
pub const COURT_TICKS: u64 = 300;
/// How close the two must be for a child.
const TOUCH: f64 = 3.0;

/// The villager wants children: it ate for it, or traded.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Willing;

/// Another villager found this one: it waits for it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Courted {
    pub by: Entity,
    pub until: u64,
}

/// What the courting villager does about its mate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoveWork {
    /// It found its mate: both eat, the mate waits.
    Court(Entity),
    /// Both show hearts.
    Hearts(Entity),
    /// Their child is born.
    Birth(Entity),
    /// It gives up.
    Part(Entity),
}

/// The village of `mob` when one more villager has a bed there.
pub fn village_with_room(world: &World, mob: Entity) -> Option<&Village> {
    let member = world.get::<Member>(mob)?;
    let village = world.get_resource::<Villages>()?.get(member.village)?;
    let beds = village.census.beds?;
    (village.villagers().len() < beds).then_some(village)
}

/// Whether `mob` can have a child now, if it eats what it carries.
pub fn is_ready(world: &World, mob: Entity, now: u64) -> bool {
    let rested = world
        .get::<BreedCooldown>(mob)
        .is_none_or(|rest| rest.until_tick <= now);
    let courted = world
        .get::<Courted>(mob)
        .is_some_and(|courted| courted.until > now);
    rested
        && !courted
        && world.get::<ReceiveLoveGoal>(mob).is_some()
        && world.get::<Dead>(mob).is_none()
        && !is_child(world, mob)
        && (world.get::<Willing>(mob).is_some()
            || world.get::<MobInventory>(mob).is_some_and(has_meal))
}

fn has_meal(inventory: &MobInventory) -> bool {
    let points: u32 = FOOD
        .iter()
        .map(|(food, worth)| inventory.count(food) * worth)
        .sum();
    points >= MEAL
}

/// `mob` eats a meal unless it is willing already. Returns whether it is now.
fn eat(world: &mut World, mob: Entity) -> bool {
    if world.get::<Willing>(mob).is_some() {
        return true;
    }
    let Some(mut inventory) = world.get_mut::<MobInventory>(mob) else {
        return false;
    };
    if !has_meal(&inventory) {
        return false;
    }
    let mut hunger = MEAL;
    for (food, worth) in FOOD {
        let eaten = inventory.use_up(food, hunger.div_ceil(worth));
        hunger = hunger.saturating_sub(eaten * worth);
        if hunger == 0 {
            break;
        }
    }
    world.entity_mut(mob).insert(Willing);
    true
}

pub fn finish(world: &mut World, mob: Entity, work: LoveWork) {
    match work {
        LoveWork::Court(mate) => court(world, mob, mate),
        LoveWork::Hearts(mate) => {
            for lover in [mob, mate] {
                if world.get_entity(lover).is_ok() {
                    broadcast_actor_event(world, lover, EnumsActorEvent::LoveHearts, 0);
                }
            }
        }
        LoveWork::Birth(mate) => birth(world, mob, mate),
        LoveWork::Part(mate) => part(world, mob, mate),
    }
}

fn court(world: &mut World, mob: Entity, mate: Entity) {
    let now = world.resource::<TickCounter>().current;
    let same_village = world
        .get::<Member>(mob)
        .is_some_and(|member| world.get::<Member>(mate) == Some(member));
    if mob == mate || !same_village || !is_ready(world, mob, now) || !is_ready(world, mate, now) {
        return;
    }
    if eat(world, mob) && eat(world, mate) {
        world.entity_mut(mate).insert(Courted {
            by: mob,
            until: now + COURT_TICKS + COURT_TICKS / 2,
        });
    }
}

/// `mate` is `mob`'s no longer.
fn part(world: &mut World, mob: Entity, mate: Entity) {
    if let Ok(mut mate) = world.get_entity_mut(mate)
        && mate
            .get::<Courted>()
            .is_some_and(|courted| courted.by == mob)
    {
        mate.remove::<Courted>();
    }
}

/// `mob` and the `mate` that waited for it have a child, if there is still a
/// bed for it.
fn birth(world: &mut World, mob: Entity, mate: Entity) {
    let now = world.resource::<TickCounter>().current;
    let waited = world
        .get::<Courted>(mate)
        .is_some_and(|courted| courted.by == mob && courted.until > now);
    part(world, mob, mate);
    let feet = |lover| world.get::<Position>(lover).map(|position| position.0);
    let (Some(place), Some(other)) = (feet(mob), feet(mate)) else {
        return;
    };
    let willing = [mob, mate]
        .into_iter()
        .all(|lover| world.get::<Willing>(lover).is_some() && world.get::<Dead>(lover).is_none());
    if !waited
        || !willing
        || place.distance(other) > TOUCH
        || village_with_room(world, mob).is_none()
    {
        return;
    }
    let Some(child) = offspring(world, mob, mate) else {
        return;
    };
    let baby = match spawn_offspring(world, &child, place, Inherited::default()) {
        Ok(baby) => baby,
        Err(error) => {
            warn!(%child, %error, "a villager's child could not be born");
            return;
        }
    };
    let member = world.get::<Member>(mob).copied();
    enrol(
        world,
        baby,
        member.map(|member| Member {
            role: Role::Villager,
            ..member
        }),
    );
    for lover in [mob, mate] {
        world
            .entity_mut(lover)
            .remove::<Willing>()
            .insert(BreedCooldown {
                until_tick: now + COOLDOWN_TICKS,
            });
    }
}

/// `offspring_pairs`: the kind of child `mob` has with `mate`.
fn offspring(world: &World, mob: Entity, mate: Entity) -> Option<String> {
    let mate = &world.get::<MobKind>(mate)?.0.identifier;
    let pairs = &world.get::<OffspringConfig>(mob)?.pairs;
    let (_, child) = pairs.iter().find(|(with, _)| with == mate)?;
    Some(child.to_string())
}
