//! [`run_network_loop`] against a jolyne client over an in-memory transport.

use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use jolyne::config::{BedrockListenerConfig, ClientConfig};
use jolyne::proto::raw::DEFAULT_MAX_PACKETS_PER_BATCH;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::transport::{Datagram, Framing, Transmit};
use jolyne::stream::{CLOSE_TIMEOUT, Client, Handshake, Transport};
use jolyne::valentine::types::{
    SubChunkPacketPayloadSubChunkPacketData, SubChunkPacketPayloadSubChunkPosOffset, SubChunkPos,
};
use jolyne::valentine::{
    AnimatePacket, BorrowedMcpePacketData, DisconnectPacket, LevelChunkPacket, McpePacketName,
    SubChunkPacket, SubChunkRequestPacket, SubClientLoginPacket, TextPacket,
};
use jolyne::{BedrockStream, WorldTemplate};
use p384::SecretKey;
use tokio::sync::{Notify, Semaphore, broadcast, mpsc};
use tokio::time::{sleep, timeout};

use super::inbound::{
    InboundBudget, SESSION_BURST_BYTES, SESSION_RESERVE_BYTES, connection_options, session_inbound,
};
use super::*;

const SESSION: SessionId = 1;
const TIMEOUT: Duration = Duration::from_secs(20);

/// Once armed, fire a tick as the next datagram arrives and stall its flush.
#[derive(Default)]
struct FlushStall {
    ticks: OnceLock<broadcast::Sender<()>>,
    blocked: Notify,
}

struct Memory {
    stall: Arc<FlushStall>,
    tx: mpsc::UnboundedSender<Transmit>,
    rx: mpsc::UnboundedReceiver<Transmit>,
}

#[derive(Debug, thiserror::Error)]
#[error("memory pipe closed")]
struct Closed;

impl Transport for Memory {
    type Error = Closed;
    const FRAMING: Framing = Framing::Unprefixed;
    const SECURITY: jolyne::proto::conn::Security = jolyne::proto::conn::Security::Transport;

    fn poll_send_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, message: Transmit) -> Result<(), Closed> {
        self.tx.send(message).map_err(|_| Closed)
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
        if self.stall.ticks.get().is_some() {
            self.stall.blocked.notify_one();
            return Poll::Pending;
        }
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
        if received.is_ready()
            && let Some(ticks) = self.stall.ticks.get()
        {
            ticks.send(()).unwrap();
        }
        received.map(|message| message.map(|message| Ok(Datagram::Contiguous(message.payload))))
    }

    fn peer_addr(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, 19132))
    }
}

/// A joined client and its session's network task.
struct Session {
    stall: Arc<FlushStall>,
    client: BedrockStream<Play, Client, Memory>,
    task: tokio::task::JoinHandle<()>,
    budget: SessionBudget,
    queues: InboundQueues,
    events: mpsc::Receiver<NetworkEvent>,
    outbound: outbound::Sender,
    ticks: broadcast::Sender<()>,
    traffic: Arc<Traffic>,
}

async fn session() -> Session {
    session_with_limit(DEFAULT_MAX_PACKETS_PER_BATCH).await
}

