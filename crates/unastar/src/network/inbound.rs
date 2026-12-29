//! Per-session inbound packet queues between network tasks and the tick loop, and the
//! memory a client can make the server hold on that path.
//!
//! Sessions take turns going first. Each routes whole batches until it reaches
//! [`PACKETS_PER_SESSION_PER_TICK`]. A stalled producer can publish a prefix
//! to free queue slots or decoded bytes.
//!
//! # Memory
//!
//! A packet count bounds no memory: one decompressed batch is megabytes, a decoded view
//! keeps the batch it came from alive, and a list of small entries grows when decoded. So
//! a network task takes room for a packet from its session's budget *before* it decodes
//! it ([`InboundGate::receive`]), and the packet keeps that room until the game tick that
//! applied it is over ([`InboundQueues::release_routed`]). One charge covers the decoding,
//! the queue and the tick's own queues. The charge is [`packet_cost`], the most memory a
//! packet of that size can decode to, not a measurement.
//!
//! A session without room stops reading. Its client's data then waits in RakNet, which
//! has byte limits of its own ([`raknet_config`]), and nobody is disconnected for a slow
//! server. A client is disconnected when it sends what no honest client does: packets far
//! faster than real time allows ([`Inbound::Flooding`]) or one that could never fit
//! ([`Inbound::TooLarge`]).
//!
//! All limits are ours, not measured from BDS, and they are all in this module. What one
//! connection can hold, and all of them together, is worked out in
//! `docs/decisions/0078-bound-inbound-memory-by-decoded-size.md`.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use jolyne::config::ConnectionOptions;
use jolyne::proto::batch::BatchLimits;
use jolyne::proto::raw::DEFAULT_MAX_PACKETS_PER_BATCH;
use jolyne::raw::RawPacket;
use jolyne::stream::{Play, Server as ServerRole, Transport};
use jolyne::valentine::types::SubChunkPacketPayloadSubChunkPacketData;
use jolyne::valentine::{BorrowedMcpePacket, McpePacketArgs, McpePacketName, StartGamePacket};
use jolyne::{BedrockStream, JolyneError};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_nethernet::NetherNetStreamConfig;
use tokio_raknet::transport::RaknetListenerConfig;
use valentine::bedrock::borrowed::BorrowedStr;
use valentine::bedrock::codec::BedrockString;

use super::SessionId;

/// The network task stops reading while this many packets wait for a tick.
pub const INBOUND_PACKETS_PER_SESSION: usize = 2_048;

/// Stop starting batches once a session has routed this many packets in a tick.
pub const PACKETS_PER_SESSION_PER_TICK: usize = 256;

// Every batch admitted by the default limits fits in an empty queue.
const _: () = assert!(INBOUND_PACKETS_PER_SESSION >= DEFAULT_MAX_PACKETS_PER_BATCH);

const MIB: usize = 1024 * 1024;

/// Received bytes one session may hold in RakNet: fragments, messages waiting for an
/// earlier one, and messages its network task has not read. The largest message RakNet
/// reassembles is about 732 KiB.
pub const RAKNET_SESSION_BYTES: usize = 2 * MIB;
/// The same for all sessions together, on every address the server listens at.
pub const RAKNET_TOTAL_BYTES: usize = 128 * MIB;

/// Largest decompressed batch, before the login is answered and after it. The largest one
/// holds a login: its images are in base64 twice, so a 512x512 skin with a cape, 100 KB of
/// geometry and eight animation frames takes 3.0 MB. A split-screen guest's
/// `SubClientLogin` is as large and arrives during the host's play.
///
/// The skin of the largest login is 9/16 of it, so it also fits in a packet: a skin a player
/// may join with is one it may change to.
pub const BATCH_BYTES: usize = 7 * MIB / 2;
/// Largest packet admitted, except `SubClientLogin`. The largest honest one is a skin
/// change (1 MiB of pixels at 512x512); asking for every sub-chunk at render distance 32
/// takes about 400 KiB.
pub const LARGEST_PACKET_BYTES: usize = 2 * MIB;
/// Packets and bytes of early packets kept during the join.
pub const DEFERRED_PACKETS: usize = 1024;
pub const DEFERRED_BYTES: usize = MIB;

