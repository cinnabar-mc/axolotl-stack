//! Allow and deny blocks: who may not run commands neither builds nor breaks
//! above a deny block, up to the top of the world or the next allow block, and
//! may again above that.
//!
//! Not measured on BDS 1.26.51: the rule is the Minecraft Wiki's ("Allow",
//! "Deny"). An operator stands in for a player with the ability to build
//! anywhere, which the server does not know yet.

use bevy_ecs::prelude::{Entity, World};
use glam::IVec3;

use crate::registry::block::BlockId;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::types::BlockRegistryResource;
use crate::world::chunk::MIN_Y;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// Whether `player` may change the block at `pos` as far as allow and deny
/// blocks go. Looks down one column, once an action.
pub(crate) fn may_change(world: &World, player: Entity, pos: IVec3) -> bool {
    !denied(world, pos) || may(world, player, Ability::OperatorCommands)
}

/// Whether the nearest allow or deny block at or below `pos` denies. A deny
/// block guards itself too.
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
    (MIN_Y..=pos.y)
        .rev()
        .map(|y| {
            let (x, y, z) = world_to_local_coords(pos.x, y, pos.z);
            Some(chunk.inner.get_block(x, y, z))
        })
        .find(|&state| state == allow || state == deny)
        .is_some_and(|state| state == deny)
}
