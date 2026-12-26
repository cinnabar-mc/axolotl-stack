//! `minecraft:boostable`: a rider uses its boost item (the carrot on a stick)
//! to speed its mount up for a while. How the mount is steered is
//! `mob::ai::mount`.

use bevy_ecs::prelude::*;

use super::mount_of;
use crate::ecs::resources::TickCounter;
use crate::entity::mob::components::riding::{BoostConfig, BoostItem};
use crate::server::game::durability::wear_held;
use crate::server::game::item_use::{held, set_slot};
use crate::server::game::world_stack;

/// A mount is boosted until this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Boosted {
    pub until_tick: u64,
}

/// How much more a boosted mount is pushed for each unit of its
/// `speed_multiplier`: BDS 1.26.71's pig and strider, which both author 1.35, go
/// 3.055 times as fast on land, and the strider in lava. Provisional: what another
/// multiplier would do.
const BOOST_PUSH: f32 = 3.055 / 1.35;

/// How much harder `mount` is pushed at `tick`.
pub fn boost_factor(world: &World, mount: Entity, tick: u64) -> f32 {
    world
        .get::<Boosted>(mount)
        .filter(|boosted| tick < boosted.until_tick)
        .and_then(|_| world.get::<BoostConfig>(mount))
        .map_or(1.0, |config| config.speed_multiplier * BOOST_PUSH)
}

/// `player` uses its held item in the air: a boost item of the mob it rides
/// boosts that mob, unless it is boosted already, and wears. A worn-out item
/// becomes its `replace_item`.
pub fn boost(world: &mut World, player: Entity) {
    let now = world.resource::<TickCounter>().current;
    let Some(mount) = mount_of(world, player) else {
        return;
    };
    let (Some((slot, stack)), Some(config)) =
        (held(world, player), world.get::<BoostConfig>(mount))
    else {
        return;
    };
    let Some(BoostItem {
        damage, replace, ..
    }) = config
        .items
        .iter()
        .find(|boost| boost.item.matches(stack.item_id(), stack.damage))
        .cloned()
    else {
        return;
    };
    let until_tick = now + config.ticks;
    if world
        .get::<Boosted>(mount)
        .is_some_and(|boosted| now < boosted.until_tick)
    {
        return;
    }
    world.entity_mut(mount).insert(Boosted { until_tick });
    if wear_held(world, player, damage)
        && let Some(replacement) = replace.and_then(|item| world_stack(world, &item.identifier, 1))
    {
        set_slot(world, player, slot, replacement);
    }
}
