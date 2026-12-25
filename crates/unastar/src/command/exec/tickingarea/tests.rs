//! Ticking areas on a running server with no player online: their chunks
//! load, tick, stay, unload and come back after a restart. The clock is one
//! BDS 1.26.51 was measured with
//! (`crates/unastar-data/data/measured/redstone/redstone_burnout.json`,
//! `clock [3, 3]`), and what goes on in an area is compared with
//! `measured/technical/areas.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bevy_ecs::prelude::With;

use super::*;
use crate::command::{CommandSource, execute};
use crate::dimension::{Dimension, within};
use crate::entity::components::transform::Position;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::spawn_item_drop;
use crate::entity::systems::BlockSource;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::containers;
use crate::server::game::{GameServer, ServerConfig};
use crate::storage::level::LevelFiles;
use crate::storage::{
    ChunkColumn, LevelDBWorldProvider, StorageError, StorageResult, WorldProvider,
};
use crate::world::ecs::streaming::{LoadState, MAX_STORAGE_READS};
use crate::world::ecs::{
    ChunkLoadConfig, ChunkManager, ChunkManagerWorldExt, ChunkStateFlags, ColumnLoads,
};
use crate::world::{ChunkPos, WorldConfig, level_data};

/// Ticks the test servers wait before they unload a chunk nobody needs.
const GRACE: u32 = 5;

/// An empty world, so nothing but the areas' own contents ticks.
fn config() -> ServerConfig {
    ServerConfig {
        world: WorldConfig::void_spawn_platform(1),
        chunk_unload_ticks: GRACE,
        ..ServerConfig::default()
    }
}

fn run_line(server: &mut GameServer, line: &str) -> CommandOutput {
    execute(server.ecs.world_mut(), CommandSource::server(), line)
}

fn console(server: &mut GameServer, line: &str) {
    let output = run_line(server, line);
    assert!(output.is_success(), "{line}: {output:?}");
}

fn ticks(server: &mut GameServer, count: u32) {
    for _ in 0..count {
        server.tick();
    }
}