/// Decoded bytes each session may hold even when other sessions fill the shared pool.
pub const SESSION_RESERVE_BYTES: usize = 4 * MIB;
/// Decoded bytes one session may hold beyond its reserve: one packet of the largest size,
/// so a session can always make progress. A packet that costs more is refused.
pub const SESSION_BURST_BYTES: usize = PACKET_BYTES + LARGEST_PACKET_BYTES * DECODED_BYTES_PER_BYTE;
/// Decoded bytes all sessions together may hold beyond their reserves.
pub const SHARED_BURST_BYTES: usize = 256 * MIB;

/// The most memory a packet takes when decoded, per byte on the wire.
///
/// Decoding only allocates for collections, and reserves exactly `count` entries after
/// checking that the packet has the bytes for them. In protocol 2193 no entry takes more
/// than 32 bytes of memory per byte it needs on the wire (an empty string: 1 byte, 32 in
/// memory), as a borrowed view or as the owned packet, except in [`SUB_CHUNK_BYTES_PER_BYTE`].
/// Each allocation adds up to 31 bytes of allocator overhead and needs at least two bytes on
/// the wire, and the packet's own bytes stay alive for its strings: 32 + 15.5, rounded up.
/// `tests/inbound_packet_cost.rs` measures it; check it again when the protocol changes.
const DECODED_BYTES_PER_BYTE: usize = 48;
/// The exception: a `SubChunk` entry is 856 bytes in memory and 10 on the wire. Only servers
/// send that packet.
const SUB_CHUNK_BYTES_PER_BYTE: usize = 96;
/// `SubClientLogin` is one byte string, nothing in it grows: the packet's bytes, and room for
/// the three copies that verifying a login takes (`jolyne::auth::authenticate_login`).
const SUB_CLIENT_LOGIN_BYTES_PER_BYTE: usize = 4;
/// What a packet takes whatever its size: the packet itself (`StartGame`, the largest, has
/// 1184 bytes) and its boxes.
const PACKET_BYTES: usize = 2048;

const _: () = {
    assert!(SESSION_BURST_BYTES <= SHARED_BURST_BYTES);
    // Semaphores count permits, one per byte, and hand them out by `u32`.
    assert!(SESSION_BURST_BYTES < u32::MAX as usize);
    assert!(SHARED_BURST_BYTES <= Semaphore::MAX_PERMITS);
    assert!(BATCH_BYTES / 16 * 9 <= LARGEST_PACKET_BYTES);
    // A guest's login is never refused for its size.
    assert!(PACKET_BYTES + BATCH_BYTES * SUB_CLIENT_LOGIN_BYTES_PER_BYTE <= SESSION_BURST_BYTES);
    // The sizes the charge is worked out from. A protocol update that breaks one of these
    // needs the whole list of collection entries checked again.
    assert!(size_of::<BorrowedStr>() <= 32 && size_of::<BedrockString>() <= 32);
    assert!(size_of::<SubChunkPacketPayloadSubChunkPacketData>() <= 860);
    assert!(
        size_of::<StartGamePacket>() + size_of::<BorrowedMcpePacket>() + size_of::<RawPacket>()
            <= PACKET_BYTES
    );
};

/// The most memory `packet` can take while it is decoded, queued and applied.
pub fn packet_cost(packet: &RawPacket) -> usize {
    let per_byte = match packet.name() {
        Some(McpePacketName::SubChunkPacket) => SUB_CHUNK_BYTES_PER_BYTE,
        Some(McpePacketName::SubClientLoginPacket) => SUB_CLIENT_LOGIN_BYTES_PER_BYTE,
        _ => DECODED_BYTES_PER_BYTE,
    };
    PACKET_BYTES + packet.inner_frame().len() * per_byte
}

