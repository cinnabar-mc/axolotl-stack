//! Taming a mount (`minecraft:tamemount`).
//!
//! A wild mount has a temper. Food it likes raises it; an item it rejects (a
//! saddle) angers it, stays with the player and seats nobody. A player that
//! mounts it is run about with (`mob::ai::ride_tamed`) until the mount makes
//! up its mind ([`make_up_its_mind`]): a roll below the temper tames it for
//! that player, any other raises the temper and throws every rider off.
//!
//! Where a wild mount's temper starts, what each food adds and what a failed
//! ride adds are the definition's. BDS 1.26.71 showed the rest
//! (docs/research/mounts-bds-1.26.71.md): a hurt mount is healed by its food
//! and no calmer for it, a well one gets calmer with every bite, also beyond
//! `max_temper`.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;
use zuri_nbt::NBTTag;

use super::anger;
use crate::entity::EntityRandom;
use crate::entity::components::{Health, Player};
use crate::entity::mob::components::{HealableConfig, TamemountConfig};
use crate::entity::mob::interaction::interact::broadcast_actor_event;
use crate::entity::mob::life::pets;
use crate::entity::riding::{let_off, riders_of};
use crate::item::ItemStack;

/// A wild mount's temper: how near it is to being tamed.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Temper(pub i32);

/// Whether `mob` is a wild mount.
fn wild(world: &World, mob: Entity) -> Option<&TamemountConfig> {
    world
        .get::<TamemountConfig>(mob)
        .filter(|_| !pets::is_tamed(world, mob))
}

/// Raise `mount`'s temper by `by`. Nothing stops it at its highest.
fn raise(world: &mut World, mount: Entity, by: i32) {
    if let Some(mut temper) = world.get_mut::<Temper>(mount) {
        temper.0 = temper.0.saturating_add(by);
    }
}

/// Whether the wild `mount` takes offence at `held`. It takes nothing and
/// lets nobody on (public BDS 1.26.51 capture: a saddle used on a wild horse
/// stays in the hand, and no rider is linked).
pub fn takes_offence(world: &mut World, mount: Entity, held: &ItemStack) -> bool {
    let offended = wild(world, mount).is_some_and(|config| {
        config
            .reject_items
            .iter()
            .any(|item| item.matches(held.item_id(), held.damage))
    });
    if offended {
        anger(world, mount);
    }
    offended
}

/// Whether `held` would heal `mob` now.
fn mends(world: &World, mob: Entity, held: &ItemStack) -> bool {
    world
        .get::<Health>(mob)
        .is_some_and(|health| health.current < health.max)
        && world.get::<HealableConfig>(mob).is_some_and(|config| {
            config
                .items
                .iter()
                .any(|food| food.item.matches(held.item_id(), held.damage))
        })
}

/// A wild mount that is well eats `held` if that raises its temper; the caller
/// uses the item up and shows it eaten.
pub fn eat(world: &mut World, mount: Entity, held: &ItemStack) -> bool {
    let Some(config) = wild(world, mount) else {
        return false;
    };
    let Some(gain) = config
        .feed_items
        .iter()
        .find(|(item, _)| item.matches(held.item_id(), held.damage))
        .map(|(_, gain)| *gain)
        .filter(|gain| *gain > 0)
    else {
        return false;
    };
    if mends(world, mount, held) {
        return false;
    }
    raise(world, mount, gain);
    true
}

/// The wild `mount` decides about the player on it.
pub fn make_up_its_mind(world: &mut World, mount: Entity) {
    let Some(config) = wild(world, mount).cloned() else {
        return;
    };
    let Some(player) = riders_of(world, mount)
        .iter()
        .copied()
        .find(|rider| world.get::<Player>(*rider).is_some())
    else {
        return;
    };
    let temper = world.get::<Temper>(mount).map_or(0, |temper| temper.0);
    let roll = world
        .resource_mut::<EntityRandom>()
        .0
        .gen_range(0..config.max_temper.max(1));
    if roll < temper && pets::own(world, mount, player, config.tame_event.as_ref()) {
        broadcast_actor_event(world, mount, EnumsActorEvent::TamingSucceeded, 0);
        return;
    }
    raise(world, mount, config.attempt_temper_mod);
    let_off(world, mount);
    broadcast_actor_event(world, mount, EnumsActorEvent::TamingFailed, 0);
    anger(world, mount);
}

/// The saved temper (Minecraft Wiki, Bedrock entity format: an Int).
const TEMPER: &str = "Temper";

pub fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let temper = world.get::<Temper>(mob)?;
    Some((TEMPER, NBTTag::Int(temper.0.into())))
}

/// Restore the temper of a mount that is still wild. A record without one
/// keeps the temper the mount was just given.
pub fn restore(world: &mut World, mob: Entity, fields: &HashMap<String, NBTTag>) {
    let Some(low) = world
        .get::<TamemountConfig>(mob)
        .map(|config| config.min_temper)
    else {
        return;
    };
    if let Some(NBTTag::Int(temper)) = fields.get(TEMPER) {
        world.entity_mut(mob).insert(Temper(temper.0.max(low)));
    }
}