/// Ticks until `done` (chunks load and save in the background).
fn tick_until(server: &mut GameServer, what: &str, done: impl Fn(&World) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(server.ecs.world()) {
        assert!(Instant::now() < deadline, "never happened: {what}");
        server.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn is_loaded(world: &World, (x, z): (i32, i32)) -> bool {
    world.resource::<ChunkManager>().contains_coords(x, z)
}

fn is_ticking(world: &World, (x, z): (i32, i32)) -> bool {
    world
        .resource::<ChunkManager>()
        .get_by_coords(x, z)
        .and_then(|chunk| world.get::<ChunkStateFlags>(chunk))
        .is_some_and(ChunkStateFlags::is_ticking)
}

/// The block at `pos`, `None` while its chunk is not loaded.
fn block_name(server: &GameServer, pos: IVec3) -> Option<&'static str> {
    let state = block_at(server.ecs.world(), (pos.x, pos.y, pos.z))?;
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .map(|entry| entry.string_id.as_str())
}

fn place(server: &mut GameServer, pos: IVec3, name: &str, states: &[(&str, StateValue)]) {
    let entry = BlockRegistry::vanilla().get_by_name(name).expect(name);
    let state = states
        .iter()
        .fold(entry.default_state_id, |state, (property, value)| {
            entry
                .with_state_value(state, property, *value)
                .expect(property)
        });
    set_block(server.ecs.world_mut(), pos, state, false);
}

fn mobs(server: &mut GameServer) -> usize {
    let world = server.ecs.world_mut();
    world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .count()
}

#[test]
fn an_area_loads_ticks_and_keeps_its_chunks_without_a_player() {
    let mut server = GameServer::with_config(config());
    console(&mut server, "tickingarea add 640 0 640 656 0 640 farm");
    tick_until(&mut server, "the area loads", |world| {
        is_loaded(world, (40, 40)) && is_loaded(world, (41, 40))
    });
    ticks(&mut server, 4 * GRACE);
    let world = server.ecs.world();
    for chunk in [(40, 40), (41, 40)] {
        assert!(is_loaded(world, chunk) && is_ticking(world, chunk));
    }
    assert_eq!(
        world.resource::<ChunkManager>().len(),
        2,
        "nothing else loads"
    );
}

/// The measured torch and repeater clock with its stone at `at`; returns its
/// torch.
fn build_clock(server: &mut GameServer, at: IVec3) -> IVec3 {
    for x in -1..=2 {
        for z in -1..=4 {
            place(server, at + IVec3::new(x, -1, z), "minecraft:stone", &[]);
        }
    }
    let facing = |to| ("minecraft:cardinal_direction", StateValue::Str(to));
    let delay = |steps| ("repeater_delay", StateValue::Int(steps));
    let repeater = "minecraft:unpowered_repeater";
    let wire = "minecraft:redstone_wire";
    let torch = at + IVec3::X;
    place(server, at, "minecraft:stone", &[]);
    place(
        server,
        torch,
        "minecraft:redstone_torch",
        &[("torch_facing_direction", StateValue::Str("west"))],
    );
    for z in 1..=2 {
        let states = [facing("north"), delay(3)];
        place(server, at + IVec3::new(1, 0, z), repeater, &states);
    }
    for (x, z) in [(1, 3), (0, 3), (0, 2)] {
        place(server, at + IVec3::new(x, 0, z), wire, &[]);
    }
    ticks(server, 2);
    let closing = [facing("south"), delay(0)];
    place(server, at + IVec3::Z, repeater, &closing);
    torch
}

#[test]
fn a_repeater_clock_runs_in_an_area_and_stops_outside() {
    let mut server = GameServer::with_config(config());
    console(&mut server, "tickingarea add 640 0 640 655 0 655 farm");
    tick_until(&mut server, "the area loads", |world| {
        is_loaded(world, (40, 40))
    });
    let inside = build_clock(&mut server, IVec3::new(645, 64, 645));
    server
        .ecs
        .world_mut()
        .get_or_create_chunk(50, 50)
        .expect("no storage to fail");
    let outside = build_clock(&mut server, IVec3::new(805, 64, 805));
    ticks(&mut server, 2 * GRACE);
    assert_eq!(block_name(&server, outside), None, "its chunk unloaded");

    // On BDS the torch changes every 20 ticks.
    let mut torch = block_name(&server, inside);
    let mut changes = 0;
    for _ in 0..100 {
        server.tick();
        let now = block_name(&server, inside);
        changes += usize::from(now != torch);
        torch = now;
    }
    assert!(changes >= 4, "the clock stopped after {changes} changes");
    assert_eq!(block_name(&server, outside), None);
}

/// Bare farmland dries to dirt at its first random tick.
fn place_dry_farmland(server: &mut GameServer, pos: IVec3) {
    let dry = [("moisturized_amount", StateValue::Int(0))];
    place(server, pos, "minecraft:farmland", &dry);
}

/// As many random ticks a tick as a sub-chunk has blocks, so no block goes
/// 40 ticks without one (a chance of e^-40).
const FAST_RANDOM_TICKS: &str = "gamerule randomtickspeed 4096";

#[test]
fn blocks_get_random_ticks_in_an_area_and_not_beside_it() {
    let mut server = GameServer::with_config(config());
    // The chunk beside the area stays loaded for the whole test.
    server
        .ecs
        .world_mut()
        .resource_mut::<ChunkLoadConfig>()
        .unload_grace_ticks = 10_000;
    console(&mut server, "tickingarea add 640 0 640 655 0 655 farm");
    tick_until(&mut server, "the area loads", |world| {
        is_loaded(world, (40, 40))
    });
    server
        .ecs
        .world_mut()
        .get_or_create_chunk(41, 40)
        .expect("no storage to fail");
    let (inside, beside) = (IVec3::new(648, 64, 648), IVec3::new(664, 64, 648));
    place_dry_farmland(&mut server, inside);
    place_dry_farmland(&mut server, beside);
    console(&mut server, FAST_RANDOM_TICKS);
    ticks(&mut server, 40);
    assert_eq!(block_name(&server, inside), Some("minecraft:dirt"));
    assert_eq!(block_name(&server, beside), Some("minecraft:farmland"));
    assert!(!is_ticking(server.ecs.world(), (41, 40)));
}

#[test]
fn a_removed_area_lets_its_chunks_save_and_unload() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = GameServer::with_config(config());
    let provider = LevelDBWorldProvider::open(dir.path().join("db")).unwrap();
    server
        .ecs
        .world_mut()
        .resource_mut::<ChunkManager>()
        .set_provider(Arc::new(provider));
    console(&mut server, "tickingarea add 640 0 640 655 0 655 one");
    console(&mut server, "tickingarea add 640 0 640 671 0 655 both");
    let both = |world: &World| is_loaded(world, (40, 40)) && is_loaded(world, (41, 40));
    tick_until(&mut server, "the areas load", both);
    console(&mut server, "fill 644 63 644 652 63 652 stone");
    let block = IVec3::new(648, 63, 648);
    place(&mut server, block, "minecraft:diamond_block", &[]);

    console(&mut server, "tickingarea remove one");
    ticks(&mut server, 4 * GRACE);
    assert!(both(server.ecs.world()), "the other area still covers them");

    console(&mut server, "summon cow 648 64 648");
    assert_eq!(mobs(&mut server), 1);
    console(&mut server, "tickingarea remove both");
    tick_until(&mut server, "the chunks unload", |world| {
        world.resource::<ChunkManager>().is_empty() && world.resource::<ColumnLoads>().is_idle()
    });
    assert_eq!(mobs(&mut server), 0, "the cow left with its chunk");

    console(&mut server, "tickingarea add 640 0 640 655 0 655 again");
    tick_until(&mut server, "the area loads again", |world| {
        is_loaded(world, (40, 40))
    });
    server.tick();
    assert_eq!(
        block_name(&server, block),
        Some("minecraft:diamond_block"),
        "the edit was saved"
    );
    assert_eq!(mobs(&mut server), 1, "so was the cow");
}