/// jolyne's options for an accepted connection.
pub fn connection_options() -> ConnectionOptions {
    ConnectionOptions {
        limits: BatchLimits {
            max_decompressed: BATCH_BYTES,
            ..BatchLimits::default()
        },
        max_login_decompressed: BATCH_BYTES,
        max_deferred_packets: DEFERRED_PACKETS,
        max_deferred_bytes: DEFERRED_BYTES,
        ..ConnectionOptions::default()
    }
}

/// The options of each of the server's RakNet `listeners`, which share
/// [`RAKNET_TOTAL_BYTES`].
pub fn raknet_config(listeners: usize) -> RaknetListenerConfig {
    RaknetListenerConfig {
        max_inbound_bytes: RAKNET_SESSION_BYTES,
        max_total_inbound_bytes: (RAKNET_TOTAL_BYTES / listeners.max(1)).max(RAKNET_SESSION_BYTES),
        ..RaknetListenerConfig::default()
    }
}

/// The most a NetherNet message may be: what RakNet's largest is, rounded up.
const NETHERNET_MESSAGE_BYTES: usize = 768 * 1024;
/// NetherNet messages that wait for the network task. The rest waits in the connection's
/// receive window of 1 MiB, and with the client when that is full.
const NETHERNET_MESSAGES: usize = 2;

/// The options of a NetherNet connection. One holds up to 3.25 MiB of received bytes: a
/// message in parts, two that wait and the window.
pub fn nethernet_config() -> NetherNetStreamConfig {
    NetherNetStreamConfig {
        max_reassembly_size: NETHERNET_MESSAGE_BYTES,
        incoming_channel_capacity: NETHERNET_MESSAGES,
        ..NetherNetStreamConfig::default()
    }
}

/// One decoded client packet waiting to be routed.
pub type InboundPacket = (McpePacketArgs, Box<BorrowedMcpePacket>);

/// The network task is the only writer of the unfinished tail. The tick can
/// consume only the published prefix, even if it runs in the middle of a send.
#[derive(Debug, Default)]
struct Progress {
    partial: AtomicUsize,
    ready: AtomicUsize,
}

impl Progress {
    /// Publishes the unfinished tail plus the packet that ended it, if any.
    fn publish(&self, last: usize) {
        let packets = self.partial.swap(0, Ordering::Relaxed) + last;
        self.ready.fetch_add(packets, Ordering::Release);
    }
}

#[derive(Debug)]
struct Admitted<T> {
    packet: T,
    charge: Charge,
    batch_end: bool,
}

/// The network task's end of one session's inbound queue.
#[derive(Debug, Clone)]
pub struct InboundSender<T = InboundPacket> {
    tx: mpsc::Sender<Admitted<T>>,
    progress: Arc<Progress>,
}

/// The tick loop's end of one session's inbound queue.
#[derive(Debug)]
pub struct InboundReceiver<T = InboundPacket> {
    rx: mpsc::Receiver<Admitted<T>>,
    progress: Arc<Progress>,
}

/// Creates a bounded queue shared by one network task and the tick loop.
pub fn session_inbound<T>() -> (InboundSender<T>, InboundReceiver<T>) {
    let (tx, rx) = mpsc::channel(INBOUND_PACKETS_PER_SESSION);
    let progress = Arc::new(Progress::default());
    (
        InboundSender {
            tx,
            progress: progress.clone(),
        },
        InboundReceiver { rx, progress },
    )
}

/// Decoded bytes all sessions may hold. One per server.
#[derive(Debug, Clone)]
pub struct InboundBudget {
    shared: Arc<Semaphore>,
}

impl Default for InboundBudget {
    fn default() -> Self {
        Self {
            shared: Arc::new(Semaphore::new(SHARED_BURST_BYTES)),
        }
    }
}

impl InboundBudget {
    /// The budget of a new session.
    pub fn session(&self) -> SessionBudget {
        SessionBudget {
            reserve: Arc::new(Semaphore::new(SESSION_RESERVE_BYTES)),
            burst: Arc::new(Semaphore::new(SESSION_BURST_BYTES)),
            shared: self.shared.clone(),
        }
    }
}

