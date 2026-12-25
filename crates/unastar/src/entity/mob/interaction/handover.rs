//! Items a player gives a mob to hold and takes back: the `minecraft:interact`
//! rows with `give_item` and `take_item` (the allay's), and the amethyst shard
//! that makes two allays of a dancing one.
//!
//! - A mob whose hand is empty takes one of the held item and keeps to the
//!   player from then on (`mob::life::pets::set_keeper`).
//! - An empty hand takes the item back, whoever's it is; what the mob
//!   collected falls at its feet, and it keeps to nobody.
//! - With something in both hands the item does what it does on any mob.
//!
//! The rows' own filters come first: the allay's let a player who sneaks, or
//! holds a lead, use the item instead. A name tag has no such exception, so an
//! empty-handed allay is given it, which the Minecraft Wiki tells of Bedrock
//! too. That one item is given, and where the collected ones fall, are Java
//! Edition's rules; no capture shows either.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::EnumsActorEvent;
use tracing::warn;

use super::interact::{broadcast_actor_event, use_held_item, use_held_item_with};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{Position, Rotation};
use crate::entity::mob::components::InteractConfig;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::life::allay::{Allay, DUPLICATION_COOLDOWN};
use crate::entity::mob::life::dancing::Dancing;
use crate::entity::mob::life::pets;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;

/// The item a dancing allay is duplicated with.
const DUPLICATES_ALLAYS: &str = "minecraft:amethyst_shard";

/// `player` clicked `mob` with `held` or an empty hand. Whether an item changed
/// hands.
pub(super) fn interact(
    world: &mut World,
    player: Entity,
    mob: Entity,
    held: Option<&ItemStack>,
) -> bool {
    if held.is_some_and(|held| duplicate(world, player, mob, held)) {
        return true;
    }
    let Some((gives, takes)) = passing_row(world, player, mob) else {
        return false;
    };
    let holds = mainhand(world, mob).is_some();
    match held {
        Some(held) if gives && !holds => give(world, player, mob, held),
        None if takes && holds => take_back(world, player, mob),
        _ => return false,
    }
    true
}

/// What the first row about handing items over that lets `player` do so
/// allows: giving one, taking it back.
fn passing_row(world: &World, player: Entity, mob: Entity) -> Option<(bool, bool)> {
    let facts = MobFacts {
        world,
        entity: mob,
        other: Some(player),
    };
    world
        .get::<InteractConfig>(mob)?
        .interactions
        .iter()
        .filter(|row| row.hands_over())
        .find(|row| {
            row.filter
                .as_ref()
                .is_none_or(|filter| filter.evaluate(&facts))
        })
        .map(|row| (row.give_item, row.take_item))
}

fn heard(world: &World, mob: Entity, sound: &str) {
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, sound, -1);
    }
}

fn give(world: &mut World, player: Entity, mob: Entity, held: &ItemStack) {
    let one = held.split(1).0.with_net_id(0);
    use_held_item(world, player, None);
    let mut equipment = world
        .entity_mut(mob)
        .take::<MobEquipment>()
        .unwrap_or_default();
    // Picked up: it always drops when the mob dies.
    equipment.set(GearSlot::Mainhand, one, true);
    world.entity_mut(mob).insert(equipment);
    pets::set_keeper(world, mob, Some(player));
    heard(world, mob, "item_given");
}

fn take_back(world: &mut World, player: Entity, mob: Entity) {
    let Some(item) = world
        .get_mut::<MobEquipment>(mob)
        .map(|mut equipment| equipment.take(GearSlot::Mainhand).stack)
    else {
        return;
    };
    use_held_item_with(world, player, false, vec![item]);
    let collected = world
        .get_mut::<MobInventory>(mob)
        .map(|mut inventory| inventory.take_all())
        .unwrap_or_default();
    if let Some(feet) = world.get::<Position>(mob).map(|position| position.0) {
        for stack in collected {
            spawn_item_drop(world, feet, stack, None);
        }
    }
    pets::set_keeper(world, mob, None);
    heard(world, mob, "item_taken");
}

/// `held` is an amethyst shard and `mob` an allay that dances and may be
/// duplicated: a second one appears where it is.
fn duplicate(world: &mut World, player: Entity, mob: Entity, held: &ItemStack) -> bool {
    let now = world.resource::<TickCounter>().current;
    let ready = world
        .get::<Allay>(mob)
        .is_some_and(|allay| allay.duplicates_at <= now);
    if held.item_id() != DUPLICATES_ALLAYS || !ready || world.get::<Dancing>(mob).is_none() {
        return false;
    }
    let (Some(kind), Some(feet), Some(yaw)) = (
        world
            .get::<MobKind>(mob)
            .map(|kind| std::sync::Arc::clone(&kind.0.identifier)),
        world.get::<Position>(mob).map(|position| position.0),
        world.get::<Rotation>(mob).map(|rotation| rotation.yaw),
    ) else {
        return false;
    };
    let copy = match spawn_mob(world, &kind, feet, yaw, SpawnCause::Spawned) {
        Ok(copy) => copy,
        Err(error) => {
            warn!(%error, "the allay could not be duplicated");
            return false;
        }
    };
    for allay in [mob, copy] {
        if let Some(mut allay) = world.get_mut::<Allay>(allay) {
            allay.duplicates_at = now + DUPLICATION_COOLDOWN;
        }
    }
    world.entity_mut(copy).insert(Persistent);
    // Their chunks are saved with the player that paid the shard.
    for allay in [mob, copy] {
        mark_exchanged(world, allay);
    }
    use_held_item(world, player, None);
    broadcast_actor_event(world, mob, EnumsActorEvent::LoveHearts, 0);
    heard(world, mob, "chime.amethyst_block");
    true
}