/// A server on the world in `dir`, started as the runtime starts one.
async fn open_world(dir: &Path) -> GameServer {
    let provider = Arc::new(LevelDBWorldProvider::open(dir.join("db")).unwrap());
    let mut server = GameServer::with_config(config());
    let new_world = level_data::new_world(&config());
    level_data::open(LevelFiles::new(dir), provider.clone(), &new_world)
        .await
        .expect("level data opens")
        .apply(server.ecs.world_mut())
        .expect("level data applies");
    server
        .ecs
        .world_mut()
        .resource_mut::<ChunkManager>()
        .set_provider(provider);
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn areas_load_and_tick_again_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let farmland = IVec3::new(648, 64, 648);
    let loaded =
        |world: &World| is_loaded(world, (40, 40)) && world.resource::<ColumnLoads>().is_idle();
    {
        let mut server = open_world(dir.path()).await;
        console(&mut server, "gamerule randomtickspeed 0");
        console(&mut server, "tickingarea add 640 0 640 655 0 655 farm");
        tick_until(&mut server, "the area loads", loaded);
        place_dry_farmland(&mut server, farmland);
        let closed = server.save_and_close_storage().await;
        assert!(closed.is_clean(), "{closed:?}");
    }
    let mut server = open_world(dir.path()).await;
    tick_until(&mut server, "the saved area loads", loaded);
    assert_eq!(server.ecs.world().resource::<ChunkManager>().len(), 1);
    assert_eq!(block_name(&server, farmland), Some("minecraft:farmland"));
    console(&mut server, FAST_RANDOM_TICKS);
    ticks(&mut server, 40);
    assert_eq!(block_name(&server, farmland), Some("minecraft:dirt"));
}

/// Storage whose every read fails, counting the reads.
#[derive(Default)]
struct Unreadable {
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl WorldProvider for Unreadable {
    async fn load_column(&self, _: ChunkPos, _: i32) -> StorageResult<Option<ChunkColumn>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Err(StorageError::Database("unreadable column".into()))
    }

    async fn save_column(&self, _: ChunkPos, _: i32, _: &ChunkColumn) -> StorageResult<()> {
        panic!("a chunk that cannot be read must not be replaced")
    }

    async fn flush(&self) -> StorageResult<()> {
        Ok(())
    }

