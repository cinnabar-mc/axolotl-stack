//! Players taming, feeding and commanding pets.
//!
//! - A `minecraft:tameable` or `minecraft:trusting` item is used up on every
//!   try and works with the authored probability. Viewers see `ActorEvent`
//!   TamingSucceeded (hearts) or TamingFailed (smoke); a tamed mob belongs to
//!   the player ([`pets::tame`]), a trusting one to nobody.
//! - A `minecraft:healable` item heals a hurt mob by its `heal_amount`.
//! - An interaction by the owner that did nothing else makes a
//!   `minecraft:sittable` pet sit down or stand up.
//!
//! All of them need the player's eyes within [`constants::MELEE_REACH`] of
//! the mob's box: the client names the mob, the server decides whether the
//! player can touch it.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;

use super::interact::{broadcast_actor_event, feed_event, use_held_item};
use crate::entity::EntityRandom;
use crate::entity::components::{Health, PhysicsBody, Position};
use crate::entity::mob::components::tame::Persuasion;
use crate::entity::mob::components::{
    HealableConfig, SittableConfig, TameableConfig, TrustingConfig,
};
use crate::entity::mob::constants;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::life::pets;
use crate::item::ItemStack;
use crate::registry::collision::Aabb;

/// Whether `player` is alive with its eyes within reach of `mob`'s box.
fn within_reach(world: &World, player: Entity, mob: Entity) -> bool {
    if world.get::<Health>(player).is_some_and(Health::is_dead) {
        return false;
    }
    let (Some(eye), Some(feet), Some(body)) = (
        world.get::<Position>(player).map(|p| p.0),
        world.get::<Position>(mob).map(|p| p.0),
        world.get::<PhysicsBody>(mob),
    ) else {
        return false;
    };
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    eye.distance(eye.clamp(aabb.min, aabb.max)) <= constants::MELEE_REACH
}

/// Use one `held` item on a mob that `persuasion` may win over: `None` when
/// the item is not one of its items, else whether it worked. Viewers see
/// which.
fn persuade(
    world: &mut World,
    player: Entity,
    mob: Entity,
    held: &ItemStack,
    persuasion: &Persuasion,
) -> Option<bool> {
    persuasion
        .items
        .iter()
        .any(|item| item.matches(held.item_id(), held.damage))
        .then_some(())?;
    use_held_item(world, player, None);
    let worked = world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < persuasion.probability;
    let event = if worked {
        EnumsActorEvent::TamingSucceeded
    } else {
        EnumsActorEvent::TamingFailed
    };
    broadcast_actor_event(world, mob, event, 0);
    Some(worked)
}

/// The held item used on a mob it may tame, make trusting, or heal. Whether
/// the item was used.
pub(super) fn use_pet_item(
    world: &mut World,
    player: Entity,
    mob: Entity,
    held: &ItemStack,
) -> bool {
    if !within_reach(world, player, mob) {
        return false;
    }
    if let Some(TameableConfig(taming)) = world.get::<TameableConfig>(mob).cloned()
        && !pets::is_tamed(world, mob)
        // A player without a UUID could never be found as the owner again.
        && world
            .get::<crate::entity::components::PlayerUuid>(player)
            .is_some()
        && let Some(worked) = persuade(world, player, mob, held, &taming)
    {
        if worked {
            pets::tame(world, mob, player, taming.event.as_ref());
        }
        return true;
    }
    if let Some(TrustingConfig(trust)) = world.get::<TrustingConfig>(mob).cloned()
        && let Some(worked) = persuade(world, player, mob, held, &trust)
    {
        if worked && let Some(event) = &trust.event {
            pets::fire_named(world, mob, event, Some(player));
        }
        return true;
    }
    heal(world, player, mob, held)
}

fn heal(world: &mut World, player: Entity, mob: Entity, held: &ItemStack) -> bool {
    let Some(config) = world.get::<HealableConfig>(mob) else {
        return false;
    };
    let Some(amount) = config
        .items
        .iter()
        .find(|entry| entry.item.matches(held.item_id(), held.damage))
        .map(|entry| entry.amount)
    else {
        return false;
    };
    let hurt = world
        .get::<Health>(mob)
        .is_some_and(|health| health.current < health.max);
    let allowed = config.filter.as_ref().is_none_or(|filter| {
        filter.evaluate(&MobFacts {
            world,
            entity: mob,
            other: Some(player),
        })
    });
    if !allowed || !(hurt || config.force_use) {
        return false;
    }
    if let Some(mut health) = world.get_mut::<Health>(mob) {
        health.heal(amount);
    }
    feed_event(world, mob, held);
    use_held_item(world, player, None);
    true
}

/// The owner of a pet tells it to sit down, or to stand up again.
pub(super) fn command_pet(world: &mut World, player: Entity, mob: Entity) {
    if world.get::<SittableConfig>(mob).is_none()
        || !pets::owns(world, player, mob)
        || !within_reach(world, player, mob)
    {
        return;
    }
    let sit = world.get::<pets::Sitting>(mob).is_none();
    pets::set_sitting(world, mob, sit);
}
