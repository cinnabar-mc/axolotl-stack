//! Ominous item spawners (`minecraft:ominous_item_spawner`): an item that hangs over a
//! fighter of an ominous trial and comes down on it.
//!
//! It stays where it was put for [`WAITS`] ticks. Then what a dispenser would throw is
//! thrown straight down, anything else falls as an item, and it is gone.
//! `server::game::block_update::trial_spawner` puts them there.
//!
//! Measured on BDS 1.26.71 (`docs/research/trial-mobs-bds-1.26.71.md`): the waits, the
//! warning, the sounds, and that its actor data tell the clients the item
//! (`DISPLAY_TILE_RUNTIME_ID`) and the wait (`DISPLAY_OFFSET`). A lingering potion leaves
//! at 0.5 a tick, a wind charge at 1.5 and an arrow at 1.1, as from a dispenser. What
//! happens to an item dispensers do not throw follows public reference: its tables have
//! none.

use std::ops::RangeInclusive;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::bedrock::codec::Nbt;
use jolyne::valentine::types::{
    DataItemCompoundTagPayload, DataItemEntryPayload, EnumsDataItemType,
};
use rand::Rng;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::encoding::NetworkLittleEndian;

use super::launch_dispensed;
use crate::block_entity::item_to_nbt;
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::{EntityRandom, spawn_item_drop};
use crate::item::ItemStack;

const WAITS: RangeInclusive<u64> = 60..=120;
/// It is heard this many ticks before it lets go.
const WARNS: u64 = 35;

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
    let mut nbt = Vec::new();
    if let Err(error) = item_to_nbt(&item).write(&mut nbt, NetworkLittleEndian) {
        warn!(%error, "an ominous item did not encode");
        nbt = b"\n\0\0".to_vec();
    }
    let mut entity = world.entity_mut(spawner);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_payload(
            ids::DISPLAY_TILE_RUNTIME_ID,
            DataItemEntryPayload::DataItemCompoundTagPayload(DataItemCompoundTagPayload {
                type_: EnumsDataItemType::CompoundTag,
                value: Nbt(nbt.into()),
            }),
        );
        metadata.set_int(ids::DISPLAY_OFFSET, waits as i32);
    }
    entity.insert(ItemSpawner { item, due });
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