    async fn close(&self) -> StorageResult<()> {
        Ok(())
    }
}

/// Failed loads are forgotten every 200 ticks once nothing wants them; an
/// area goes on wanting its chunks, so it must not read them over and over:
/// only the three retries follow, the last one 280 ticks after the first read.
#[test]
fn a_chunk_that_cannot_be_read_is_asked_for_a_few_times() {
    let storage = Arc::new(Unreadable::default());
    let mut server = GameServer::with_config(config());
    server
        .ecs
        .world_mut()
        .resource_mut::<ChunkManager>()
        .set_provider(storage.clone());
    console(&mut server, "tickingarea add 640 0 640 655 0 655 farm");
    let failed =
        |world: &World| world.resource::<ColumnLoads>().state((40, 40)) == Some(LoadState::Failed);
    tick_until(&mut server, "the read fails", failed);
    let reads = || storage.reads.load(Ordering::SeqCst);
    tick_until(&mut server, "the retries", |_| reads() == 4);
    tick_until(&mut server, "the last one fails", failed);
    ticks(&mut server, 450);
    assert!(failed(server.ecs.world()));
    assert_eq!(reads(), 4);
}

#[test]
fn the_command_keeps_areas_within_the_limits() {
    let mut server = GameServer::with_config(config());
    for (line, key, params) in [
        (
            "tickingarea add 0 0 0 1600 0 0 big",
            "commands.tickingarea-add.chunkfailure",
            vec!["100"],
        ),
        (
            "tickingarea add circle 0 0 0 5 big",
            "commands.tickingarea-add.radiusfailure",
            vec!["4"],
        ),
        (
            "tickingarea add circle 0 0 0 -1 negative",
            "commands.generic.num.tooSmall",
            vec!["-1", "0"],
        ),
    ] {
        let params = params.into_iter().map(str::to_owned).collect();
        assert_eq!(
            run_line(&mut server, line),
            CommandOutput::failure(key, params),
            "{line}"
        );
    }
    for area in 0..10 {
        let x = area * 160;
        console(&mut server, &format!("tickingarea add {x} 0 0 {x} 0 0"));
    }
    assert_eq!(
        run_line(&mut server, "tickingarea add 5000 0 0 5000 0 0"),
        CommandOutput::failure("commands.tickingarea-add.failure", vec!["10".into()])
    );
    server.tick();
    let manager = server.ecs.world().resource::<ChunkManager>();
    assert_eq!(manager.area_chunks().len(), 10);
}

/// A world runs one dimension, and the command manages the areas of that one.
#[test]
fn areas_added_in_a_nether_or_end_world_load_there() {
    for dimension in [1, 2] {
        let mut config = config();
        config.world.dimension = dimension;
        let mut server = GameServer::with_config(config);
        console(&mut server, "tickingarea add 640 0 640 655 0 655 farm");
        let areas = server.ecs.world().resource::<TickingAreas>();
        assert_eq!(areas.areas()[0].to_stored().1.dimension, dimension);
        assert!(areas.named("farm", dimension).is_some());
        tick_until(&mut server, "the area loads", |world| {
            is_loaded(world, (40, 40)) && is_ticking(world, (40, 40))
        });
        console(&mut server, "tickingarea list");
        console(&mut server, "tickingarea preload farm true");
        console(&mut server, "tickingarea remove farm");
        server.tick();
        let manager = server.ecs.world().resource::<ChunkManager>();
        assert!(manager.area_chunks().is_empty(), "dimension {dimension}");
        assert_eq!(
            run_line(&mut server, "tickingarea list"),
            CommandOutput::failure("commands.tickingarea.noneExist.currentDimension", vec![])
        );
    }
}