/// Decoded bytes one session may hold: its own reserve, then a capped part of what all
/// sessions share. The reserve is what keeps other players' packets flowing while some
/// clients hold everything that is shared.
#[derive(Debug, Clone)]
pub struct SessionBudget {
    reserve: Arc<Semaphore>,
    burst: Arc<Semaphore>,
    shared: Arc<Semaphore>,
}

impl SessionBudget {
    /// A cooperative scheduler yield alone must never break a batch.
    fn try_charge(&self, bytes: usize) -> Option<Charge> {
        let bytes = u32::try_from(bytes).ok()?;
        if let Ok(own) = self.reserve.clone().try_acquire_many_owned(bytes) {
            return Some(Charge {
                _own: own,
                _shared: None,
            });
        }
        Some(Charge {
            _own: self.burst.clone().try_acquire_many_owned(bytes).ok()?,
            _shared: Some(self.shared.clone().try_acquire_many_owned(bytes).ok()?),
        })
    }

    /// Waits for room for `bytes`, which must not be over [`SESSION_BURST_BYTES`].
    async fn charge(self, bytes: usize) -> Charge {
        let Self {
            reserve,
            burst,
            shared,
        } = self;
        let beyond_reserve = async {
            Charge {
                _own: take(burst, bytes).await,
                _shared: Some(take(shared, bytes).await),
            }
        };
        tokio::select! {
            biased;
            reserved = take(reserve, bytes), if bytes <= SESSION_RESERVE_BYTES => Charge {
                _own: reserved,
                _shared: None,
            },
            charge = beyond_reserve => charge,
        }
    }

    /// Bytes this session holds now.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        (SESSION_RESERVE_BYTES - self.reserve.available_permits())
            + (SESSION_BURST_BYTES - self.burst.available_permits())
    }
}

async fn take(semaphore: Arc<Semaphore>, bytes: usize) -> OwnedSemaphorePermit {
    let permits = u32::try_from(bytes).unwrap_or(u32::MAX);
    semaphore
        .acquire_many_owned(permits)
        .await
        .expect("the budget's semaphores are never closed")
}

/// Room taken from a session's budget, given back when dropped.
#[derive(Debug)]
struct Charge {
    _own: OwnedSemaphorePermit,
    _shared: Option<OwnedSemaphorePermit>,
}

/// Room for one packet: a place in its session's queue and its charge.
#[derive(Debug)]
pub struct Admission<T = InboundPacket> {
    place: mpsc::OwnedPermit<Admitted<T>>,
    charge: Charge,
    progress: Arc<Progress>,
    batch_end: bool,
}

impl<T> Admission<T> {
    /// Queues the packet the room was taken for.
    pub fn queue(self, packet: T) {
        self.place.send(Admitted {
            packet,
            charge: self.charge,
            batch_end: self.batch_end,
        });
        if self.batch_end {
            self.progress.publish(1);
        } else if self.progress.partial.fetch_add(1, Ordering::Relaxed) + 1
            == INBOUND_PACKETS_PER_SESSION
        {
            // A custom framing limit can let one unfinished batch occupy every slot.
            self.progress.publish(0);
        }
    }
}

/// Waits until `queue` has a place and `budget` has room for a packet of `bytes`. `None`
/// once the tick loop has dropped the queue.
pub(crate) async fn admit<T>(
    queue: InboundSender<T>,
    budget: SessionBudget,
    bytes: usize,
    batch_end: bool,
) -> Option<Admission<T>> {
    let place = queue.tx.reserve_owned().await.ok()?;
    let progress = queue.progress;
    let charge = match budget.try_charge(bytes) {
        Some(charge) => charge,
        None => {
            // This batch may hold the bytes it is waiting for, even across sessions.
            progress.publish(0);
            budget.charge(bytes).await
        }
    };
    Some(Admission {
        place,
        charge,
        progress,
        batch_end,
    })
}

