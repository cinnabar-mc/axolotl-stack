//! What can wait leaves room in a player's outbound queue for what cannot.

use std::collections::BTreeSet;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::types::BlockPos;
use jolyne::valentine::{
    BlockActorDataPacket, ChunkRadiusUpdatedPacket, DisconnectPacket, McpePacket, McpePacketData,
    UpdateBlockPacket,
};
use unastar::entity::components::{Player, PlayerSession};
use unastar::network::outbound::{DEFERRABLE_PACKETS, PACKETS, Receiver, channel};
use unastar::server::broadcast::send_owed_blocks;
use unastar::server::game::types::ServerConfigResource;
use unastar::world::block_entity::BlockEntity;
use unastar::world::ecs::{
    ChunkData, ChunkLoadConfig, ChunkLoader, ChunkManager, ChunkNetCache, ChunkPosition,
    ChunkViewers, ColumnLoads, EncodedColumn, LastPublisherState, StreamStats,
    systems::stream_chunks,
};
use unastar::world::{Chunk, WorldConfig};

fn filler() -> McpePacket {
    ChunkRadiusUpdatedPacket { chunk_radius: 1 }.into()
}

struct Stage {
    world: World,
    player: Entity,
    rx: Receiver,
}

impl Stage {
    /// A player with the queue a server gives it.
    fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
        world.insert_resource(ServerConfigResource(Default::default()));
        let (tx, rx) = channel(PACKETS);
        let session = PlayerSession::new(1, String::new(), None, None, tx);
        let player = world.spawn((Player, session)).id();
        Self { world, player, rx }
    }

    fn session(&self) -> &PlayerSession {
        self.world.get(self.player).unwrap()
    }

    fn waiting(&self) -> usize {
        PACKETS - self.session().outbound_tx.capacity()
    }

    /// Queues packets of somebody else until `packets` wait.
    fn fill(&self, packets: usize) {
        while self.waiting() < packets {
            assert!(self.session().send(filler()));
        }
    }

    /// What was queued besides [`Self::fill`]'s.
    fn drain(&mut self) -> Vec<McpePacketData> {
        std::iter::from_fn(|| Some(self.rx.try_recv().ok()?.data))
            .filter(|packet| !matches!(packet, McpePacketData::ChunkRadiusUpdatedPacket(_)))
            .collect()
    }

    /// A disconnect and an inventory's worth of packets still go out.
    fn takes_what_cannot_wait(&self) {
        assert!(self.session().send(DisconnectPacket::default().into()));
        for _ in 0..1_000 {
            assert!(self.session().send(filler()));
        }
        assert_eq!(self.session().packets_dropped(), 0);
    }
}

/// Thousands of blocks and their actors that a full queue kept back go out over several
/// ticks, each once, and never take the room of what cannot wait.
#[test]
fn a_backlog_of_blocks_leaves_room_for_what_cannot_wait() {
    const SIDE: i32 = 8;
    let mut stage = Stage::new();
    let mut signs = BTreeSet::new();
    stage.fill(PACKETS);
    for (cx, cz) in (0..SIDE).flat_map(|cx| (0..SIDE).map(move |cz| (cx, cz))) {
        let mut chunk = Chunk::new(cx, cz);
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (cx * 16 + x, cz * 16 + z))) {
            let sign = BlockEntity::generated([x, 5, z], "Sign", &[], None, None);
            let block_position = BlockPos { x, y: 5, z };
            let block = UpdateBlockPacket {
                block_position: block_position.clone(),
                ..Default::default()
            };
            let actor = BlockActorDataPacket {
                block_position,
                actor_data_tags: sign.network_nbt().clone(),
            };
            assert!(!stage.session().send(block.into()));
            assert!(!stage.session().send(actor.into()));
            assert!(chunk.set_block_entity(sign));
            signs.insert([x, 5, z]);
        }
        let mut viewers = ChunkViewers::default();
        viewers.insert(stage.player);
        let chunk = stage.world.spawn((ChunkData::new(chunk), viewers)).id();
        let mut chunks = stage.world.resource_mut::<ChunkManager>();
        chunks.insert(ChunkPosition::new(cx, cz), chunk);
    }
    stage.drain();

    stage.fill(DEFERRABLE_PACKETS - 1);
    stage.world.run_system_cached(send_owed_blocks).unwrap();
    assert_eq!(stage.waiting(), DEFERRABLE_PACKETS);
    stage.takes_what_cannot_wait();

    let (mut blocks, mut told) = (0, Vec::new());
    for _ in 0..signs.len() / DEFERRABLE_PACKETS + 2 {
        for packet in stage.drain() {
            match packet {
                McpePacketData::UpdateSubChunkBlocksPacket(update) => {
                    blocks += update.blocks_changed.blocks_changed_standards.len();
                }
                McpePacketData::BlockActorDataPacket(actor) => {
                    let at = actor.block_position;
                    told.push([at.x, at.y, at.z]);
                }
                _ => {}
            }
        }
        stage.world.run_system_cached(send_owed_blocks).unwrap();
        assert!(stage.waiting() <= DEFERRABLE_PACKETS);
    }
    assert_eq!(stage.waiting(), 0, "nothing is owed any more");
    assert_eq!(
        (blocks, told.len()),
        (signs.len(), signs.len()),
        "each once"
    );
    assert_eq!(told.into_iter().collect::<BTreeSet<_>>(), signs);
}

/// Columns stop where what can wait does, and the rest of the view follows once the queue
/// has room.
#[test]
fn columns_leave_room_for_what_cannot_wait() {
    let mut stage = Stage::new();
    let config = ChunkLoadConfig::default();
    let loader = ChunkLoader::new_at(4, (0, 0));
    let view = loader.queue_len();
    assert!(view > 2);
    // All coordinates share one column.
    let data = ChunkData::new(Chunk::new(0, 0));
    let encoded = EncodedColumn::encode(&data.inner, config.block_network_ids);
    let cache = ChunkNetCache::new(Arc::new(encoded));
    let chunk = stage.world.spawn((data, cache)).id();
    let mut chunks = stage.world.resource_mut::<ChunkManager>();
    for &(x, z) in loader.queue() {
        chunks.insert(ChunkPosition::new(x, z), chunk);
    }
    stage.world.insert_resource(config);
    stage.world.init_resource::<ColumnLoads>();
    stage.world.init_resource::<StreamStats>();
    let publisher = LastPublisherState {
        radius: 4 * 16,
        ..Default::default()
    };
    stage
        .world
        .entity_mut(stage.player)
        .insert((loader, publisher));

    stage.fill(DEFERRABLE_PACKETS - 1);
    stage.world.run_system_cached(stream_chunks).unwrap();
    assert_eq!(stage.waiting(), DEFERRABLE_PACKETS);
    let loaded = |stage: &Stage| {
        let loader = stage.world.get::<ChunkLoader>(stage.player).unwrap();
        loader.loaded_count()
    };
    assert_eq!(loaded(&stage), 1);
    stage.takes_what_cannot_wait();

    let columns = |packets: Vec<McpePacketData>| {
        let columns = packets.iter();
        columns
            .filter(|packet| matches!(packet, McpePacketData::LevelChunkPacket(_)))
            .count()
    };
    let mut sent = columns(stage.drain());
    stage.world.run_system_cached(stream_chunks).unwrap();
    sent += columns(stage.drain());
    assert_eq!((sent, loaded(&stage)), (view, view));
}