/// The records of a world may hold anything; what loads stays bounded.
#[test]
fn saved_areas_beyond_the_limits_or_of_other_dimensions_load_nothing() {
    let area = |dimension: i32, circle: bool, side: i32| {
        let last = (side - 1) * 16;
        TickingArea::from_stored(
            "00000000-0000-0000-0000-000000000000",
            &StoredTickingArea {
                dimension,
                circle,
                min: (0, 0),
                max: (last, last),
                name: "saved".into(),
                preload: true,
            },
        )
    };
    let kept = |areas: Vec<TickingArea>, dimension: i32| {
        TickingAreas::from_stored(areas)
            .kept_chunks(dimension)
            .count()
    };
    assert_eq!(kept(vec![area(0, false, 10)], 0), 100);
    assert_eq!(kept(vec![area(0, false, 11)], 0), 0);
    assert_eq!(kept(vec![area(0, false, 100_000)], 0), 0);
    assert_eq!(kept(vec![area(0, true, 9)], 0), 49, "radius 4");
    assert_eq!(kept(vec![area(0, true, 11)], 0), 0, "radius 5");
    assert_eq!(kept(vec![area(1, false, 10)], 0), 0, "a nether area");
    assert_eq!(kept(vec![area(1, false, 10)], 1), 100);
    assert_eq!(kept(vec![area(0, false, 10); 30], 0), 1000, "ten areas");
}

#[test]
fn a_circle_covers_the_chunks_within_its_radius() {
    for (radius, chunks) in [(0, 1), (1, 5), (2, 13), (4, 49)] {
        let shape = Shape::circle(IVec3::new(-100, 0, 100), radius).unwrap();
        assert_eq!(shape.chunks().count(), chunks, "radius {radius}");
        assert!(shape.chunks().all(|chunk| shape.contains(chunk)));
    }
    // Far from every chunk, and too large to list: no overflow, no hang.
    let shape = Shape::circle(IVec3::ZERO, 4).unwrap();
    assert!(!shape.contains((i32::MAX >> 4, i32::MIN >> 4)));
    let endless = Shape::circle(IVec3::ZERO, i32::MAX).unwrap();
    assert_eq!(endless.chunks().next(), Some((-i32::MAX, 0)));
}

#[test]
fn large_areas_load_within_the_read_budget() {
    let mut server = GameServer::with_config(config());
    for x in [0, 1600, 3200] {
        let to = x + 159;
        let line = format!("tickingarea add {x} 0 0 {to} 0 159");
        console(&mut server, &line);
    }
    tick_until(&mut server, "300 chunks load", |world| {
        let reads = world.resource::<ColumnLoads>().reads_in_flight();
        assert!(reads <= MAX_STORAGE_READS, "{reads} reads at once");
        world.resource::<ChunkManager>().len() == 300
    });
}

/// `measured/technical/areas.json`: what BDS had going in an area of 3 by 3 chunks
/// with nobody there, by dimension and place, and when it was first seen.
#[derive(serde::Deserialize)]
struct Recorded {
    cases: BTreeMap<String, RecordedPlace>,
}

#[derive(serde::Deserialize)]
struct RecordedPlace {
    rows: Vec<(u32, String, serde_json::Value)>,
}

impl RecordedPlace {
    /// The kinds of work that went on. The command block came with a structure of
    /// the harness, `power` is the lamp's and `entities` a count.
    fn done(&self) -> BTreeSet<&str> {
        self.rows
            .iter()
            .filter(|(_, kind, value)| {
                value == &true && !matches!(kind.as_str(), "loaded" | "command" | "power")
            })
            .map(|(_, kind, _)| kind.as_str())
            .collect()
    }
}

/// One of each kind of work in a chunk, as the recording's scene has it.
struct Works {
    dimension: Dimension,
    /// The chunk's lowest corner; the works stand from 1 above it on.
    corner: IVec3,
    /// The item, the pig and the TNT.
    actors: [Entity; 3],
}

impl Works {
    fn run(
        server: &mut GameServer,
        dimension: Dimension,
        corner: IVec3,
        line: &str,
        at: &[[i32; 3]],
    ) {
        let line = at.iter().fold(line.to_owned(), |line, at| {
            let IVec3 { x, y, z } = corner + IVec3::from_array(*at);
            line.replacen("{}", &format!("{x} {y} {z}"), 1)
        });
        console(server, &format!("execute in {dimension} run {line}"));
    }

