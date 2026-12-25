//! What a world per dimension costs. Ignored by default; run in release:
//!
//! ```sh
//! cargo test -p unastar --release --lib dimension::bench -- --ignored --nocapture --test-threads 1
//! ```
//!
//! `tick_bench` uses nothing a server without dimensions does not have, so it
//! also runs on an older commit: copy `measured_server` and it there.

use std::time::{Duration, Instant};

use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacket;
use tokio::sync::mpsc::Receiver;

use super::{Dimension, within};
use crate::command::{CommandSource, execute};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::server::game::test_support::tick_until_loaded;
use crate::server::{GameServer, PlayerSpawnData, ServerConfig};
use crate::world::WorldConfig;

const PLAYERS: usize = 100;
const MOBS: usize = 1_000;
const WARMUP_TICKS: usize = 200;
const TICKS: usize = 1_000;
/// Entering a dimension and coming back, at most (decision 0102).
const WITHIN_LIMIT: Duration = Duration::from_micros(50);

/// The place of the `index`th actor of a square with `side` actors a side.
fn spot(index: usize, side: usize, step: f64) -> DVec3 {
    let along = |index: usize| (index as f64 - side as f64 / 2.0) * step + 0.5;
    DVec3::new(along(index % side), 16.0, along(index / side))
}

/// 100 players and 1,000 cows on a platform of the Overworld.
fn measured_server() -> (GameServer, Vec<Receiver<McpePacket>>) {
    let mut server = GameServer::with_config(ServerConfig {
        world: WorldConfig::void_spawn_platform(8),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    world.insert_resource(EntityRandom::seeded(1));
    execute(
        world,
        CommandSource::server(),
        "gamerule domobspawning false",
    );
    let mut connections = Vec::new();
    for index in 0..PLAYERS {
        let (outbound_tx, rx) = tokio::sync::mpsc::channel(1 << 16);
        connections.push(rx);
        let session = index as u64 + 1;
        server
            .spawn_player(PlayerSpawnData {
                session_id: session,
                display_name: format!("Player{session}"),
                xuid: None,
                uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
                runtime_id: session as i64,
                position: spot(index, 10, 12.0) + DVec3::Y * PLAYER_EYE_HEIGHT,
                outbound_tx,
                saved_data: None,
                chunk_radius: 4,
            })
            .expect("valid player spawn");
    }
    let spots: Vec<DVec3> = (0..MOBS).map(|index| spot(index, 32, 5.0)).collect();
    let ground: Vec<IVec3> = spots
        .iter()
        .map(|spot| spot.floor().as_ivec3() - IVec3::Y)
        .collect();
    tick_until_loaded(&mut server, &ground, GameServer::tick);
    for spot in spots {
        let world = server.ecs.world_mut();
        spawn_mob(world, "minecraft:cow", spot, 0.0, SpawnCause::Spawned).expect("a cow");
    }
    (server, connections)
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times[times.len() / 2]
}

/// The median tick, the connections emptied in between.
fn tick_time(server: &mut GameServer, connections: &mut [Receiver<McpePacket>]) -> Duration {
    let mut times = Vec::with_capacity(TICKS);
    for tick in 0..WARMUP_TICKS + TICKS {
        let start = Instant::now();
        server.tick();
        if tick >= WARMUP_TICKS {
            times.push(start.elapsed());
        }
        for connection in connections.iter_mut() {
            while connection.try_recv().is_ok() {}
        }
    }
    median(times)
}

#[test]
#[ignore = "benchmark: run in release with --ignored --nocapture"]
fn tick_bench() {
    let (mut server, mut connections) = measured_server();
    let tick = tick_time(&mut server, &mut connections);
    println!("{PLAYERS} players, {MOBS} mobs: median tick {tick:?}");
}

#[test]
#[ignore = "benchmark: run in release with --ignored --nocapture"]
fn within_bench() {
    let (mut server, mut connections) = measured_server();
    for dimension in [Dimension::Nether, Dimension::TheEnd] {
        let start = Instant::now();
        within(server.ecs.world_mut(), dimension, |_| ()).expect("the server runs it");
        println!("first entering {dimension}: {:?}", start.elapsed());
    }
    let world = server.ecs.world_mut();
    let crossings = (0..10_000)
        .map(|_| {
            let start = Instant::now();
            within(world, Dimension::Nether, |_| ()).expect("the server runs it");
            start.elapsed()
        })
        .collect();
    let crossing = median(crossings);
    println!("entering and coming back: median {crossing:?}");
    let tick = tick_time(&mut server, &mut connections);
    println!("the two asleep: median tick {tick:?}");
    assert!(crossing <= WITHIN_LIMIT, "{crossing:?}");
}
