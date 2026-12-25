//! Allow, deny and border blocks: who may not run commands neither builds nor
//! breaks above a deny block, up to the top of the world or the next allow block,
//! and may again above that; and nowhere above or below a border block, whatever
//! else its column has.
//!
//! The rules are those the game itself tells players
//! (`howtoplay.permissionBlocks` in the vanilla language file), which speak of
//! players alone: explosions, pistons, liquids and mobs go on. Not measured on BDS
//! 1.26.51. An operator stands in for a player with the ability to build
//! anywhere, which the server does not know yet.

use bevy_ecs::prelude::{Entity, World};
use glam::IVec3;

use crate::registry::block::BlockId;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::types::BlockRegistryResource;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Whether `player` may change the block at `pos` as far as allow, deny and border
/// blocks go. Looks down one column, once an action.
pub(crate) fn may_change(world: &World, player: Entity, pos: IVec3) -> bool {
    !denied(world, pos) || may(world, player, Ability::OperatorCommands)
}

/// Whether the column of `pos` has a border block, or the nearest allow or deny block
/// at or below `pos` denies. A deny block guards itself too.
fn denied(world: &World, pos: IVec3) -> bool {
    let (Some(chunks), Some(registry)) = (
        world.get_resource::<ChunkManager>(),
        world.get_resource::<BlockRegistryResource>(),
    ) else {
        return false;
    };
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let Some(chunk) = chunks
        .get_by_coords(cx, cz)
        .and_then(|chunk| world.get::<ChunkData>(chunk))
    else {
        return false;
    };
    let default = |block: BlockId| registry.0.get(block.0).map(|entry| entry.default_state_id);
    let (allow, deny) = (default(BlockId::ALLOW), default(BlockId::DENY));
    let at = |y: i32| {
        let (x, y, z) = world_to_local_coords(pos.x, y, pos.z);
        chunk.inner.get_block(x, y, z)
    };
    let bounds = chunk.inner.block_bounds();
    if bounds
        .clone()
        .any(|y| registry.0.is(at(y), BlockId::BORDER_BLOCK))
    {
        return true;
    }
    (bounds.start..=pos.y)
        .rev()
        .map(|y| Some(at(y)))
        .find(|&state| state == allow || state == deny)
        .is_some_and(|state| state == deny)
}
