//! Many blocks that change at once are told together.
//!
//! BDS 1.26.51 sends a tick's changes once, per sub-chunk (none of 290,000
//! recorded changes went out both alone and in a batch), in step with what
//! belongs to them: the blocks an explosion breaks, then the items, then its
//! sound; the piston's own actor, the blocks it moves, the moved blocks' actors,
//! then its sound. [`together`] tells what is changed inside it when it ends, or
//! when something that has to come after the blocks asks for it ([`tell`]): in
//! every recorded click the sound follows the block, and the click corrections
//! come before it. [`super::set_block`] is such a scope of its own. Other changes
//! go with the tick's batch.

use bevy_ecs::prelude::{Entity, Resource, World};
use glam::IVec3;

use crate::server::game::falling::sync::BlockSyncs;
use crate::server::game::liquids::live::{Change, Repeats, send_batch};
use crate::world::ecs::{BlockBroadcastEvent, ChunkData};
use crate::world::ecs::{world_to_chunk_coords, world_to_local_coords};

/// The changes made inside [`together`] and not told yet, with the state each
/// left when repeats are listed.
#[derive(Resource)]
struct Untold {
    repeats: Repeats,
    changes: Vec<(BlockBroadcastEvent, Option<u32>)>,
}

/// Runs `change`, and tells the viewers all the blocks it changed when it is
/// done, each once with what it became. Inside another call it is part of that
/// one.
pub(crate) fn together<R>(world: &mut World, change: impl FnOnce(&mut World) -> R) -> R {
    hold_back(world, Repeats::Merged, change)
}

/// [`together`], but every change is listed, in order, with what it wrote: the
/// circuit and its pistons.
pub(crate) fn in_order<R>(world: &mut World, change: impl FnOnce(&mut World) -> R) -> R {
    hold_back(world, Repeats::Listed, change)
}

fn hold_back<R>(world: &mut World, repeats: Repeats, change: impl FnOnce(&mut World) -> R) -> R {
    if holds_back(world) {
        return change(world);
    }
    world.insert_resource(Untold {
        repeats,
        changes: Vec::new(),
    });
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

/// What `layer` holds at `pos` now.
pub(in crate::server::game) fn state_now(world: &World, pos: IVec3, layer: u8) -> Option<u32> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let chunk = world
        .get_resource::<crate::world::ecs::ChunkManager>()?
        .get_by_coords(cx, cz)?;
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    let data = &world.get::<ChunkData>(chunk)?.inner;
    Some(data.get_block_layer(x, y, z, layer))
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
    let Some(repeats) = world.get_resource::<Untold>().map(|untold| untold.repeats) else {
        world.write_message(change);
        return;
    };
    let state = match repeats {
        Repeats::Listed => state_now(world, change.block_pos, change.layer),
        Repeats::Merged => None,
    };
    world.resource_mut::<Untold>().changes.push((change, state));
}

/// Tells the viewers what was held back so far.
pub(crate) fn tell(world: &mut World) {
    let Some(mut untold) = world.get_resource_mut::<Untold>() else {
        return;
    };
    let repeats = untold.repeats;
    let held = std::mem::take(&mut untold.changes);
    if held.is_empty() {
        return;
    }
    let syncs = world.get_resource::<BlockSyncs>();
    let changes: Vec<Change> = held
        .into_iter()
        .filter_map(|(change, wrote)| {
            let state = wrote.or_else(|| state_now(world, change.block_pos, change.layer))?;
            let pos = change.block_pos;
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
    send_batch(world, &changes, repeats);
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::{McpePacket, McpePacketData};

    use super::*;
    use crate::entity::components::PlayerSession;
    use crate::registry::BlockRegistry;
    use crate::server::game::blocks::write_block;
    use crate::world::chunk::{Chunk, blocks};
    use crate::world::ecs::{ChunkManager, ChunkPosition, ChunkViewers};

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
    }

    /// Changes in order are listed one by one, each with what it wrote.
    #[test]
    fn changes_in_order_keep_what_each_wrote() {
        let (mut world, mut rx) = watched();
        let at = IVec3::new(0, 60, 0);
        in_order(&mut world, |world| {
            write_block(world, at, *blocks::STONE, false);
            write_block(world, at, *blocks::SAND, false);
        });
        let McpePacketData::UpdateSubChunkBlocksPacket(batch) = rx.try_recv().unwrap().data else {
            panic!("a batch");
        };
        let told: Vec<u32> = batch
            .blocks_changed
            .blocks_changed_standards
            .iter()
            .map(|block| block.runtime_id)
            .collect();
        let ids = crate::registry::block::BlockNetworkIds::Hashed;
        let wrote = [*blocks::STONE, *blocks::SAND].map(|state| ids.to_wire(state));
        assert_eq!(told, wrote);
    }

    /// A change made alone goes out with the tick's batch and only there; a
    /// block with an actor goes out at once and only then.
    #[test]
    fn a_change_made_alone_is_told_once() {
        use bevy_ecs::system::RunSystemOnce;
        let (mut world, mut rx) = watched();
        let chest = BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:chest")
            .unwrap();
        for (block, at_once, later) in [(*blocks::STONE, vec![], vec![1]), (chest, vec![1], vec![])]
        {
            write_block(&mut world, IVec3::new(5, 60, 0), block, false);
            assert_eq!(sizes(&mut rx), at_once);
            world
                .run_system_once(crate::server::broadcast::broadcast_block_updates)
                .unwrap();
            world
                .resource_mut::<bevy_ecs::message::Messages<BlockBroadcastEvent>>()
                .clear();
            assert_eq!(sizes(&mut rx), later);
        }
    }

    /// [`set_block`](crate::server::game::blocks::set_block) has told its block
    /// when it returns, for the sound that follows, and not again; inside
    /// [`together`] it waits.
    #[test]
    fn a_block_that_is_set_is_told_before_what_follows() {
        use crate::server::game::blocks::set_block;
        let (mut world, mut rx) = watched();
        set_block(&mut world, IVec3::new(5, 60, 0), *blocks::STONE, false);
        assert_eq!(sizes(&mut rx), [1]);
        together(&mut world, |world| {
            set_block(world, IVec3::new(6, 60, 0), *blocks::STONE, false);
            assert!(rx.try_recv().is_err());
            tell(world);
            assert_eq!(sizes(&mut rx), [1]);
        });
        assert!(rx.try_recv().is_err());
        let left = world
            .resource_mut::<bevy_ecs::message::Messages<BlockBroadcastEvent>>()
            .drain()
            .count();
        assert_eq!(left, 0);
    }

    /// What acts apart finds the blocks told.
    #[test]
    fn acting_apart_tells_the_blocks_before() {
        let (mut world, mut rx) = watched();
        together(&mut world, |world| {
            for x in 0..2 {
                write_block(world, IVec3::new(x, 60, 0), *blocks::STONE, false);
            }
            assert!(rx.try_recv().is_err());
            apart(world, |_| {
                assert_eq!(sizes(&mut rx), [2]);
            });
            write_block(world, IVec3::new(4, 60, 0), *blocks::STONE, false);
        });
        assert_eq!(sizes(&mut rx), [1]);
    }
}
