//! What a crowd in one place costs to tell each other's moves.
//!
//! Ignored by default; run in release:
//!
//! ```sh
//! cargo test -p unastar --release --lib crowd_bench -- --ignored --nocapture
//! ```
//!
//! Every tick each of `CROWD_PLAYERS` (500) players, all in sight of each other, moves
//! once, among `CROWD_MOBS` (0) cows. Reported per tick: the server's time, the packets
//! queued, the encodings and the time of putting them into every session's batch
//! (uncompressed, on one thread), and what a queue of the server's size had no room for
//! when no network task runs before the tick ends.

use std::time::{Duration, Instant};

use glam::{DVec3, IVec3};
use jolyne::FlushMode;
use jolyne::config::ConnectionOptions;
use jolyne::proto::conn::{Connection, Framing, Security};

use super::*;
use crate::entity::EntityRandom;
use crate::entity::components::PlayerSession;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::server::game::test_support::tick_until_loaded;
use crate::server::player_view::{RelayedMove, RelayedMoves};
use crate::server::{GameServer, PlayerSpawnData, ServerConfig};
use crate::world::WorldConfig;

const WARMUP_TICKS: usize = 60;
const TICKS: usize = 40;

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name).map_or(default, |value| value.parse().expect("a number"))
}

struct Crowd {
    server: GameServer,
    players: Vec<(bevy_ecs::entity::Entity, DVec3)>,
    queues: Vec<Receiver>,
    connections: Vec<Connection>,
}

impl Crowd {
    fn new(players: usize, mobs: usize, queue: usize) -> Self {
        let mut server = GameServer::with_config(ServerConfig {
            world: WorldConfig::void_spawn_platform(4),
            ..ServerConfig::default()
        });
        server
            .ecs
            .world_mut()
            .insert_resource(EntityRandom::seeded(1));
        let mut crowd = Self {
            server,
            players: Vec::new(),
            queues: Vec::new(),
            connections: Vec::new(),
        };
        let side = (players as f64).sqrt().ceil() as usize;
        for index in 0..players {
            let (outbound_tx, rx) = channel(queue);
            let session = index as u64 + 1;
            let at = |along: usize| along as f64 - side as f64 / 2.0 + 0.5;
            let position = DVec3::new(at(index % side), 17.62, at(index / side));
            let player = crowd
                .server
                .spawn_player(PlayerSpawnData {
                    session_id: session,
                    display_name: format!("Player{session}"),
                    xuid: None,
                    uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
                    runtime_id: session as i64,
                    position,
                    outbound_tx,
                    saved_data: None,
                    chunk_radius: 4,
                })
                .expect("valid player spawn");
            crowd.players.push((player, position));
            crowd.queues.push(rx);
            let options = ConnectionOptions {
                flush: FlushMode::Manual,
                ..ConnectionOptions::default()
            };
            let connection = Connection::new(Framing::Unprefixed, Security::Transport, options);
            crowd.connections.push(connection);
        }
        let along = |index: usize| (index % 32) as f64 * 2.0 - 31.5;
        let spots: Vec<DVec3> = (0..mobs)
            .map(|index| DVec3::new(along(index), 16.0, along(index / 32)))
            .collect();
        let ground: Vec<IVec3> = spots
            .iter()
            .map(|spot| spot.floor().as_ivec3() - IVec3::Y)
            .collect();
        tick_until_loaded(&mut crowd.server, &ground, GameServer::tick);
        for spot in spots {
            let world = crowd.server.ecs.world_mut();
            spawn_mob(world, "minecraft:cow", spot, 0.0, SpawnCause::Spawned).expect("a cow");
        }
        crowd
    }

    /// One tick in which everybody moved.
    fn tick(&mut self, number: u64) -> Duration {
        let mut moves = self.server.ecs.world_mut().resource_mut::<RelayedMoves>();
        moves
            .0
            .extend(self.players.iter().map(|(player, at)| RelayedMove {
                player: *player,
                position: *at + DVec3::X * (number % 10) as f64 * 0.05,
                pitch: 0.0,
                yaw: number as f32,
                head_yaw: number as f32,
                tick: number,
            }));
        let started = Instant::now();
        self.server.tick();
        started.elapsed()
    }

    /// Puts what is queued into the sessions' batches: packets, encodings, wire bytes.
    fn send(&mut self) -> [usize; 3] {
        let (mut packets, mut encodings, mut bytes) = (0, 0, 0);
        for (queue, connection) in self.queues.iter_mut().zip(&mut self.connections) {
            let now = Instant::now();
            while let Some(packet) = queue.try_next() {
                packets += 1;
                match &packet {
                    Outbound::Own(packet) => {
                        connection.queue_packet(packet, now).unwrap();
                        encodings += 1;
                    }
                    Outbound::Shared(packet) => {
                        encodings += usize::from(packet.0.frame.get().is_none());
                        connection.queue_raw(packet.frame().unwrap(), now).unwrap();
                    }
                }
            }
            connection.flush().unwrap();
            while let Some(batch) = connection.poll_transmit() {
                bytes += batch.payload.len();
            }
        }
        [packets, encodings, bytes]
    }

    fn dropped(&self) -> u32 {
        let world = self.server.ecs.world();
        let players = self.players.iter();
        players
            .map(|(player, _)| {
                world
                    .get::<PlayerSession>(*player)
                    .unwrap()
                    .packets_dropped()
            })
            .sum()
    }
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times[times.len() / 2]
}

#[test]
#[ignore = "benchmark: run in release with --ignored --nocapture"]
fn crowd_bench() {
    let (players, mobs) = (setting("CROWD_PLAYERS", 500), setting("CROWD_MOBS", 0));
    // Room for everything, then the server's own queue.
    for queue in [1 << 17, PACKETS] {
        let mut crowd = Crowd::new(players, mobs, queue);
        for tick in 0..WARMUP_TICKS {
            crowd.tick(tick as u64);
            crowd.send();
        }
        let before = crowd.dropped();
        let (mut ticks, mut sends, mut totals) = (Vec::new(), Vec::new(), [0; 3]);
        for tick in WARMUP_TICKS..WARMUP_TICKS + TICKS {
            ticks.push(crowd.tick(tick as u64));
            let started = Instant::now();
            let sent = crowd.send();
            sends.push(started.elapsed());
            for (total, sent) in totals.iter_mut().zip(sent) {
                *total += sent;
            }
        }
        let [packets, encodings, bytes] = totals.map(|total| total / TICKS);
        println!(
            "{players} players, {mobs} mobs, queue {queue}: tick {:?}, send {:?}, \
             {packets} packets, {encodings} encodings, {bytes} bytes, {} dropped per tick, \
             packet {} bytes",
            median(ticks),
            median(sends),
            (crowd.dropped() - before) as usize / TICKS,
            size_of::<McpePacket>(),
        );
    }
}