    fn build(server: &mut GameServer, dimension: Dimension, corner: IVec3) {
        for (line, at) in [
            ("fill {} {} stone", &[[0, 0, 0], [15, 0, 15]][..]),
            (
                r#"setblock {} unpowered_repeater ["minecraft:cardinal_direction"="west"]"#,
                &[[7, 1, 1]],
            ),
            ("setblock {} redstone_lamp", &[[8, 1, 1]]),
            (
                r#"setblock {} piston ["facing_direction"=1]"#,
                &[[12, 1, 1]],
            ),
            ("setblock {} stone", &[[12, 2, 1]]),
            ("setblock {} chest", &[[1, 1, 5]]),
            (r#"setblock {} hopper ["facing_direction"=0]"#, &[[1, 2, 5]]),
            ("setblock {} furnace", &[[4, 1, 5]]),
            ("fill {} {} glass", &[[6, 1, 4], [9, 1, 6]]),
            ("fill {} {} air", &[[7, 1, 5], [8, 1, 5]]),
            (
                r#"fill {} {} farmland ["moisturized_amount"=7]"#,
                &[[0, 1, 8], [15, 1, 9]],
            ),
        ] {
            Self::run(server, dimension, corner, line, at);
        }
    }

    fn start(server: &mut GameServer, dimension: Dimension, corner: IVec3) -> Self {
        for (line, at) in [
            ("setblock {} sand", &[[4, 5, 1]][..]),
            ("setblock {} redstone_block", &[[6, 1, 1]]),
            ("setblock {} redstone_block", &[[11, 1, 1]]),
            (
                "replaceitem block {} slot.container 0 stone 1",
                &[[1, 2, 5]],
            ),
            (
                "replaceitem block {} slot.container 0 raw_iron 1",
                &[[4, 1, 5]],
            ),
            ("replaceitem block {} slot.container 1 coal 1", &[[4, 1, 5]]),
            ("setblock {} water", &[[7, 1, 5]]),
            ("setblock {} glass", &[[7, 2, 5]]),
        ] {
            Self::run(server, dimension, corner, line, at);
        }
        let at = |x: i32, y: i32, z: i32| {
            (corner + IVec3::new(x, y, z)).as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
        };
        let actors = within(server.ecs.world_mut(), dimension, |world| {
            let mut mob =
                |name, feet| spawn_mob(world, name, feet, 0.0, SpawnCause::Spawned).unwrap();
            let pig = mob("minecraft:pig", at(8, 9, 12));
            let tnt = mob("minecraft:tnt", at(13, 1, 13));
            let item = spawn_item_drop(world, at(3, 9, 12), stack("minecraft:stone", 1), None);
            [item.unwrap(), pig, tnt]
        });
        Self {
            dimension,
            corner,
            actors: actors.expect("the server runs it"),
        }
    }

    /// The kinds of work seen by now, by the names of the recording.
    fn seen(&self, server: &mut GameServer) -> Vec<&'static str> {
        let corner = self.corner;
        let [item, pig, tnt] = self.actors;
        let seen = within(server.ecs.world_mut(), self.dimension, |world| {
            let chest = corner + IVec3::new(1, 1, 5);
            let chest = containers::command_container_slots(world, chest)
                .is_some_and(|slots| slots.iter().any(|slot| !slot.is_empty()));
            let state =
                |x: i32, y: i32, z: i32| world.block_at(corner + IVec3::new(x, y, z)).unwrap();
            let entry = |x: i32, y: i32, z: i32| {
                BlockRegistry::vanilla()
                    .get_by_runtime_id(state(x, y, z))
                    .unwrap()
            };
            let is = |x, y, z, name: &str| entry(x, y, z).string_id == format!("minecraft:{name}");
            let fell = |actor| {
                world
                    .get::<Position>(actor)
                    .is_some_and(|at| at.0.y < f64::from(corner.y + 8))
            };
            let dried = (0..16).any(|x| {
                let moisture = entry(x, 1, 8).state_value(state(x, 1, 8), "moisturized_amount");
                moisture != Some(StateValue::Int(7))
            });
            [
                ("sand", is(4, 5, 1, "air")),
                ("landed", is(4, 1, 1, "sand")),
                ("lamp", is(8, 1, 1, "lit_redstone_lamp")),
                ("piston", is(12, 3, 1, "stone")),
                ("hopper", chest),
                ("furnace", is(4, 1, 5, "lit_furnace")),
                (
                    "water",
                    is(8, 1, 5, "water") || is(8, 1, 5, "flowing_water"),
                ),
                ("random", dried),
                ("item", fell(item)),
                ("pig", fell(pig)),
                ("tnt", world.get_entity(tnt).is_err()),
            ]
        });
        let seen = seen.expect("the server runs it").into_iter();
        seen.filter(|(_, done)| *done)
            .map(|(kind, _)| kind)
            .collect()
    }
}

