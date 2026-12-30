//! Count allocations on the calling thread, excluding test harness activity.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::system::System as _;
use glam::DVec3;
use jolyne::stream::transport::SendQueueProbe;
use unastar::entity::components::{ActorViewers, Player, PlayerSession};
use unastar::entity::send_range::{Candidates, ViewerChanges};
use unastar::world::ecs::{
    ChunkData, ChunkLoadConfig, ChunkLoader, ChunkManager, ChunkNetCache, ChunkPosition,
    ColumnLoads, EncodedColumn, LastPublisherState, SendWindow, StreamStats,
    systems::stream_chunks,
};
use unastar::world::{Chunk, WorldConfig};

struct Counting;

thread_local! {
    static BYTES: Cell<usize> = const { Cell::new(0) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Every request goes to System with the original pointer and layout.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.with(|n| n.set(n.get().wrapping_add(layout.size())));
        ALLOCATIONS.with(|n| n.set(n.get().wrapping_add(1)));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// An unchanged multi-word viewer set must not allocate temporary or result lists.
#[test]
fn unchanged_viewers_work_budget() {
    let mut world = World::new();
    let players: Vec<_> = (0..193).map(|_| world.spawn_empty().id()).collect();
    let candidates = Candidates::new(players.iter().map(|&id| (id, DVec3::ZERO)));
    let desired = candidates.all();
    let mut viewers = ActorViewers::default();
    let initial = ViewerChanges::update(&mut viewers, desired, &candidates);
    assert_eq!(initial.fresh, players);
    viewers.viewers = initial.fresh;
    viewers.leaving.push(players[64]);
    ALLOCATIONS.set(0);
    for _ in 0..32 {
        let changes = ViewerChanges::update(&mut viewers, desired, &candidates);
        assert!(changes.fresh.is_empty() && changes.gone.is_empty() && changes.left.is_empty());
    }
    assert_eq!(ALLOCATIONS.get(), 0);
    assert_eq!(viewers.viewers, players);
    assert!(viewers.leaving.is_empty());
}

/// Who sees an actor is a lookup, whatever the number of players and actors, and a tick in
/// which nobody changes chunk allocates nothing.
#[test]
fn send_range_work_budget() {
    let mut world = World::new();
    let players: Vec<_> = (0..500)
        .map(|index| {
            let at = DVec3::new(
                f64::from(index % 25) * 8.0,
                64.0,
                f64::from(index / 25) * 8.0,
            );
            (world.spawn_empty().id(), at)
        })
        .collect();
    let mut candidates = Candidates::new(players.iter().copied());
    ALLOCATIONS.set(0);
    let mut seen = 0;
    for tick in 0..20 {
        // They walk within their chunks.
        let step = DVec3::X * f64::from(tick) * 0.1;
        candidates.update(players.iter().map(|&(player, at)| (player, at + step)));
        for actor in 0..1_000 {
            let at = DVec3::new(f64::from(actor % 200), 64.0, f64::from(actor / 5));
            let chosen = candidates.in_range_of(at, None);
            seen += usize::from(std::hint::black_box(&chosen).any());
        }
    }
    assert_eq!(ALLOCATIONS.get(), 0);
    assert!(seen > 0);
}

/// A full transport must never copy a large backlog, including on the cleanup tick.
#[test]
fn blocked_view_work_budget() {
    for cached in [false, true] {
        check_blocked_view(cached);
    }
}

fn check_blocked_view(cached: bool) {
    let mut world = World::new();
    let config = ChunkLoadConfig::default();
    let loader = ChunkLoader::new_at(64, (0, 0));
    let queued = loader.queue_len();
    let mut manager = ChunkManager::new(WorldConfig::void_spawn_platform(1));
    let data = ChunkData::new(Chunk::new(0, 0));
    let cache = if cached {
        let encoded = EncodedColumn::encode(&data.inner, config.block_network_ids);
        ChunkNetCache::new(Arc::new(encoded))
    } else {
        ChunkNetCache::default()
    };
    let chunk = world.spawn((data, cache)).id();
    for &(x, z) in loader.queue() {
        manager.insert(ChunkPosition::new(x, z), chunk);
    }
    world.insert_resource(manager);
    world.insert_resource(config);
    world.init_resource::<ColumnLoads>();
    world.init_resource::<StreamStats>();
    let (tx, _rx) = unastar::network::outbound::channel(1);
    let mut session = PlayerSession::new(1, String::new(), None, None, tx);
    session.set_send_queue(SendQueueProbe::new(|| SendWindow::BYTE_BUDGET));
    let player = world
        .spawn((
            Player,
            session,
            loader,
            LastPublisherState {
                radius: 64 * 16,
                ..Default::default()
            },
        ))
        .id();
    let mut stream = IntoSystem::into_system(stream_chunks);
    stream.initialize(&mut world);
    stream.run((), &mut world).unwrap();
    for _ in 0..200 {
        BYTES.set(0);
        stream.run((), &mut world).unwrap();
        let bytes = BYTES.get();
        assert!(bytes <= 4096, "{bytes} bytes for one blocked player");
    }
    assert_eq!(
        world.get::<ChunkLoader>(player).unwrap().queue_len(),
        queued
    );
}
/// Both heightmaps fit inline even when every row has data.
#[test]
fn subchunk_heightmap_work_budget() {
    let mut chunk = Chunk::new(0, 0);
    chunk.fill_layers(-64..-60, *unastar::world::chunk::blocks::STONE);
    let encoded = EncodedColumn::encode(&chunk, Default::default());
    ALLOCATIONS.set(0);
    let entry = encoded.subchunk_entry(-4, Default::default()).unwrap();
    assert!(entry.height_map_data.subchunk_height_map.is_some());
    assert!(entry.height_map_data.subchunk_render_height_map.is_some());
    assert_eq!(ALLOCATIONS.get(), 0);
}

/// Machines at rest cost a tick nothing worth counting: circuits that nothing happens to are
/// not looked at, and hoppers with nothing to move copy no slots.
#[test]
fn machines_at_rest_work_budget() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let _guard = runtime.enter();
    let mut server = unastar::GameServer::with_config(unastar::ServerConfig {
        world: WorldConfig {
            generator: unastar::world::WorldGenerator::SuperFlat,
            ..WorldConfig::default()
        },
        bench_seed: Some(1),
        ..Default::default()
    });
    let run = |server: &mut unastar::GameServer, line: &str| {
        let source = unastar::CommandSource::server();
        let output = unastar::command::execute(server.ecs.world_mut(), source, line);
        assert!(output.success_count > 0, "{line}: {:?}", output.messages);
    };
    let ticks = |server: &mut unastar::GameServer, count: usize| {
        ALLOCATIONS.set(0);
        for _ in 0..count {
            server.tick();
        }
        ALLOCATIONS.get() / count
    };
    run(&mut server, "gamerule domobspawning false");
    run(&mut server, "gamerule randomtickspeed 0");
    run(&mut server, "tickingarea add 0 0 0 31 0 31 machines true");
    ticks(&mut server, 60);
    let bare = ticks(&mut server, 40);

    // 256 empty hoppers over chests, and 32 lamps lit over dust.
    run(&mut server, "fill 0 -60 0 15 -60 15 chest");
    run(&mut server, "fill 0 -59 0 15 -59 15 hopper");
    for z in (16..32).step_by(4) {
        run(
            &mut server,
            &format!("fill 0 -60 {z} 15 -60 {z} redstone_wire"),
        );
        run(
            &mut server,
            &format!("fill 1 -60 {} 8 -60 {} redstone_lamp", z + 1, z + 1),
        );
        run(
            &mut server,
            &format!("setblock 0 -60 {} redstone_block", z + 1),
        );
    }
    ticks(&mut server, 60);
    let resting = ticks(&mut server, 40);
    assert!(
        resting <= bare + 64,
        "{resting} allocations a tick beside {bare} without the machines"
    );
}
