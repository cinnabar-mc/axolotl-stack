//! Picking berries: a click on a sweet berry bush or a cave vine that bears
//! them drops what breaking it by hand would (`measured/block_drops/`) and
//! leaves the plant.

use bevy_ecs::prelude::{Entity, World};
use glam::{DVec3, IVec3};

use super::crops::RIPE_BERRY_GROWTH;
use crate::entity::mob::net::sound::play_level_sound;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_drops::{block_drops, pop_resource};
use crate::server::game::block_use::held_id;
use crate::server::game::blocks::set_block;

/// First stage of a sweet berry bush with berries.
const FIRST_BERRY_GROWTH: i32 = 2;
/// Stage of a sweet berry bush after picking.
const PICKED_GROWTH: i32 = 1;

/// A player clicked the block `state` of `entry` at `pos`: `Some` when they
/// picked berries, as [`crate::server::game::block_use::used`] answers.
pub(in crate::server::game) fn used(
    world: &mut World,
    player: Entity,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
) -> Option<bool> {
    let (picked, sound) = match entry.block_id() {
        BlockId::SWEET_BERRY_BUSH => {
            let Some(StateValue::Int(growth)) = entry.state_value(state, "growth") else {
                return None;
            };
            // Bone meal grows a bush that has a stage left.
            let fed = growth < RIPE_BERRY_GROWTH
                && held_id(world, player).as_deref() == Some("minecraft:bone_meal");
            if growth < FIRST_BERRY_GROWTH || fed {
                return None;
            }
            let picked = entry.with_state_value(state, "growth", StateValue::Int(PICKED_GROWTH))?;
            (picked, "block.sweet_berry_bush.pick")
        }
        BlockId::CAVE_VINES_BODY_WITH_BERRIES | BlockId::CAVE_VINES_HEAD_WITH_BERRIES => {
            let bare = BlockRegistry::vanilla().get(BlockId::CAVE_VINES.0)?;
            (bare.state_like(entry, state), "pick_berries.cave_vines")
        }
        _ => return None,
    };
    let berries = block_drops(world, state, None);
    set_block(world, pos, picked, false);
    for stack in berries {
        pop_resource(world, pos, stack);
    }
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, Some(player), centre, sound, -1);
    Some(false)
}
