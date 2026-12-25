//! Many blocks a command writes at once (`/fill`, `/clone`).
//!
//! BDS 1.26.51 sends them after the command as one `UpdateSubChunkBlocks` per
//! subchunk, or an `UpdateBlock` where a subchunk has a single change
//! (`crates/bds-extractor/captures/1.26.51/operator-commands`, segments
//! `fill` and `clone`): in the order they were written, a block written twice
//! listed twice.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, UpdateSubChunkBlocksChangedInfo, UpdateSubChunkNetworkBlockInfo,
};
use jolyne::valentine::{McpePacket, UpdateBlockPacket, UpdateSubChunkBlocksPacket};

use super::blocks::{
    BLOCK_UPDATE_NEIGHBOURS, BLOCK_UPDATE_NETWORK, is_dry, layer_at, store_block_unsent,
    store_layer,
};
use crate::entity::components::PlayerSession;
use crate::registry::block::BlockNetworkIds;
use crate::world::ecs::{ChunkManager, ChunkViewers, world_to_chunk_coords};

/// Flags of a block a command writes.
pub(crate) const WRITTEN: u32 = BLOCK_UPDATE_NETWORK;
/// Flags of a block a command clears or breaks.
pub(crate) const CLEARED: u32 = BLOCK_UPDATE_NEIGHBOURS | BLOCK_UPDATE_NETWORK;
/// Flags `/clone` sends every block it copied with, once all are written.
pub(crate) const COPIED: u32 = (1 << 4) | BLOCK_UPDATE_NEIGHBOURS | BLOCK_UPDATE_NETWORK;

/// The unique id BDS sends with a block that is synchronised with no actor.
const NO_ACTOR: u64 = u64::MAX;

#[derive(Debug, Clone, Copy)]
struct Entry {
    pos: IVec3,
    /// 0: the block, 1: the liquid layer.
    layer: u32,
    state: u32,
    flags: u32,
}

/// The blocks written so far, in order.
#[derive(Debug, Default)]
pub(crate) struct BlockBatch(Vec<Entry>);

impl BlockBatch {
    /// Store `state` at `pos` without block updates. The liquid layer is sent
    /// only where the block brought water into a dry place, as
    /// [`super::blocks::set_block_by_command`] does.
    pub fn write(&mut self, world: &mut World, pos: IVec3, state: u32, flags: u32) {
        let was_dry = is_dry(world, pos);
        let Some(stored) = store_block_unsent(world, pos, state, true) else {
            return;
        };
        self.list(pos, 0, stored.block, flags);
        if let Some(layer) = stored.layer.filter(|_| was_dry) {
            self.list(pos, 1, layer, flags);
        }
    }

    /// Store `state` in the liquid layer at `pos` and list it, changed or
    /// not. Returns whether it changed.
    pub fn write_layer(&mut self, world: &mut World, pos: IVec3, state: u32, flags: u32) -> bool {
        self.list(pos, 1, state, flags);
        layer_at(world, pos) != Some(state) && store_layer(world, pos, state).is_some()
    }

    /// Send the viewers what is stored in `layer` at `pos` without writing it.
    pub fn list(&mut self, pos: IVec3, layer: u32, state: u32, flags: u32) {
        self.0.push(Entry {
            pos,
            layer,
            state,
            flags,
        });
    }

    /// The packets, by subchunk in the order of each one's first block.
    fn packets(&self, network: BlockNetworkIds) -> Vec<(IVec3, McpePacket)> {
        let mut index: HashMap<IVec3, usize> = HashMap::new();
        let mut subchunks: Vec<(IVec3, Vec<Entry>)> = Vec::new();
        for entry in &self.0 {
            let origin = (entry.pos >> 4) << 4;
            let at = *index.entry(origin).or_insert_with(|| {
                subchunks.push((origin, Vec::new()));
                subchunks.len() - 1
            });
            subchunks[at].1.push(*entry);
        }
        subchunks
            .into_iter()
            .map(|(origin, entries)| (origin, packet(origin, &entries, network)))
            .collect()
    }

    /// Send the blocks to the viewers of their chunks.
    pub fn send(self, world: &World) {
        let Some(chunks) = world.get_resource::<ChunkManager>() else {
            return;
        };
        for (origin, packet) in self.packets(super::types::block_network_ids(world)) {
            let (cx, cz) = world_to_chunk_coords(origin.x, origin.z);
            let viewers = chunks
                .get_by_coords(cx, cz)
                .and_then(|chunk| world.get::<ChunkViewers>(chunk));
            for viewer in viewers.into_iter().flat_map(ChunkViewers::iter) {
                if let Some(session) = world.get::<PlayerSession>(viewer) {
                    let _ = session.send(packet.clone());
                }
            }
        }
    }
}

fn packet(origin: IVec3, entries: &[Entry], network: BlockNetworkIds) -> McpePacket {
    let position = |pos: IVec3| BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    };
    if let [only] = entries {
        return McpePacket::from(UpdateBlockPacket {
            block_position: position(only.pos),
            block_runtime_id: network.to_wire(only.state),
            flags: only.flags,
            layer: only.layer,
        });
    }
    let layer = |layer: u32| {
        entries
            .iter()
            .filter(|entry| entry.layer == layer)
            .map(|entry| UpdateSubChunkNetworkBlockInfo {
                pos: position(entry.pos),
                runtime_id: network.to_wire(entry.state),
                update_flags: entry.flags,
                sync_message_entity_unique_id: NO_ACTOR,
                sync_message_message: 0,
            })
            .collect()
    };
    McpePacket::from(UpdateSubChunkBlocksPacket {
        sub_chunk_block_position: position(origin),
        blocks_changed: UpdateSubChunkBlocksChangedInfo {
            blocks_changed_standards: layer(0),
            blocks_changed_extras: layer(1),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::blocks::{AIR, STONE};
    use jolyne::valentine::McpePacketData;

    /// Blocks on both sides of a subchunk border go into a packet each, and
    /// a subchunk's only block into an `UpdateBlock`.
    #[test]
    fn blocks_are_grouped_by_subchunk() {
        let mut batch = BlockBatch::default();
        batch.list(IVec3::new(-1, 15, 0), 0, *STONE, WRITTEN);
        batch.list(IVec3::new(0, 15, 0), 0, *STONE, WRITTEN);
        batch.list(IVec3::new(-1, 14, 0), 0, *AIR, CLEARED);
        let packets = batch.packets(BlockNetworkIds::Sequential);
        let sent: Vec<_> = packets
            .into_iter()
            .map(|(origin, packet)| match packet.data {
                McpePacketData::UpdateBlockPacket(p) => {
                    (origin, vec![(p.block_position.x, p.flags)])
                }
                McpePacketData::UpdateSubChunkBlocksPacket(p) => (
                    origin,
                    p.blocks_changed
                        .blocks_changed_standards
                        .iter()
                        .map(|b| (b.pos.x, b.update_flags))
                        .collect(),
                ),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            sent,
            [
                (IVec3::new(-16, 0, 0), vec![(-1, WRITTEN), (-1, CLEARED)]),
                (IVec3::new(0, 0, 0), vec![(0, WRITTEN)]),
            ]
        );
    }
}
