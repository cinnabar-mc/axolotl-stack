//! What a dispenser does with items that act on the world in front as a player's
//! would: spawn eggs, buckets with a mob, honeycomb, glass bottles, and what
//! lights a candle or a campfire.
//!
//! None of it is recorded on BDS 1.26.51; it follows public references of both
//! editions.

use bevy_ecs::prelude::World;

use super::{Fired, Shot, Used, in_world};
use crate::entity::mob::interaction::interact;
use crate::item::ItemStack;
use crate::registry::block::LiquidKind;
use crate::server::game::item_use::{fish_bucket, on_block};
use crate::server::game::items::world_stack;

/// What `stack` does; `None` for an item that is none of this module's.
pub(super) fn act(world: &mut World, shot: &Shot, stack: &ItemStack) -> Option<Fired> {
    let item = stack.item_id();
    if !in_world(world, shot.front) {
        return None;
    }
    let done = if interact::spawn_egg_actor(item).is_some() {
        interact::hatch_dispensed(world, item, shot.front)
    } else if fish_bucket::is_fish_bucket(item) {
        let bucket = world_stack(world, "minecraft:bucket", 1)?;
        return Some(if fish_bucket::pour(world, stack, &[shot.front]) {
            Used::leaving(bucket).into()
        } else {
            Fired::Popped
        });
    } else if item == "minecraft:honeycomb" {
        on_block::wax_at(world, shot.front)
    } else {
        return None;
    };
    Some(if done {
        Used::one_of(stack).into()
    } else {
        Fired::Popped
    })
}

/// A glass bottle fills with the water in front.
pub(super) fn bottle(world: &World, shot: &Shot) -> Option<ItemStack> {
    let registry = crate::entity::systems::BlockSource::registry(world);
    let block = super::super::super::blocks::block_at(world, shot.front.into())?;
    let layer = super::super::super::blocks::layer_at(world, shot.front);
    let water = [Some(block), layer].into_iter().flatten().any(|state| {
        registry
            .liquid_state(state)
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0)
    });
    // With aux value 0 a potion is a bottle of water.
    water
        .then(|| world_stack(world, "minecraft:potion", 1))
        .flatten()
}