/// Real time keeps a slow tick from turning a client into a flooder.
#[derive(Debug)]
struct FloodGauge {
    /// The connection's packet count at `at`.
    packets_in: u64,
    ahead: f64,
    at: Instant,
}

impl FloodGauge {
    const PER_SECOND: f64 = 1_280.0;
    const BURST: usize = 2 * DEFAULT_MAX_PACKETS_PER_BATCH;

    fn new(packets_in: u64, now: Instant) -> Self {
        Self {
            packets_in,
            ahead: 0.0,
            at: now,
        }
    }

    /// Notes that the connection has received `packets_in` packets by `now`. Returns
    /// whether the client is flooding.
    fn received(&mut self, packets_in: u64, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        let arrived = packets_in.saturating_sub(self.packets_in);
        self.ahead = (self.ahead - elapsed * Self::PER_SECOND).max(0.0) + arrived as f64;
        self.packets_in = packets_in;
        self.at = now;
        self.ahead > Self::BURST as f64
    }
}

/// What [`InboundGate::receive`] got from the client.
#[derive(Debug)]
pub enum Inbound {
    /// The next packet, and the room to decode and queue it.
    Packet(RawPacket, Admission),
    /// The client sends packets far faster than a tick applies them.
    Flooding,
    /// A packet, of this size, that could never be admitted.
    TooLarge(usize),
    /// The tick loop has dropped the session's queue.
    Closed,
}

type Waiting = Pin<Box<dyn Future<Output = Option<(RawPacket, Admission)>> + Send>>;

/// The network task's end of its session's inbound queue: reads a packet only when the
/// one before it has found room.
pub struct InboundGate {
    queue: InboundSender,
    budget: SessionBudget,
    flood: FloodGauge,
    /// A packet waiting for room. Kept here so that dropping `receive` loses neither the
    /// packet nor its place in line for the shared budget.
    waiting: Option<Waiting>,
}

impl InboundGate {
    /// A gate for a connection that has received `packets_in` packets so far.
    pub fn new(queue: InboundSender, budget: SessionBudget, packets_in: u64) -> Self {
        Self {
            queue,
            budget,
            flood: FloodGauge::new(packets_in, Instant::now()),
            waiting: None,
        }
    }

    /// A stalled transport must not pin shared bytes in an unpublished batch.
    pub(super) async fn drive_io<F: Future>(&mut self, io: F) -> F::Output {
        let progress = &self.queue.progress;
        if progress.partial.load(Ordering::Relaxed) == 0
            || self.budget.burst.available_permits() == SESSION_BURST_BYTES
        {
            return io.await;
        }
        tokio::pin!(io);
        // Give a cooperative yield a chance to finish the write first.
        tokio::select! {
            biased;
            result = &mut io => return result,
            () = tokio::task::yield_now() => progress.publish(0),
        }
        io.await
    }

    /// The client's next packet once there is room for it. Nothing is read from `stream`
    /// while a packet waits. Cancel-safe.
    pub async fn receive<T: Transport>(
        &mut self,
        stream: &mut BedrockStream<Play, ServerRole, T>,
    ) -> Result<Inbound, JolyneError> {
        let waiting = match &mut self.waiting {
            Some(waiting) => waiting,
            None => {
                let packet = self.drive_io(stream.recv_packet_raw()).await?;
                if self
                    .flood
                    .received(stream.metrics().packets_in, Instant::now())
                {
                    return Ok(Inbound::Flooding);
                }
                let cost = packet_cost(&packet);
                if cost > SESSION_BURST_BYTES {
                    return Ok(Inbound::TooLarge(packet.payload_len()));
                }
                let room = admit(
                    self.queue.clone(),
                    self.budget.clone(),
                    cost,
                    packet.batch_end(),
                );
                self.waiting.insert(Box::pin(async move {
                    let room = room.await?;
                    // Its own copy: a slice would keep the whole batch alive.
                    Some((packet.into_compact(), room))
                }))
            }
        };
        let admitted = waiting.as_mut().await;
        self.waiting = None;
        Ok(match admitted {
            Some((packet, room)) => Inbound::Packet(packet, room),
            None => Inbound::Closed,
        })
    }
}

