//! Picking berries: a click on a sweet berry bush or a cave vine that bears
//! them drops what breaking it by hand would (`measured/block_drops/`) and
//! leaves the plant. A fox picks them too (`mob::ai::raid_garden`).

use bevy_ecs::prelude::{Entity, World};
use glam::{DVec3, IVec3};

use super::crops::RIPE_BERRY_GROWTH;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_drops::{block_drops, pop_resource};
use crate::server::game::block_use::held_id;
use crate::server::game::blocks::set_block;

/// First stage of a sweet berry bush with berries.
const FIRST_BERRY_GROWTH: i32 = 2;
/// Stage of a sweet berry bush after picking.
const PICKED_GROWTH: i32 = 1;

/// The plant `state` of `entry` without its berries, and the sound of picking
/// them; `None` when it bears none.
pub(crate) fn picked(entry: &BlockEntry, state: u32) -> Option<(u32, &'static str)> {
    match entry.block_id() {
        BlockId::SWEET_BERRY_BUSH => {
            let Some(StateValue::Int(FIRST_BERRY_GROWTH..)) = entry.state_value(state, "growth")
            else {
                return None;
            };
            let bare = entry.with_state_value(state, "growth", StateValue::Int(PICKED_GROWTH))?;
            Some((bare, "block.sweet_berry_bush.pick"))
        }
        BlockId::CAVE_VINES_BODY_WITH_BERRIES | BlockId::CAVE_VINES_HEAD_WITH_BERRIES => {
            let bare = BlockRegistry::vanilla().get(BlockId::CAVE_VINES.0)?;
            Some((bare.state_like(entry, state), "pick_berries.cave_vines"))
        }
        _ => None,
    }
}

/// `picker` takes the berries of the plant at `pos`: they are the caller's to
/// give or drop. `None` when it bears none.
pub(crate) fn pick(world: &mut World, picker: Entity, pos: IVec3) -> Option<Vec<ItemStack>> {
    let state = world.block_at(pos)?;
    let (bare, sound) = picked(world.registry().get_by_runtime_id(state)?, state)?;
    let berries = block_drops(world, state, None);
    set_block(world, pos, bare, false);
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, Some(picker), centre, sound, -1);
    Some(berries)
}

/// Drop a picked berry at the plant.
pub(crate) fn drop_at(world: &mut World, pos: IVec3, berries: ItemStack) {
    pop_resource(world, pos, berries);
}

/// A player clicked the block `state` of `entry` at `pos`: `Some` when they
/// picked berries, as [`crate::server::game::block_use::used`] answers.
pub(in crate::server::game) fn used(
    world: &mut World,
    player: Entity,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
) -> Option<bool> {
    picked(entry, state)?;
    // Bone meal grows a bush that has a stage left.
    let growing = entry.block_id() == BlockId::SWEET_BERRY_BUSH
        && matches!(
            entry.state_value(state, "growth"),
            Some(StateValue::Int(growth)) if growth < RIPE_BERRY_GROWTH
        );
    if growing && held_id(world, player).as_deref() == Some("minecraft:bone_meal") {
        return None;
    }
    for stack in pick(world, player, pos)? {
        drop_at(world, pos, stack);
    }
    Some(false)
}
