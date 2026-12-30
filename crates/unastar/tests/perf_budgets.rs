//! Count work on the calling thread and retained pack bytes across loader threads.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static BYTES: Cell<usize> = const { Cell::new(0) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Every request goes to System with the original pointer and layout.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.with(|n| n.set(n.get().wrapping_add(layout.size())));
        ALLOCATIONS.with(|n| n.set(n.get().wrapping_add(1)));
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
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

/// Binding a second install must release its parsing palette and feature documents.
#[test]
fn runtime_pack_retained_bytes() {
    use std::fs;
    use unastar::world::generator::bedrock::RuntimeBedrock;

    // Workers read pack files. Isolate their allocations from the other budget tests.
    if std::env::var_os("UNASTAR_PACK_BUDGET_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "runtime_pack_retained_bytes", "--nocapture"])
            .env("UNASTAR_PACK_BUDGET_CHILD", "1")
            .env("RAYON_NUM_THREADS", "1")
            .output()
            .unwrap();
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        return;
    }
    let pack = || {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("definitions");
        fs::create_dir_all(root.join("biomes")).unwrap();
        fs::write(
            root.join("biomes/plains.json"),
            serde_json::json!({"minecraft:biome":{
                "description":{"identifier":"minecraft:plains"},
                "components":{
                    "minecraft:tags":{"tags":["overworld"]},
                    "minecraft:climate":{"temperature":0.25,"downfall":0.4}
                }
            }})
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(root.join("features")).unwrap();
        fs::write(
            root.join("features/block.json"),
            serde_json::json!({"minecraft:single_block_feature":{
                "description":{"identifier":"test:block"},
                "places_block":"minecraft:gold_block",
                "extra":"x".repeat(256 * 1024)
            }})
            .to_string(),
        )
        .unwrap();
        dir
    };
    let warm = pack();
    RuntimeBedrock::load(7, warm.path()).unwrap();
    let dir = pack();
    let before = LIVE_BYTES.load(Ordering::Relaxed);
    let runtime = RuntimeBedrock::load(7, dir.path()).unwrap();
    let retained = LIVE_BYTES.load(Ordering::Relaxed).saturating_sub(before);
    eprintln!("retained {retained} bytes for a one-biome pack");
    assert!(
        (1..64 * 1024).contains(&retained),
        "{retained} bytes retained"
    );
    drop(runtime);
}

/// Disk keys keep their exact bytes and allocate only the returned buffer.
#[test]
fn leveldb_key_work_budget() {
    use unastar::storage;
    use unastar::world::ChunkPos;

    /// Count only the builder, excluding construction of the expected bytes.
    fn check(make: impl FnOnce() -> Vec<u8>, expected: &[u8]) {
        ALLOCATIONS.set(0);
        let key = std::hint::black_box(make());
        let allocations = ALLOCATIONS.get();
        assert_eq!(key, expected);
        assert_eq!(allocations, 1, "key {key:?}");
    }

    let pos = ChunkPos::new(-7, -259);
    for dim in [0_i32, 1, 2] {
        let mut index = [pos.x.to_le_bytes(), pos.z.to_le_bytes()].concat();
        if dim != 0 {
            index.extend_from_slice(&dim.to_le_bytes());
        }
        let prefix = index.as_slice();
        check(|| storage::chunk_prefix(pos, dim), prefix);
        for y in -4_i8..20 {
            check(
                || storage::subchunk_key(pos, dim, y),
                &[prefix, &[b'/', y as u8]].concat(),
            );
        }
        let tagged = |tag| [prefix, &[tag]].concat();
        check(|| storage::version_key(pos, dim), &tagged(b','));
        check(|| storage::biome_key(pos, dim), &tagged(b'+'));
        check(|| storage::finalisation_key(pos, dim), &tagged(b'6'));
        check(|| storage::block_entities_key(pos, dim), &tagged(b'1'));
        check(|| storage::bds_structures_key(pos, dim), &tagged(b'w'));
        for tag in [b'v', b'-', b'2'] {
            check(|| storage::chunk_key(pos, dim, &[tag]), &tagged(tag));
        }
        let named = |name: &[u8]| [name, prefix].concat();
        check(
            || storage::structures_key(pos, dim),
            &named(b"unastar_structures"),
        );
        check(|| storage::of_bds_key(pos, dim), &named(b"unastar_of_bds"));
        check(
            || storage::unshaped_key(pos, dim),
            &named(b"unastar_unshaped"),
        );
        check(|| storage::entity_ids_key(pos, dim), &named(b"digp"));

        ALLOCATIONS.set(0);
        let ticks = std::hint::black_box(storage::pending_ticks_keys(pos, dim));
        assert_eq!(ALLOCATIONS.get(), 2);
        assert_eq!(ticks, [b'3', b':'].map(tagged));
    }
    for id in 1_u32..=128 {
        let unique_id = -(1_i64 << 32) + i64::from(id);
        let expected = [1_u32.to_be_bytes(), id.to_be_bytes()].concat();
        check(
            || storage::entity_data_key(storage::actor_key(unique_id)),
            &[b"actorprefix", expected.as_slice()].concat(),
        );
    }
}