/// The tick loop's side of every session's inbound queue.
#[derive(Debug)]
pub struct InboundQueues<T = InboundPacket> {
    /// Ordered by session id; each tick visits them in this order, starting at `start`.
    sessions: BTreeMap<SessionId, InboundReceiver<T>>,
    /// The session id this tick starts from (the next registered id at or after it).
    start: SessionId,
    /// The room of the packets routed this tick.
    routed: Vec<Charge>,
}

impl<T> Default for InboundQueues<T> {
    fn default() -> Self {
        Self {
            sessions: BTreeMap::new(),
            start: 0,
            routed: Vec::new(),
        }
    }
}

impl<T> InboundQueues<T> {
    /// Start draining a session's queue.
    pub fn register(&mut self, session_id: SessionId, receiver: InboundReceiver<T>) {
        self.sessions.insert(session_id, receiver);
    }

    /// Routes each session in order, checking its budget between batches.
    /// Sessions are visited in id order from a starting session that moves on by one
    /// each tick. Returns how many packets were routed. They keep their room until
    /// [`Self::release_routed`].
    pub fn drain_tick(&mut self, mut route: impl FnMut(SessionId, T)) -> usize {
        // This tick's first session: the first id at or after `start`, wrapping round.
        let Some(first) = self
            .sessions
            .range(self.start..)
            .chain(self.sessions.iter())
            .map(|(&id, _)| id)
            .next()
        else {
            return 0;
        };
        self.start = first.wrapping_add(1);
        let before = self.routed.len();
        for (&session_id, receiver) in self.sessions.range_mut(first..) {
            drain_session(session_id, receiver, &mut self.routed, &mut route);
        }
        for (&session_id, receiver) in self.sessions.range_mut(..first) {
            drain_session(session_id, receiver, &mut self.routed, &mut route);
        }
        self.routed.len() - before
    }

    /// The game tick has applied the routed packets and dropped them: gives their room
    /// back to their sessions.
    pub fn release_routed(&mut self) {
        self.routed.clear();
    }

    /// The session's network task has ended: forget its queue and drop what it still
    /// held. The client is gone, so there is no prediction left to keep in step, and
    /// routing the rest at once would let a leaving flooder spend several ticks' budget
    /// in one. Returns how many packets were dropped.
    pub fn close(&mut self, session_id: SessionId) -> usize {
        let Some(mut receiver) = self.sessions.remove(&session_id) else {
            return 0;
        };
        receiver.rx.close();
        let mut dropped = 0;
        while receiver.rx.try_recv().is_ok() {
            dropped += 1;
        }
        if dropped > 0 {
            tracing::debug!(
                session_id,
                dropped,
                "dropping a closed session's queued packets"
            );
        }
        dropped
    }

    /// Number of sessions with a registered queue.
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    /// Whether no session has a registered queue.
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

/// Snapshots the published prefix so a concurrent producer cannot extend this turn.
fn drain_session<T>(
    session_id: SessionId,
    receiver: &mut InboundReceiver<T>,
    routed: &mut Vec<Charge>,
    route: &mut impl FnMut(SessionId, T),
) {
    let ready = receiver.progress.ready.load(Ordering::Acquire);
    let mut drained = 0;
    while drained < ready {
        let Ok(Admitted {
            packet,
            charge,
            batch_end,
        }) = receiver.rx.try_recv()
        else {
            break;
        };
        routed.push(charge);
        route(session_id, packet);
        drained += 1;
        if batch_end && drained >= PACKETS_PER_SESSION_PER_TICK {
            break;
        }
    }
    if drained != 0 {
        receiver
            .progress
            .ready
            .fetch_sub(drained, Ordering::Relaxed);
    }
    if drained < ready {
        tracing::trace!(
            session_id,
            deferred = ready - drained,
            "deferring inbound batches"
        );
    }
}

#[cfg(test)]
mod tests;