/// In an area without a player everything BDS had going on goes on, out to its
/// corners and in every dimension, and the chunks beside it are not even loaded. The
/// monsters and animals there stay, and at midnight no others come.
#[test]
fn everything_goes_on_in_an_area_like_on_bds() {
    let recorded: Recorded = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/areas.json"
    ))
    .expect("the recorded areas");
    for dimension in Dimension::ALL {
        let mut server = GameServer::with_config(config());
        for rule in [
            "gamerule randomtickspeed 200",
            "gamerule dodaylightcycle false",
            "time set midnight",
        ] {
            console(&mut server, rule);
        }
        let area = "tickingarea add 32 0 32 79 0 79 area true";
        console(&mut server, &format!("execute in {dimension} run {area}"));
        let loaded = |server: &mut GameServer, chunk| {
            let there = within(server.ecs.world_mut(), dimension, |world| {
                is_loaded(world, chunk) && is_ticking(world, chunk)
            });
            there == Some(true)
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while !(2..5).all(|x| (2..5).all(|z| loaded(&mut server, (x, z)))) {
            assert!(Instant::now() < deadline, "{dimension} never loads");
            server.tick();
            std::thread::sleep(Duration::from_millis(1));
        }
        let places = [("middle", [48, 48]), ("corner", [32, 32])];
        let corner = |[x, z]: [i32; 2]| IVec3::new(x, 40, z);
        for (_, at) in places {
            Works::build(&mut server, dimension, corner(at));
        }
        ticks(&mut server, 50);
        let works = places.map(|(_, at)| Works::start(&mut server, dimension, corner(at)));
        let mut seen = [BTreeSet::new(), BTreeSet::new()];
        for _ in 0..120 {
            server.tick();
            for (works, seen) in works.iter().zip(&mut seen) {
                seen.extend(works.seen(&mut server));
            }
        }
        for ((place, _), seen) in places.iter().zip(&seen) {
            let bds = recorded.cases[&format!("{dimension}_{place}")].done();
            assert_eq!(seen, &bds, "{dimension} {place}");
        }
        for (place, chunk) in [("outside1", (5, 3)), ("outside2", (6, 3))] {
            let bds = &recorded.cases[&format!("{dimension}_{place}")];
            assert!(bds.done().is_empty());
            let here = within(server.ecs.world_mut(), dimension, |world| {
                is_loaded(world, chunk)
            });
            assert_eq!(here, Some(false), "{dimension} {place}");
        }

        // Then six of each in a glass box in the middle.
        let count = |server: &mut GameServer| {
            let kinds = within(server.ecs.world_mut(), dimension, |world| {
                let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
                for kind in world.query::<&MobKind>().iter(world) {
                    *kinds.entry(kind.0.identifier.to_string()).or_default() += 1;
                }
                kinds
            });
            kinds.expect("the server runs it")
        };
        within(server.ecs.world_mut(), dimension, |world| {
            let mut mobs = world.query_filtered::<Entity, With<MobKind>>();
            for mob in mobs.iter(world).collect::<Vec<_>>() {
                world.despawn(mob);
            }
        });
        let glass = "fill 48 41 48 63 45 63 glass hollow";
        console(&mut server, &format!("execute in {dimension} run {glass}"));
        for i in 0..6 {
            for (mob, z) in [("zombie", 60), ("cow", 56)] {
                let line = format!("summon {mob} {} 42 {z}", 50 + 2 * i);
                console(&mut server, &format!("execute in {dimension} run {line}"));
            }
        }
        let before = count(&mut server);
        ticks(&mut server, 400);
        assert_eq!(
            count(&mut server),
            before,
            "{dimension}: who is there stays, and nobody comes"
        );
    }
}
