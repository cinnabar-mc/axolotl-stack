//! Players taming, feeding and commanding pets.
//!
//! - A `minecraft:tameable` or `minecraft:trusting` item is used up on every
//!   try and works with the authored probability. Viewers see `ActorEvent`
//!   TamingSucceeded (hearts) or TamingFailed (smoke); a tamed mob belongs to
//!   the player ([`pets::tame`]), a trusting one to nobody.
//! - A `minecraft:healable` item heals a hurt mob by its `heal_amount` and
//!   gives it the item's effects (a cookie kills a parrot).
//! - An interaction by the owner that did nothing else makes a
//!   `minecraft:sittable` pet sit down or stand up.
//!
//! Called only by [`super::interact::player_interact`], which decides whether
//! the player can touch the mob at all.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    EnumsActorEvent, EnumsMinecraftEventingInteractionType as Interaction,
};
use rand::Rng;

use super::fire_self_event;
use super::interact::{broadcast_actor_event, fed_by, feed_event, left_over, use_held_item};
use super::leash::interaction_event;
use crate::entity::EntityRandom;
use crate::entity::components::{ActiveEffect, Health};
use crate::entity::effects::give_from_item;
use crate::entity::mob::components::tame::Persuasion;
use crate::entity::mob::components::{
    HealableConfig, SittableConfig, TameableConfig, TrustingConfig,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::life::pets;
use crate::entity::mob::mounts::temper;
use crate::item::ItemStack;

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
    let result = persuasion
        .results
        .iter()
        .find(|(item, _)| item.matches(held.item_id(), held.damage))
        .and_then(|(_, result)| left_over(world, result));
    use_held_item(world, player, result);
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
            interaction_event(world, player, mob, Interaction::Taming);
        }
        return true;
    }
    if let Some(TrustingConfig(trust)) = world.get::<TrustingConfig>(mob).cloned()
        && let Some(worked) = persuade(world, player, mob, held, &trust)
    {
        if worked && let Some(event) = &trust.event {
            fire_self_event(world, mob, event, Some(player));
        }
        return true;
    }
    // What a wild mount eats heals it too.
    let eaten = temper::eat(world, mob, held);
    if heal(world, player, mob, held) {
        return true;
    }
    if eaten {
        feed_event(world, mob, held);
        fed_by(world, mob, player);
        use_held_item(world, player, None);
    }
    eaten
}

fn heal(world: &mut World, player: Entity, mob: Entity, held: &ItemStack) -> bool {
    let Some(config) = world.get::<HealableConfig>(mob) else {
        return false;
    };
    let Some(food) = config
        .items
        .iter()
        .find(|entry| entry.item.matches(held.item_id(), held.damage))
        .cloned()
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
        health.heal(food.amount);
    }
    for given in food.effects.iter() {
        if world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < given.chance {
            let active = ActiveEffect::new(given.level, given.ticks);
            give_from_item(world, mob, given.effect, active);
        }
    }
    feed_event(world, mob, held);
    fed_by(world, mob, player);
    let result = food.result.and_then(|result| left_over(world, &result));
    use_held_item(world, player, result);
    true
}

/// The owner of a pet tells it to sit down, or to stand up again.
pub(super) fn command_pet(world: &mut World, player: Entity, mob: Entity) -> bool {
    if world.get::<SittableConfig>(mob).is_none() || !pets::owns(world, player, mob) {
        return false;
    }
    let sit = world.get::<pets::Sitting>(mob).is_none();
    pets::set_sitting(world, mob, sit);
    interaction_event(world, player, mob, Interaction::Commanding);
    true
}