async fn session_with_limit(max_packets: usize) -> Session {
    let (client_tx, server_rx) = mpsc::unbounded_channel();
    let (server_tx, client_rx) = mpsc::unbounded_channel();
    let stall = Arc::new(FlushStall::default());
    let server_stall = stall.clone();
    let traffic = Arc::<Traffic>::default();
    let seen = traffic.clone();
    let server = tokio::spawn(async move {
        let io = Memory {
            stall: server_stall,
            tx: server_tx,
            rx: server_rx,
        };
        let mut connection = connection_options();
        connection.limits.max_packets = max_packets;
        connection.observer = Some(seen);
        let config = Arc::new(BedrockListenerConfig {
            online_mode: false,
            connection,
            ..Default::default()
        });
        let key = SecretKey::random(&mut rand::thread_rng());
        BedrockStream::<Handshake, ServerRole, _>::from_transport(io, config)
            .accept_join_sequence(&WorldTemplate::default(), &key)
            .await
            .map(|(play, _)| play)
    });
    let io = Memory {
        stall: Arc::default(),
        tx: client_tx,
        rx: client_rx,
    };
    let address = io.peer_addr();
    let mut config = ClientConfig::default();
    config.connection.max_packets_per_outbound_batch = max_packets;
    let (client, _) = BedrockStream::<Handshake, Client, _>::from_transport(io, config)
        .await
        .unwrap()
        .join(ClientHandshakeConfig::random(address, "Tester"))
        .await
        .unwrap();
    let mut server = server.await.unwrap().unwrap();
    server
        .set_flush_mode(jolyne::FlushMode::Manual)
        .await
        .unwrap();

    let budget = InboundBudget::default().session();
    let (inbound_tx, inbound_rx) = session_inbound();
    let mut queues = InboundQueues::default();
    queues.register(SESSION, inbound_rx);
    let (event_tx, events) = mpsc::channel(4);
    let (outbound, outbound_rx) = outbound::channel(4);
    let (ticks, tick_rx) = broadcast::channel(4);
    let task = tokio::spawn(run_network_loop(
        server,
        SESSION,
        event_tx,
        inbound_tx,
        budget.clone(),
        outbound_rx,
        tick_rx,
        Arc::new(Semaphore::new(1)).try_acquire_owned().ok(),
    ));
    Session {
        stall,
        client,
        task,
        budget,
        queues,
        events,
        outbound,
        ticks,
        traffic,
    }
}

impl Session {
    /// The reason and message the client is disconnected with.
    async fn disconnect(&mut self) -> (EnumsConnectionDisconnectFailReason, String) {
        let disconnected = async {
            loop {
                match self.client.recv_packet_raw().await {
                    Ok(_) => {}
                    Err(JolyneError::Disconnected(disconnect)) => {
                        return (disconnect.reason, disconnect.message.unwrap_or_default());
                    }
                    Err(error) => panic!("expected a Disconnect, got {error}"),
                }
            }
        };
        timeout(TIMEOUT, disconnected).await.expect("disconnected")
    }
}

