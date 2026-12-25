//! `minecraft:giveable`: a player hands a mob food (a panda takes bamboo and
//! cake).
//!
//! The mob takes one of the player's held item into its empty hand, its
//! `on_give` event fires, and it takes nothing more for `cooldown` seconds. A
//! mob that already holds something takes nothing, so no item is lost. What it
//! does with the food is up to its goals (`mob::ai::panda` snacks on it).
//!
//! The published description puts the item in the mob's inventory. Here it
//! goes to the hand, where viewers see it: no capture shows where BDS has it.

use bevy_ecs::prelude::*;

use super::fire_self_event;
use super::interact::use_held_item;
use crate::ecs::TickCounter;
use crate::entity::mob::ai::land::hold;
use crate::entity::mob::components::panda::GiveableConfig;
use crate::entity::mob::gear::mainhand;
use crate::item::ItemStack;

/// The mob takes nothing from a player before this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
struct GiveCooldown {
    until_tick: u64,
}

/// `player` offers `mob` one of `held`; whether the mob took it.
pub(super) fn give(world: &mut World, player: Entity, mob: Entity, held: &ItemStack) -> bool {
    let Some(config) = world.get::<GiveableConfig>(mob) else {
        return false;
    };
    let Some(trigger) = config
        .triggers
        .iter()
        .find(|trigger| {
            trigger
                .items
                .iter()
                .any(|item| item.matches(held.item_id(), held.damage))
        })
        .cloned()
    else {
        return false;
    };
    let now = world.resource::<TickCounter>().current;
    let waits = world
        .get::<GiveCooldown>(mob)
        .is_some_and(|cooldown| now < cooldown.until_tick);
    if waits || mainhand(world, mob).is_some() {
        return false;
    }
    let (one, _) = held.split(1);
    hold(world, mob, one);
    use_held_item(world, player, None);
    world.entity_mut(mob).insert(GiveCooldown {
        until_tick: now + trigger.cooldown_ticks,
    });
    if let Some(event) = &trigger.on_give {
        fire_self_event(world, mob, event, Some(player));
    }
    true
}
