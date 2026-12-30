//! Network module - connection handling and sessions.

pub mod events;
pub mod inbound;
pub mod outbound;
pub mod packet_limits;
pub mod violation;

use std::pin::Pin;
use std::time::Duration;

use jolyne::raw::{BatchEvent, PacketEvent, PacketObserver};
use jolyne::stream::{CLOSE_TIMEOUT, Play, Server as ServerRole};
use jolyne::valentine::types::EnumsConnectionDisconnectFailReason;
use jolyne::valentine::{
    EnumsPacketViolationSeverity, McpePacket, McpePacketArgs, McpePacketData, McpePacketName,
};
use jolyne::{BedrockStream, JolyneError};
use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, broadcast, mpsc};
use tokio::time::Sleep;
use tracing::{info, trace, warn};

// Re-export types
pub use events::{NetworkEvent, SessionId};
use inbound::{Inbound, InboundGate, InboundSender, SessionBudget};
pub use inbound::{InboundPacket, InboundQueues};
use outbound::Outbound;

/// Reason and message of a `Disconnect`, so the player and the operator can see why the
/// connection was closed.
type Refusal = (EnumsConnectionDisconnectFailReason, &'static str);

/// Sent to a client that floods packets ([`Inbound::Flooding`]).
const FLOOD_REFUSAL: Refusal = (
    EnumsConnectionDisconnectFailReason::Kicked,
    "Too many packets.",
);
/// Sent to a client whose packet could never be admitted ([`Inbound::TooLarge`]).
const TOO_LARGE_REFUSAL: Refusal = (
    EnumsConnectionDisconnectFailReason::BadPacket,
    "Packet too large.",
);

fn terminates_connection(packet: &McpePacket) -> bool {
    match &packet.data {
        McpePacketData::DisconnectPacket(_) => true,
        McpePacketData::PacketViolationWarningPacket(warning) => {
            warning.violation_severity == EnumsPacketViolationSeverity::TerminatingConnection
        }
        _ => false,
    }
}

/// What the connections sent together, for the tick log ([`crate::server::tick_log`]).
/// Counted a batch at a time, when the transport took it: a chunk and its bytes are always
/// taken together.
#[derive(Debug, Default)]
pub struct Traffic(Mutex<Sent>);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sent {
    /// `LevelChunk`s.
    pub chunks: u64,
    pub wire_bytes: u64,
}

impl Traffic {
    /// What was sent since the last call.
    pub(crate) fn take(&self) -> Sent {
        std::mem::take(&mut *self.0.lock())
    }
}

impl PacketObserver for Traffic {
    fn observe(&self, _: PacketEvent<'_>) {}

    fn sent(&self, batch: BatchEvent<'_>) {
        let chunk = McpePacketName::LevelChunkPacket as u32;
        let ids = batch.packets.iter().map(|header| u32::from(header.id));
        let chunks = ids.filter(|id| *id == chunk).count();
        let mut sent = self.0.lock();
        sent.chunks += chunks as u64;
        sent.wire_bytes += batch.wire_len as u64;
    }
}

/// How long a session's queue fills before its task looks at it again. A tick queues the
/// packets of a crowd one by one, and tasks that take each as it comes work nearly twice as
/// long and slow the tick down (`crowd_network_bench`).
const GATHER: Duration = Duration::from_millis(10);

/// Puts `packet` into the stream's batch. One for several sessions is encoded by the first of them.
async fn send<T: jolyne::stream::Transport>(
    stream: &mut BedrockStream<Play, ServerRole, T>,
    packet: &Outbound,
) -> Result<(), JolyneError> {
    if let Outbound::Shared(packet) = packet
        && let Some(frame) = packet.frame()
    {
        return stream.send_packet_raw(frame).await;
    }
    // Also a shared one that does not encode: this says why.
    stream.send_packet_ref(packet).await
}

/// Puts `first` and everything that waits into the stream's batch. Returns whether that ends
/// the connection: nothing goes out after the packet that does.
async fn queue_waiting<T: jolyne::stream::Transport>(
    stream: &mut BedrockStream<Play, ServerRole, T>,
    gate: &mut InboundGate,
    outbound_rx: &mut outbound::Receiver,
    first: Option<Outbound>,
) -> Result<bool, JolyneError> {
    let mut next = first.or_else(|| outbound_rx.try_next());
    while let Some(packet) = next {
        gate.drive_io(send(stream, &packet)).await?;
        if terminates_connection(&packet) {
            return Ok(true);
        }
        next = outbound_rx.try_next();
    }
    Ok(false)
}

/// Ends when `wait` does; never if there is none.
async fn ended(wait: Pin<&mut Option<Sleep>>) {
    match wait.as_pin_mut() {
        Some(wait) => wait.await,
        None => std::future::pending().await,
    }
}

/// Reports a session's end to the tick loop, however its connection task ends. Without
/// the report the player would stay in the world, and its place and account taken, until
/// the server restarts; so a task that panics makes it from here.
struct Goodbye {
    event_tx: mpsc::Sender<NetworkEvent>,
    /// `None` once it was sent.
    event: Option<NetworkEvent>,
}

impl Goodbye {
    fn new(
        event_tx: mpsc::Sender<NetworkEvent>,
        session_id: SessionId,
        place: Option<OwnedSemaphorePermit>,
    ) -> Self {
        Self {
            event_tx,
            event: Some(NetworkEvent::Disconnected { session_id, place }),
        }
    }

    async fn say(mut self) {
        if let Some(event) = self.event.take() {
            let _ = self.event_tx.send(event).await;
        }
    }
}

impl Drop for Goodbye {
    fn drop(&mut self) {
        let Some(event) = self.event.take() else {
            return;
        };
        // A full queue is waited for elsewhere: a drop cannot.
        if let Err(mpsc::error::TrySendError::Full(event)) = self.event_tx.try_send(event)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let event_tx = self.event_tx.clone();
            runtime.spawn(async move {
                let _ = event_tx.send(event).await;
            });
        }
    }
}

/// Network loop: shuttle packets between network and main thread.
///
/// Runs a connected player's play-state transport until disconnect.
/// The caller owns the task lifecycle; this keeps handshake and play
/// handling in one connection task instead of bouncing through another spawn.
///
/// Uses manual flushing for efficient batching:
/// - `send_packet()` queues packets without sending
/// - `flush()` sends all queued packets as a single batch on tick
///
/// Reads one packet at a time and only while `budget` and the inbound queue have room for
/// it ([`inbound`]); outbound packets keep flowing while a packet waits. `place`, the
/// connection's under the player limit, goes to the tick loop with `Disconnected`, also
/// when this panics ([`Goodbye`]).
#[allow(clippy::too_many_arguments)]
pub async fn run_network_loop<T: jolyne::stream::Transport>(
    stream: BedrockStream<Play, ServerRole, T>,
    session_id: SessionId,
    event_tx: mpsc::Sender<NetworkEvent>,
    inbound_tx: InboundSender,
    budget: SessionBudget,
    mut outbound_rx: outbound::Receiver,
    mut tick_rx: broadcast::Receiver<()>,
    place: Option<OwnedSemaphorePermit>,
) {
    // The first local, so the last one a panic drops.
    let goodbye = Goodbye::new(event_tx, session_id, place);
    let mut stream = stream;
    // A client that says nothing would not let the gate find out.
    let mut inbound_closed = Box::pin(inbound_tx.closed());
    let mut gate = InboundGate::new(inbound_tx, budget, stream.metrics().packets_in);
    // An inbound failure the client should be told about (e.g. a streamed
    // spawn's `Timeout(Spawn)` or runtime ID mismatch).
    let mut failure = None;
    // Set when the client sent what no honest client sends.
    let mut refusal = None;
    // Set when the server went away: what it queued before that still goes out.
    let mut server_gone = false;
    // Set while the queue fills ([`GATHER`]).
    let gathering = None;
    tokio::pin!(gathering);
    loop {
        tokio::select! {
            biased;

            // Priority 1: Tick signal - flush all buffered packets
            result = tick_rx.recv() => {
                match result {
                    Ok(()) => {
                        let queued = queue_waiting(&mut stream, &mut gate, &mut outbound_rx, None);
                        match queued.await {
                            Ok(false) => {}
                            Ok(true) => break,
                            Err(e) => {
                                tracing::error!(session_id, "Send failed (tick flush): {:?}", e);
                                break;
                            }
                        }
                        // Flush all queued packets as a single batch
                        if let Err(e) = gate.drive_io(stream.flush()).await {
                            tracing::error!(session_id, "Flush failed: {:?}", e);
                            break;
                        }
                        gathering.set(None);
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        trace!(session_id, lagged = n, "Tick receiver lagged");
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        // Server shutting down
                        tracing::error!(session_id, "Tick receiver closed - server shutdown or sender dropped");
                        server_gone = true;
                        break;
                    }
                }
            }

            // Priority 2: Inbound packets from client
            received = gate.receive(&mut stream) => {
                let received = match received {
                    Ok(Inbound::Packet(raw, room)) => {
                        packet_limits::admit(raw, |raw| stream.decode_borrowed(raw))
                            .map(|admitted| admitted.map(|packet| (packet, room)))
                    }
                    Ok(Inbound::Flooding) => {
                        warn!(session_id, "Too many inbound packets; closing noisy connection");
                        refusal = Some(FLOOD_REFUSAL);
                        break;
                    }
                    Ok(Inbound::TooLarge(bytes)) => {
                        warn!(session_id, bytes, "Refused a client packet too large to decode");
                        refusal = Some(TOO_LARGE_REFUSAL);
                        break;
                    }
                    Ok(Inbound::Closed) => {
                        tracing::error!(session_id, "Main thread dropped inbound queue");
                        server_gone = true;
                        break;
                    }
                    Err(e) => Err(e),
                };
                match received {
                    // BDS refuses the packet and closes the connection.
                    Ok(Err(violation)) => {
                        warn!(
                            session_id,
                            context = %violation.violation_context,
                            "Refused a client packet"
                        );
                        if let Err(e) = gate.drive_io(stream.send_packet(violation.into())).await {
                            tracing::error!(session_id, "Send failed (violation): {:?}", e);
                        }
                        break;
                    }
                    Ok(Ok((packet, room))) => room.queue((McpePacketArgs, Box::new(packet))),
                    Err(JolyneError::Disconnected(disconnect)) => {
                        info!(
                            session_id,
                            reason = ?disconnect.reason,
                            message = disconnect.message.as_deref().unwrap_or(""),
                            "Client disconnected"
                        );
                        break;
                    }
                    // Save and Quit may close the connection without a
                    // Bedrock Disconnect: a normal leave, not an error.
                    Err(JolyneError::ConnectionClosed) => {
                        info!(session_id, "Client closed the connection");
                        break;
                    }
                    Err(e) => {
                        tracing::error!(session_id, "Connection failed: {e}");
                        failure = Some(e);
                        break;
                    }
                }
            }

            () = &mut inbound_closed => {
                tracing::error!(session_id, "Main thread dropped inbound queue");
                server_gone = true;
                break;
            }

            () = ended(gathering.as_mut()) => gathering.set(None),

            // Priority 3: Queue outbound packets. They go out with the tick signal, as one
            // batch that is compressed once.
            Some(packet) = outbound_rx.next(), if gathering.is_none() => {
                let queued =
                    queue_waiting(&mut stream, &mut gate, &mut outbound_rx, Some(packet));
                match queued.await {
                    Ok(false) => {}
                    Ok(true) => break,
                    Err(e) => {
                        tracing::error!(session_id, "Send failed (immediate): {:?}", e);
                        break;
                    }
                }
                gathering.set(Some(tokio::time::sleep(GATHER)));
            }
        }
    }

    // Close drains the terminal packet and earlier buffered output, never
    // packets queued after it. Every failure path also reaches this epilogue,
    // with the failure's reasoned `Disconnect` when it has one.
    let reason = refusal.or_else(|| {
        failure
            .as_ref()
            .and_then(|e| Some((e.disconnect_reason()?, e.disconnect_message())))
    });
    let closing = async {
        if server_gone {
            let queued = queue_waiting(&mut stream, &mut gate, &mut outbound_rx, None);
            if let Err(e) = queued.await {
                tracing::error!(session_id, "Send failed (server gone): {:?}", e);
            }
        }
        match reason {
            Some((reason, message)) => gate.drive_io(stream.disconnect(reason, message)).await,
            None => gate.drive_io(stream.close()).await,
        }
    };
    // One limit for all of it: what waits can fill a batch, and the client may take none.
    match tokio::time::timeout(CLOSE_TIMEOUT, closing).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => trace!(session_id, "Closing connection failed: {e}"),
        Err(e) => trace!(session_id, "Closing connection failed: {e}"),
    }
    // Close the inbound queue before reporting `Disconnected`, so what the tick
    // loop drops on `Disconnected` is all this session will ever send.
    drop(inbound_closed);
    drop(gate);
    goodbye.say().await;
    info!(session_id, "Network task ended");
}

#[cfg(test)]
mod tests;
