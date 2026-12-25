//! Many blocks that change at once are told together.
//!
//! BDS 1.26.51 sends a tick's changes once, per sub-chunk, ahead of what comes
//! with them: the blocks an explosion breaks, then the items, then its sound; a
//! piston's blocks, then its sounds, then the block actors (none of 290,000
//! recorded changes went out both alone and in a batch). [`together`] does so
//! for what is changed inside it; other changes are sent when they are made and
//! again with the tick's batch.

use bevy_ecs::prelude::{Entity, Resource, World};
use glam::IVec3;

use crate::server::game::falling::sync::BlockSyncs;
use crate::server::game::liquids::live::{Change, send_batch};
use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager};
use crate::world::ecs::{world_to_chunk_coords, world_to_local_coords};

/// The changes made inside [`together`] and not told yet.
#[derive(Resource, Default)]
struct Untold(Vec<BlockBroadcastEvent>);

/// Runs `change`, and tells the viewers all the blocks it changed when it is
/// done. Inside another call it is part of that one.
pub(crate) fn together<R>(world: &mut World, change: impl FnOnce(&mut World) -> R) -> R {
    if holds_back(world) {
        return change(world);
    }
    world.insert_resource(Untold::default());
    let done = change(world);
    tell(world);
    world.remove_resource::<Untold>();
    done
}

/// Runs `act` as if it were outside [`together`]: for what may put a block
/// actor in place, which clients need the block for first.
pub(crate) fn apart<R>(world: &mut World, act: impl FnOnce(&mut World) -> R) -> R {
    tell(world);
    let held = world.remove_resource::<Untold>();
    let done = act(world);
    if let Some(held) = held {
        world.insert_resource(held);
    }
    done
}

/// Whether changes are held back now ([`together`]).
pub(super) fn holds_back(world: &World) -> bool {
    world.contains_resource::<Untold>()
}

/// Notes a change for the viewers: for the end of [`together`], or for the
/// tick's batch.
pub(super) fn note(
    world: &mut World,
    chunk_entity: Entity,
    block_pos: IVec3,
    layer: u8,
    flags: u32,
) {
    let change = BlockBroadcastEvent {
        chunk_entity,
        block_pos,
        layer,
        flags,
    };
    if let Some(mut untold) = world.get_resource_mut::<Untold>() {
        untold.0.push(change);
    } else {
        world.write_message(change);
    }
}

/// Tells the viewers what was held back so far, each block as it is now.
pub(crate) fn tell(world: &mut World) {
    let Some(untold) = world
        .get_resource_mut::<Untold>()
        .map(|mut untold| std::mem::take(&mut untold.0))
        .filter(|untold| !untold.is_empty())
    else {
        return;
    };
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return;
    };
    let syncs = world.get_resource::<BlockSyncs>();
    let changes: Vec<Change> = untold
        .into_iter()
        .filter_map(|change| {
            let pos = change.block_pos;
            let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
            let data = world.get::<ChunkData>(chunks.get_by_coords(cx, cz)?)?;
            let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
            let state = data.inner.get_block_layer(x, y, z, change.layer);
            Some(Change {
                pos,
                layer: u32::from(change.layer),
                state,
                flags: change.flags,
                sync: syncs
                    .filter(|_| change.layer == 0)
                    .and_then(|syncs| syncs.of(pos, state)),
            })
        })
        .collect();
    send_batch(world, &changes);
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::{McpePacket, McpePacketData};

    use super::*;
    use crate::entity::components::PlayerSession;
    use crate::registry::BlockRegistry;
    use crate::server::game::blocks::write_block;
    use crate::world::chunk::{Chunk, blocks};
    use crate::world::ecs::{ChunkPosition, ChunkViewers};

    fn watched() -> (World, tokio::sync::mpsc::Receiver<McpePacket>) {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.insert_resource(crate::server::game::types::BlockRegistryResource(
            std::sync::Arc::new(BlockRegistry::vanilla().clone()),
        ));
        world.insert_resource(crate::server::game::types::ServerConfigResource(
            Default::default(),
        ));
        world.insert_resource(bevy_ecs::message::Messages::<BlockBroadcastEvent>::default());
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let viewer = world
            .spawn(PlayerSession::new(1, "viewer".into(), None, None, tx))
            .id();
        let mut viewers = ChunkViewers::default();
        viewers.insert(viewer);
        let chunk = world
            .spawn((ChunkData::new(Chunk::new(0, 0)), viewers))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        (world, rx)
    }

    /// The number of blocks each packet names.
    fn sizes(rx: &mut tokio::sync::mpsc::Receiver<McpePacket>) -> Vec<usize> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|packet| match packet.data {
                McpePacketData::UpdateBlockPacket(_) => 1,
                McpePacketData::UpdateSubChunkBlocksPacket(batch) => {
                    batch.blocks_changed.blocks_changed_standards.len()
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// One packet for each sub-chunk, a block that changed twice in it once,
    /// and nothing left over for the tick's own batch.
    #[test]
    fn what_changes_together_is_told_once() {
        let (mut world, mut rx) = watched();
        together(&mut world, |world| {
            for x in 0..4 {
                write_block(world, IVec3::new(x, 60, 0), *blocks::STONE, false);
            }
            together(world, |world| {
                write_block(world, IVec3::new(0, 60, 0), *blocks::SAND, false);
                write_block(world, IVec3::new(0, 70, 0), *blocks::STONE, false);
            });
            assert!(rx.try_recv().is_err(), "nothing before the end");
        });
        assert_eq!(sizes(&mut rx), [4, 1]);
        let left = world
            .resource_mut::<bevy_ecs::message::Messages<BlockBroadcastEvent>>()
            .drain()
            .count();
        assert_eq!(left, 0);
        write_block(&mut world, IVec3::new(5, 60, 0), *blocks::STONE, false);
        assert_eq!(sizes(&mut rx), [1]);
    }

    /// What acts apart finds the blocks told, and its own go out at once.
    #[test]
    fn acting_apart_tells_the_blocks_before() {
        let (mut world, mut rx) = watched();
        together(&mut world, |world| {
            for x in 0..2 {
                write_block(world, IVec3::new(x, 60, 0), *blocks::STONE, false);
            }
            apart(world, |world| {
                write_block(world, IVec3::new(3, 60, 0), *blocks::STONE, false);
            });
            write_block(world, IVec3::new(4, 60, 0), *blocks::STONE, false);
        });
        assert_eq!(sizes(&mut rx), [2, 1, 1]);
    }
}