/// Runs `test` on a thread with a large stack (the join needs it in debug builds).
fn on_big_stack<F, Fut>(test: F)
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()>,
{
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(test());
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A request naming `entries` sub-chunks, three bytes each, told apart by `x`.
fn view_request(x: i32, entries: usize) -> McpePacket {
    SubChunkRequestPacket {
        center_pos: SubChunkPos {
            subchunk_position_x: x,
            ..Default::default()
        },
        sub_chunk_position_offset_list: vec![
            SubChunkPacketPayloadSubChunkPosOffset::default();
            entries
        ],
        ..Default::default()
    }
    .into()
}

/// The tick loop stands still while a client sends large packets: the session stops
/// reading at its limit, still sends to its client, and stays connected. When the ticks
/// come back every packet arrives, in order.
#[test]
fn a_stalled_tick_stops_reads_and_keeps_the_connection() {
    on_big_stack(|| async {
        const REQUESTS: i32 = 8;
        // 600 KB on the wire, so three of them fill the session's burst.
        const ENTRIES: usize = 200_000;
        let mut session = session().await;
        for x in 0..REQUESTS {
            session
                .client
                .send_packet(view_request(x, ENTRIES))
                .await
                .unwrap();
        }
        let full = 3 * ENTRIES * 3 * 48;
        timeout(TIMEOUT, async {
            while session.budget.held() < full {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the session reads up to its limit");
        sleep(Duration::from_millis(100)).await;
        assert!(session.budget.held() <= SESSION_RESERVE_BYTES + SESSION_BURST_BYTES);
        assert!(!session.task.is_finished());
        assert!(session.events.try_recv().is_err(), "nobody left");

        session
            .outbound
            .send(McpePacket::from(TextPacket::default()).into())
            .await
            .unwrap();
        // Until the loop has taken the packet, a tick finds nothing to flush.
        timeout(TIMEOUT, async {
            loop {
                sleep(Duration::from_millis(5)).await;
                session.ticks.send(()).unwrap();
                let received = timeout(Duration::from_millis(50), session.client.recv_packet_raw());
                if let Ok(packet) = received.await
                    && packet.unwrap().is(McpePacketName::TextPacket)
                {
                    break;
                }
            }
        })
        .await
        .expect("the client is still sent packets");

        let mut arrived = Vec::new();
        timeout(TIMEOUT, async {
            while arrived.len() < REQUESTS as usize {
                session.queues.drain_tick(|_, (_, packet)| {
                    if let BorrowedMcpePacketData::SubChunkRequestPacket(request) = &packet.data {
                        assert_eq!(request.sub_chunk_position_offset_list.len(), ENTRIES);
                        arrived.push(request.center_pos.subchunk_position_x);
                    }
                });
                session.queues.release_routed();
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("every request arrives");
        assert_eq!(arrived, (0..REQUESTS).collect::<Vec<_>>());

        // The client leaves: nothing stays charged.
        drop(session.client);
        let left = timeout(TIMEOUT, session.events.recv()).await.unwrap();
        assert!(matches!(
            left,
            Some(NetworkEvent::Disconnected {
                session_id: SESSION,
                place: Some(_)
            })
        ));
        session.queues.close(SESSION);
        session.queues.release_routed();
        assert_eq!(session.budget.held(), 0);
    });
}

/// A connection task that panics still reports the end of its session, also when the
/// tick loop is behind and its queue full.
#[test]
fn a_connection_task_that_panics_still_says_goodbye() {
    on_big_stack(|| async {
        let (event_tx, mut events) = mpsc::channel(1);
        for full in [false, true] {
            if full {
                let other = NetworkEvent::Disconnected {
                    session_id: SESSION + 1,
                    place: None,
                };
                event_tx.send(other).await.unwrap();
            }
            let place = Arc::new(Semaphore::new(1)).try_acquire_owned().ok();
            let goodbye = Goodbye::new(event_tx.clone(), SESSION, place);
            let task = tokio::spawn(async move {
                let _goodbye = goodbye;
                panic!("the task fails");
            });
            assert!(task.await.unwrap_err().is_panic());
            if full {
                events.recv().await.unwrap();
            }
            let left = timeout(TIMEOUT, events.recv()).await.unwrap();
            assert!(matches!(
                left,
                Some(NetworkEvent::Disconnected {
                    session_id: SESSION,
                    place: Some(_)
                })
            ));
        }
    });
}

/// A split-screen guest logs in over its host's connection, with a skin as large as the
/// host's own may be: the packet reaches the tick loop, and so does what follows it.
#[test]
fn a_guests_large_login_does_not_end_its_hosts_session() {
    on_big_stack(|| async {
        let mut session = session().await;
        let login = SubClientLoginPacket {
            sub_client_connection_request: vec![b'A'; 3_000_000].into(),
        };
        session.client.send_packet(login.into()).await.unwrap();
        let swing = AnimatePacket::default();
        session.client.send_packet(swing.into()).await.unwrap();

        let mut arrived = Vec::new();
        timeout(TIMEOUT, async {
            while arrived.len() < 2 {
                session.queues.drain_tick(|_, (_, packet)| {
                    arrived.push(match packet.data {
                        BorrowedMcpePacketData::SubClientLoginPacket(login) => {
                            login.sub_client_connection_request.len()
                        }
                        BorrowedMcpePacketData::AnimatePacket(_) => 0,
                        // What the client sent when it joined.
                        _ => return,
                    });
                });
                session.queues.release_routed();
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("both packets arrive");
        assert_eq!(arrived, [3_000_000, 0]);
        assert!(!session.task.is_finished(), "the host is still connected");
    });
}

/// Sample every tick until it routes a matching packet.
async fn assert_tick(session: &mut Session, expected: &[McpePacketName]) {
    timeout(TIMEOUT, async {
        loop {
            tokio::task::yield_now().await;
            let mut arrived = Vec::new();
            session.queues.drain_tick(|_, (_, packet)| {
                let id = packet.packet_id();
                if expected.contains(&id) {
                    arrived.push(id);
                }
            });
            session.queues.release_routed();
            assert!(
                !session.task.is_finished(),
                "a legal batch ended the session"
            );
            if !arrived.is_empty() {
                assert_eq!(arrived.len(), expected.len(), "unexpected batch boundary");
                assert_eq!(arrived, expected);
                break;
            }
        }
    })
    .await
    .expect("the batch reaches the tick loop");
}

async fn assert_atomic_batch(packets: Vec<McpePacket>) {
    let mut session = session().await;
    let before = session.client.metrics().batches_out;
    session.client.send_batch(&packets, true).await.unwrap();
    assert_eq!(session.client.metrics().batches_out, before + 1);
    let expected: Vec<_> = packets.iter().map(|p| p.header.id).collect();
    assert_tick(&mut session, &expected).await;
}

#[test]
fn a_full_wire_batch_reaches_one_tick() {
    on_big_stack(|| {
        assert_atomic_batch(vec![
            AnimatePacket::default().into();
            DEFAULT_MAX_PACKETS_PER_BATCH
        ])
    });
}

#[test]
fn a_stalled_flush_releases_shared_bytes_mid_batch() {
    on_big_stack(|| async {
        let mut session = session().await;
        tokio::task::yield_now().await;
        session.stall.ticks.set(session.ticks.clone()).unwrap();
        session
            .outbound
            .try_send(McpePacket::from(TextPacket::default()).into())
            .unwrap();
        let batch = [view_request(1, 40_000), view_request(2, 1)];
        session.client.send_batch(&batch, true).await.unwrap();
        timeout(TIMEOUT, session.stall.blocked.notified())
            .await
            .unwrap();
        assert!(session.budget.held() > SESSION_RESERVE_BYTES);
        assert_tick(&mut session, &[McpePacketName::SubChunkRequestPacket]).await;
        assert_eq!(session.budget.held(), 0);
        assert!(!session.task.is_finished());
    });
}

impl Session {
    /// Lets the session's task do all it can.
    async fn settle(&self) {
        for _ in 0..32 {
            tokio::task::yield_now().await;
        }
    }

    /// Queues `packets` for the client and lets the session's task take them.
    async fn queue(&self, packets: impl IntoIterator<Item = Outbound>) {
        for packet in packets {
            self.outbound.send(packet).await.unwrap();
        }
        self.settle().await;
    }

    /// How many packets the task has not taken.
    fn waiting(&self) -> usize {
        self.outbound.max_capacity() - self.outbound.capacity()
    }

    /// Queues a packet, and two more one by one while the task lets the queue fill: a chunk
    /// and the end of the connection.
    async fn end_while_gathering(&self) {
        tokio::time::pause();
        self.queue([own(TextPacket::default())]).await;
        assert_eq!(self.waiting(), 0);
        self.queue([own(LevelChunkPacket::default())]).await;
        self.queue([own(DisconnectPacket::default())]).await;
        assert_eq!(self.waiting(), 2, "they gather");
    }

    /// The last two packets the client gets before it is told that the connection ends.
    async fn before_the_end(&mut self) -> Vec<McpePacketName> {
        let mut arrived = Vec::new();
        loop {
            match self.client.recv_packet_raw().await {
                Ok(packet) => arrived.push(packet.name().unwrap()),
                Err(JolyneError::Disconnected(_)) => break,
                Err(error) => panic!("no Disconnect after {arrived:?}: {error}"),
            }
        }
        // What is left of the join comes first.
        arrived.split_off(arrived.len() - 2)
    }

    /// The task ends without waiting for the queue to fill, and the client has everything.
    async fn assert_ended_at_once(&mut self) {
        let stopped = tokio::time::Instant::now();
        self.settle().await;
        assert!(self.task.is_finished());
        assert_eq!(self.before_the_end().await, ENDED);
        assert_eq!(tokio::time::Instant::now(), stopped);
    }
}

const ENDED: [McpePacketName; 2] = [McpePacketName::TextPacket, McpePacketName::LevelChunkPacket];

/// No tick follows what ends the connection: it goes out once the queue was let fill.
#[test]
fn an_end_while_packets_gather_needs_no_tick() {
    on_big_stack(|| async {
        let mut session = session().await;
        session.end_while_gathering().await;
        tokio::time::advance(GATHER + Duration::from_millis(1)).await;
        session.settle().await;
        assert_eq!(session.waiting(), 0);
        assert_eq!(session.before_the_end().await, ENDED);
    });
}

/// The server stops while packets gather: what was queued still goes out, in order and at
/// once.
#[test]
fn ticks_that_end_while_packets_gather_lose_none() {
    on_big_stack(|| async {
        let mut session = session().await;
        session.end_while_gathering().await;
        session.ticks = broadcast::channel(1).0;
        session.assert_ended_at_once().await;
    });
}

/// As above, when the task learns it from its inbound queue: also while the client is silent.
#[test]
fn an_inbound_queue_that_closes_while_packets_gather_loses_none() {
    for silent in [true, false] {
        on_big_stack(move || async move {
            let mut session = session().await;
            session.end_while_gathering().await;
            session.queues = InboundQueues::default();
            if !silent {
                let packet = TextPacket::default().into();
                session.client.send_packet(packet).await.unwrap();
            }
            session.assert_ended_at_once().await;
        });
    }
}

/// A client that takes nothing holds the task of a stopped server only as long as any close,
/// also when what waits fills a batch.
#[test]
fn a_stalled_client_does_not_hold_a_stopped_server() {
    on_big_stack(|| async {
        let mut session = session().await;
        tokio::time::pause();
        session.queue([own(TextPacket::default())]).await;
        let chunk = LevelChunkPacket {
            serialized_chunk_data: vec![7; 300 * 1024].into(),
            ..Default::default()
        };
        session.queue([own(chunk)]).await;
        session.queue([own(DisconnectPacket::default())]).await;
        assert_eq!(session.waiting(), 2, "they gather");
        session.stall.ticks.set(broadcast::channel(1).0).unwrap();
        let stopped = tokio::time::Instant::now();
        session.ticks = broadcast::channel(1).0;
        let ended = timeout(2 * CLOSE_TIMEOUT, &mut session.task).await;
        ended.expect("the task gives up").unwrap();
        // Timers are a millisecond coarse.
        assert!(stopped.elapsed() <= CLOSE_TIMEOUT + Duration::from_millis(1));
        assert!(matches!(
            session.events.try_recv(),
            Ok(NetworkEvent::Disconnected { place: Some(_), .. })
        ));
    });
}

/// A tick takes everything there is, so nothing gathers after it: a packet that ends the
/// connection right then is taken at once.
#[test]
fn nothing_gathers_after_a_tick() {
    on_big_stack(|| async {
        let mut session = session().await;
        tokio::time::pause();
        session.queue([own(TextPacket::default())]).await;
        session.queue([own(LevelChunkPacket::default())]).await;
        assert_eq!(session.waiting(), 1);
        session.ticks.send(()).unwrap();
        session.settle().await;
        assert_eq!(session.waiting(), 0);
        session.queue([own(DisconnectPacket::default())]).await;
        assert_eq!(session.waiting(), 0);
        assert_eq!(session.before_the_end().await, ENDED);
    });
}

/// A tick queues the packets of a crowd one by one. The task takes the first and lets the
/// rest gather instead of waking for each, and needs no tick to take those too. A tick sends
/// all of them as one batch, in order.
#[test]
fn packets_queued_one_by_one_are_taken_together() {
    on_big_stack(|| async {
        let mut session = session().await;
        tokio::time::pause();
        let shared = outbound::SharedPacket::new(TextPacket::default());
        session.queue([Outbound::from(&shared)]).await;
        assert_eq!(session.waiting(), 0);
        session.queue([own(LevelChunkPacket::default())]).await;
        session.queue([Outbound::from(&shared)]).await;
        assert_eq!(session.waiting(), 2, "they gather");
        // Timers are a millisecond coarse.
        tokio::time::advance(GATHER + Duration::from_millis(1)).await;
        session.settle().await;
        assert_eq!(session.waiting(), 0);
        session.queue([own(AnimatePacket::default())]).await;
        assert_eq!(session.waiting(), 1);

        session.ticks.send(()).unwrap();
        session.settle().await;
        assert_eq!(session.waiting(), 0);
        // What is left of the join comes first.
        let mut arrived = Vec::new();
        while !arrived.ends_with(&[(Some(McpePacketName::AnimatePacket), true)]) {
            let packet = session.client.recv_packet_raw().await.unwrap();
            arrived.push((packet.name(), packet.batch_end()));
        }
        let sent = arrived.split_off(arrived.len() - 4);
        let batch = [
            (Some(McpePacketName::TextPacket), false),
            (Some(McpePacketName::LevelChunkPacket), false),
            (Some(McpePacketName::TextPacket), false),
            (Some(McpePacketName::AnimatePacket), true),
        ];
        assert_eq!(sent, batch);
        assert!(arrived.last().is_none_or(|(_, batch_end)| *batch_end));
    });
}

/// `packet` for one session.
fn own(packet: impl Into<McpePacket>) -> Outbound {
    packet.into().into()
}

/// A chunk and its bytes count together, when they go out and not before, also one that is
/// encoded once for several sessions.
#[test]
fn traffic_is_what_the_client_receives() {
    on_big_stack(|| async {
        let mut session = session().await;
        let join = session.traffic.take();
        assert!(join.wire_bytes > 0, "a join is traffic too");
        assert_eq!(join.chunks, 0);
        let shared = outbound::SharedPacket::new(LevelChunkPacket::default());
        let packets = [
            Outbound::from(&shared),
            own(LevelChunkPacket::default()),
            own(TextPacket::default()),
        ];
        session.queue(packets).await;
        assert_eq!(session.traffic.take(), Sent::default(), "nothing went out");
        session.ticks.send(()).unwrap();
        session.settle().await;
        let sent = session.traffic.take();
        assert_eq!(sent.chunks, 2);
        assert_eq!(session.traffic.take(), Sent::default());
        // What is left of the join comes first.
        let arrives = async {
            while session.client.recv_packet().await.unwrap().data.packet_id()
                != McpePacketName::TextPacket
            {}
        };
        timeout(TIMEOUT, arrives).await.expect("it arrives");
        let received = session.client.metrics().bytes_in;
        assert_eq!(join.wire_bytes + sent.wire_bytes, received);
    });
}

/// What a closing connection still sends counts, though no tick flushes it.
#[test]
fn traffic_has_what_is_sent_as_the_connection_closes() {
    on_big_stack(|| async {
        let mut session = session().await;
        let join = session.traffic.take();
        let farewell = DisconnectPacket::default();
        let packets = [own(LevelChunkPacket::default()), own(farewell)];
        session.queue(packets).await;
        session.disconnect().await;
        let sent = session.traffic.take();
        assert_eq!(sent.chunks, 1);
        let received = session.client.metrics().bytes_in;
        assert_eq!(join.wire_bytes + sent.wire_bytes, received);
    });
}

/// A batch the transport refuses reached nobody.
#[test]
fn traffic_has_nothing_the_transport_refused() {
    on_big_stack(|| async {
        let session = session().await;
        session.queue([own(LevelChunkPacket::default())]).await;
        session.traffic.take();
        session.ticks.send(()).unwrap();
        // The other end is gone before the tick is heard.
        drop(session.client);
        timeout(TIMEOUT, session.task).await.unwrap().unwrap();
        assert_eq!(session.traffic.take(), Sent::default());
    });
}

#[test]
fn a_custom_batch_larger_than_the_queue_makes_progress() {
    on_big_stack(|| async {
        let slots = inbound::INBOUND_PACKETS_PER_SESSION;
        let mut session = session_with_limit(slots + 1).await;
        let batch = vec![AnimatePacket::default().into(); slots + 1];
        let before = session.client.metrics().batches_out;
        session.client.send_batch(&batch, true).await.unwrap();
        assert_eq!(session.client.metrics().batches_out, before + 1);
        assert_tick(&mut session, &vec![McpePacketName::AnimatePacket; slots]).await;
        assert_tick(&mut session, &[McpePacketName::AnimatePacket]).await;
        assert_eq!(session.budget.held(), 0);
    });
}

#[test]
fn a_combat_batch_reaches_one_tick() {
    use jolyne::valentine::types::{
        EnumsItemUseOnActorInventoryTransactionActionType as Action,
        InventoryTransactionPacketTransaction as Transaction, ItemUseOnActorInventoryTransaction,
    };
    use jolyne::valentine::{
        InventoryTransactionPacket, ItemStackRequestPacket, MobEquipmentPacket,
        PlayerAuthInputPacket,
    };
    on_big_stack(|| async {
        let attack = ItemUseOnActorInventoryTransaction {
            action_type: Action::Attack,
            ..Default::default()
        };
        let group: [McpePacket; 4] = [
            MobEquipmentPacket::default().into(),
            InventoryTransactionPacket {
                transaction: Transaction::ItemUseOnActorInventoryTransaction(attack),
                ..Default::default()
            }
            .into(),
            ItemStackRequestPacket::default().into(),
            PlayerAuthInputPacket::default().into(),
        ];
        assert_atomic_batch(group.into_iter().cycle().take(200).collect()).await;
    });
}

#[test]
fn a_flood_of_packets_is_refused_with_a_reason() {
    on_big_stack(|| async {
        let mut session = session().await;
        let batch = vec![AnimatePacket::default().into(); DEFAULT_MAX_PACKETS_PER_BATCH];
        for _ in 0..3 {
            session.client.send_batch(&batch, true).await.unwrap();
        }
        // Backpressure can stop reads before the third batch reaches the flood gauge.
        timeout(TIMEOUT, async {
            while !session.task.is_finished() {
                session.queues.drain_tick(|_, _| {});
                session.queues.release_routed();
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the flood ends the session");
        assert_eq!(
            session.disconnect().await,
            (
                EnumsConnectionDisconnectFailReason::Kicked,
                "Too many packets.".to_owned()
            )
        );
    });
}

/// What no honest client sends: a server's packet too large to decode within the budget,
/// and a batch over the limit.
#[test]
fn packets_that_can_never_fit_are_refused_with_a_reason() {
    on_big_stack(|| async {
        let terrain = SubChunkPacket {
            sub_chunk_data: vec![SubChunkPacketPayloadSubChunkPacketData {
                serialized_sub_chunk: Some(vec![0; 1_200_000].into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        for (packet, message) in [
            (terrain.into(), "Packet too large."),
            // 3 MB: only a guest's login may be over 2 MiB. 4.5 MB: over a batch's limit.
            (view_request(0, 1_000_000), "Packet too large."),
            (view_request(0, 1_500_000), "Received an invalid packet."),
        ] {
            let mut session = session().await;
            session.client.send_packet(packet).await.unwrap();
            assert_eq!(
                session.disconnect().await,
                (
                    EnumsConnectionDisconnectFailReason::BadPacket,
                    message.to_owned()
                )
            );
            // The client hears of it before the server's task is done with the
            // packet.
            timeout(TIMEOUT, &mut session.task)
                .await
                .expect("the session's task ends")
                .unwrap();
            // What the client sent at the end of its join may still wait for a tick.
            drop(std::mem::take(&mut session.queues));
            assert_eq!(session.budget.held(), 0);
        }
    });
}
