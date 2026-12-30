//! What a crowd in one place costs to tell each other's moves.
//!
//! Ignored by default; run in release:
//!
//! ```sh
//! cargo test -p unastar --release --lib crowd_bench -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Every tick each of `CROWD_PLAYERS` (500) players, all in sight of each other, moves
//! once, among `CROWD_MOBS` (0) cows. Reported per tick: the server's time, the packets
//! queued, the encodings and the time of putting them into every session's batch
//! (uncompressed, on one thread), and what a queue of the server's size had no room for
//! when no network task runs before the tick ends.
//!
//! `crowd_network_bench` has every session's network task run beside the tick, with
//! Snappy batches that go nowhere: the time of a tick, that until the last batch went out,
//! and how long the network threads worked and how often they went to sleep.

use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use glam::{DVec3, IVec3};
use jolyne::config::{BedrockListenerConfig, ClientConfig, ConnectionOptions};
use jolyne::proto::conn::{Connection, Framing, Security};
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::transport::{Datagram, Transmit};
use jolyne::stream::{Client, Handshake, Play, Server, Transport};
use jolyne::{BedrockStream, FlushMode, WorldTemplate};
use tokio::sync::{broadcast, mpsc};

use super::*;
use crate::entity::EntityRandom;
use crate::entity::components::PlayerSession;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::network::inbound::{InboundBudget, InboundQueues, connection_options, session_inbound};
use crate::network::run_network_loop;
use crate::server::game::test_support::tick_until_loaded;
use crate::server::player_view::{RelayedMove, RelayedMoves};
use crate::server::tick_log::median;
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

/// One end of a connection in memory. The batches of a `quiet` one are only counted.
struct Pipe {
    tx: mpsc::UnboundedSender<Transmit>,
    rx: mpsc::UnboundedReceiver<Transmit>,
    quiet: Arc<AtomicBool>,
    batches: Arc<AtomicUsize>,
}

#[derive(Debug, thiserror::Error)]
#[error("the pipe is closed")]
struct Closed;

impl Transport for Pipe {
    type Error = Closed;
    const FRAMING: Framing = Framing::Unprefixed;
    const SECURITY: Security = Security::Transport;

    fn poll_send_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, message: Transmit) -> Result<(), Closed> {
        if self.quiet.load(Ordering::Relaxed) {
            self.batches.fetch_add(1, Ordering::Release);
            return Ok(());
        }
        self.tx.send(message).map_err(|_| Closed)
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
        Poll::Ready(Ok(()))
    }

    fn poll_recv(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Datagram, Closed>>> {
        let received = self.rx.poll_recv(cx);
        received.map(|message| message.map(|message| Ok(Datagram::Contiguous(message.payload))))
    }

    fn peer_addr(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, 19132))
    }
}

/// A server's side of a joined connection, and the client that keeps it open.
async fn joined(
    quiet: Arc<AtomicBool>,
    batches: Arc<AtomicUsize>,
) -> (
    BedrockStream<Play, Server, Pipe>,
    BedrockStream<Play, Client, Pipe>,
) {
    let (to_server, from_client) = mpsc::unbounded_channel();
    let (to_client, from_server) = mpsc::unbounded_channel();
    let pipe = |tx, rx, quiet| Pipe {
        tx,
        rx,
        quiet,
        batches: batches.clone(),
    };
    let ours = pipe(to_client, from_client, quiet);
    let theirs = pipe(to_server, from_server, Arc::default());
    let config = Arc::new(BedrockListenerConfig {
        online_mode: false,
        connection: connection_options(),
        ..Default::default()
    });
    let server = tokio::spawn(async move {
        let key = p384::SecretKey::random(&mut rand::thread_rng());
        BedrockStream::<Handshake, Server, _>::from_transport(ours, config)
            .accept_join_sequence(&WorldTemplate::default(), &key)
            .await
            .unwrap()
            .0
    });
    let client = ClientHandshakeConfig::random(theirs.peer_addr(), "Bench");
    let (client, _) =
        BedrockStream::<Handshake, Client, _>::from_transport(theirs, ClientConfig::default())
            .await
            .unwrap()
            .join(client)
            .await
            .unwrap();
    let mut server = server.await.unwrap();
    server.set_flush_mode(FlushMode::Manual).await.unwrap();
    (server, client)
}

#[test]
#[ignore = "benchmark: run in release with --ignored --nocapture"]
fn crowd_network_bench() {
    let (players, mobs) = (setting("CROWD_PLAYERS", 500), setting("CROWD_MOBS", 0));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(setting("CROWD_THREADS", 8))
        .thread_stack_size(8 * 1024 * 1024)
        .enable_all()
        .build()
        .unwrap();
    let mut crowd = Crowd::new(players, mobs, PACKETS);
    let quiet = Arc::new(AtomicBool::new(false));
    // What each session sent.
    let mut batches: Vec<Arc<AtomicUsize>> = Vec::new();
    let (ticks, _) = broadcast::channel(16);
    let (event_tx, _events) = mpsc::channel(players);
    let mut inbound = InboundQueues::default();
    let budget = InboundBudget::default();
    let mut clients = Vec::new();
    for (index, queue) in crowd.queues.drain(..).enumerate() {
        let sent = Arc::<AtomicUsize>::default();
        let (server, client) = runtime.block_on(joined(quiet.clone(), sent.clone()));
        batches.push(sent);
        clients.push(client);
        let (inbound_tx, inbound_rx) = session_inbound();
        inbound.register(index as u64 + 1, inbound_rx);
        runtime.spawn(run_network_loop(
            server,
            index as u64 + 1,
            event_tx.clone(),
            inbound_tx,
            budget.session(),
            queue,
            ticks.subscribe(),
            None,
        ));
    }
    quiet.store(true, Ordering::Relaxed);
    let work = || {
        let metrics = runtime.metrics();
        (0..metrics.num_workers()).fold((Duration::ZERO, 0), |(busy, parks), worker| {
            (
                busy + metrics.worker_total_busy_duration(worker),
                parks + metrics.worker_park_count(worker),
            )
        })
    };
    let (mut times, mut sent, mut before) = (Vec::new(), Vec::new(), work());
    for tick in 0..WARMUP_TICKS + TICKS {
        if tick == WARMUP_TICKS {
            before = work();
            times.clear();
            sent.clear();
        }
        let started = Instant::now();
        times.push(crowd.tick(tick as u64));
        // After the tick: a batch that was full before its end is not the session's last.
        let mut waited_for: Vec<_> = batches
            .iter()
            .map(|sent| (sent, sent.load(Ordering::Acquire)))
            .collect();
        ticks.send(()).unwrap();
        loop {
            waited_for.retain(|(sent, before)| sent.load(Ordering::Acquire) == *before);
            if waited_for.is_empty() {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "a batch each");
            std::thread::sleep(Duration::from_micros(50));
        }
        sent.push(started.elapsed());
        // The rest of a server's 50 ms.
        std::thread::sleep(Duration::from_millis(50).saturating_sub(started.elapsed()));
    }
    let after = work();
    println!(
        "{players} players, {mobs} mobs: tick {:?}, sent after {:?}, network threads {:?} busy \
         and {} times asleep per tick, {} dropped",
        median(times),
        median(sent),
        (after.0 - before.0) / TICKS as u32,
        (after.1 - before.1) / TICKS as u64,
        crowd.dropped(),
    );
}
