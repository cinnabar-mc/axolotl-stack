//! Ominous item spawners (`minecraft:ominous_item_spawner`): an item that hangs over a
//! fighter of an ominous trial and comes down on it.
//!
//! It stays where it was put for [`WAITS`] ticks. Then what a dispenser would throw is
//! thrown straight down, anything else falls as an item, and it is gone.
//! `server::game::block_update::trial_spawner` puts them there.
//!
//! The vanilla pack has the actor without any component and the items; when and how it
//! lets go follows public reference (minecraft.wiki "Ominous Item Spawner", Java
//! Edition's numbers). Nothing of it is measured on BDS 1.26.51.

use std::ops::RangeInclusive;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;

use super::launch_dispensed;
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::{EntityRandom, spawn_item_drop};
use crate::item::ItemStack;

const WAITS: RangeInclusive<u64> = 60..=120;
/// It is heard this many ticks before it lets go.
const WARNS: u64 = 36;

/// What one lets go, and the tick it does.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ItemSpawner {
    item: ItemStack,
    due: u64,
}

/// Hang one of `item` up at `at`; whether it hangs there.
pub(crate) fn hang(world: &mut World, at: DVec3, item: &ItemStack) -> bool {
    let name = ActorType::OminousItemSpawner.name();
    let spawner = match spawn_mob(world, name, at, 0.0, SpawnCause::Spawned) {
        Ok(spawner) => spawner,
        Err(error) => {
            warn!(%error, "an ominous item spawner could not be spawned");
            return false;
        }
    };
    let waits = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(WAITS);
    let due = world.resource::<TickCounter>().current + waits;
    let item = item.clone().with_count(1);
    world.entity_mut(spawner).insert(ItemSpawner { item, due });
    record_spawn_state(world, spawner, Some(false));
    play_level_sound(world, None, at, "ominous_item_spawner.spawn_item_begin", -1);
    true
}

/// System (exclusive): warn of the items about to come, and let go those that are due.
pub fn tick_item_spawners(
    world: &mut World,
    spawners: &mut QueryState<(Entity, &ItemSpawner, &Position)>,
    mut soon: Local<Vec<DVec3>>,
    mut due: Local<Vec<(Entity, DVec3, ItemStack)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (entity, spawner, at) in spawners.iter(world) {
        if now >= spawner.due {
            due.push((entity, at.0, spawner.item.clone()));
        } else if now + WARNS == spawner.due {
            soon.push(at.0);
        }
    }
    for at in soon.drain(..) {
        let sound = "ominous_item_spawner.about_to_spawn_item";
        play_level_sound(world, None, at, sound, -1);
    }
    for (entity, at, item) in due.drain(..) {
        world.despawn(entity);
        match launch_dispensed(world, &item, at, DVec3::NEG_Y) {
            Ok(Some(_)) => {}
            Ok(None) => {
                spawn_item_drop(world, at, item, None);
            }
            Err(error) => {
                warn!(%error, item = item.item_id(), "an ominous item could not be thrown");
                spawn_item_drop(world, at, item, None);
            }
        }
        play_level_sound(world, None, at, "ominous_item_spawner.spawn_item", -1);
    }
}
