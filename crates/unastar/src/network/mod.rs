//! Network module - connection handling and sessions.

pub mod events;
pub mod inbound;
pub mod packet_limits;
pub mod violation;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use jolyne::stream::{Play, Server as ServerRole};
use jolyne::valentine::types::EnumsConnectionDisconnectFailReason;
use jolyne::valentine::{EnumsPacketViolationSeverity, McpePacket, McpePacketArgs, McpePacketData};
use jolyne::{BedrockStream, JolyneError};
use tokio::sync::{OwnedSemaphorePermit, broadcast, mpsc};
use tracing::{info, trace, warn};

// Re-export types
pub use events::{NetworkEvent, SessionId};
use inbound::{Inbound, InboundGate, InboundSender, SessionBudget};
pub use inbound::{InboundPacket, InboundQueues};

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

/// What the players in play were sent together, for the tick log
/// ([`crate::server::tick_log`]).
#[derive(Debug, Default)]
pub struct Traffic {
    chunks: AtomicU64,
    wire_bytes: AtomicU64,
}

impl Traffic {
    /// The `LevelChunk`s and the wire bytes since the last call.
    pub(crate) fn take(&self) -> (u64, u64) {
        let take = |count: &AtomicU64| count.swap(0, Ordering::Relaxed);
        (take(&self.chunks), take(&self.wire_bytes))
    }
}

/// Adds what one session is sent to the server's [`Traffic`], if anybody asked for it.
struct Meter {
    traffic: Option<Arc<Traffic>>,
    /// The connection's bytes that are in `traffic` or were sent before the meter.
    counted: u64,
}

impl Meter {
    fn packet(&self, packet: &McpePacket) {
        if let Some(traffic) = &self.traffic
            && matches!(packet.data, McpePacketData::LevelChunkPacket(_))
        {
            traffic.chunks.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn batches<T: jolyne::stream::Transport>(
        &mut self,
        stream: &BedrockStream<Play, ServerRole, T>,
    ) {
        if let Some(traffic) = &self.traffic {
            let bytes = stream.metrics().bytes_out;
            let sent = bytes - std::mem::replace(&mut self.counted, bytes);
            traffic.wire_bytes.fetch_add(sent, Ordering::Relaxed);
        }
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
/// when this panics ([`Goodbye`]). What is sent is added to `traffic`.
#[allow(clippy::too_many_arguments)]
pub async fn run_network_loop<T: jolyne::stream::Transport>(
    stream: BedrockStream<Play, ServerRole, T>,
    session_id: SessionId,
    event_tx: mpsc::Sender<NetworkEvent>,
    inbound_tx: InboundSender,
    budget: SessionBudget,
    mut outbound_rx: mpsc::Receiver<McpePacket>,
    mut tick_rx: broadcast::Receiver<()>,
    place: Option<OwnedSemaphorePermit>,
    traffic: Option<Arc<Traffic>>,
) {
    // The first local, so the last one a panic drops.
    let goodbye = Goodbye::new(event_tx, session_id, place);
    let mut stream = stream;
    let mut gate = InboundGate::new(inbound_tx, budget, stream.metrics().packets_in);
    let mut meter = Meter {
        traffic,
        counted: stream.metrics().bytes_out,
    };
    // An inbound failure the client should be told about (e.g. a streamed
    // spawn's `Timeout(Spawn)` or runtime ID mismatch).
    let mut failure = None;
    // Set when the client sent what no honest client sends.
    let mut refusal = None;
    'network: loop {
        tokio::select! {
            biased;

            // Priority 1: Tick signal - flush all buffered packets
            result = tick_rx.recv() => {
                match result {
                    Ok(()) => {
                        // Drain any remaining packets and queue them
                        while let Ok(packet) = outbound_rx.try_recv() {
                            let terminating = terminates_connection(&packet);
                            meter.packet(&packet);
                            if let Err(e) = gate.drive_io(stream.send_packet(packet)).await {
                                tracing::error!(session_id, "Send failed (tick flush): {:?}", e);
                                break 'network;
                            }
                            if terminating {
                                break 'network;
                            }
                        }
                        // Flush all queued packets as a single batch
                        if let Err(e) = gate.drive_io(stream.flush()).await {
                            tracing::error!(session_id, "Flush failed: {:?}", e);
                            break 'network;
                        }
                        meter.batches(&stream);
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        trace!(session_id, lagged = n, "Tick receiver lagged");
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        // Server shutting down
                        tracing::error!(session_id, "Tick receiver closed - server shutdown or sender dropped");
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
                    // Save and Quit closes the RakNet connection without a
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

            // Priority 3: Queue outbound packets (batched flush on tick signal)
            Some(packet) = outbound_rx.recv() => {
                let terminating = terminates_connection(&packet);
                meter.packet(&packet);
                if let Err(e) = gate.drive_io(stream.send_packet(packet)).await {
                    tracing::error!(session_id, "Send failed (immediate): {:?}", e);
                    break;
                }
                if terminating {
                    break 'network;
                }
                // Drain any other pending packets into buffer
                while let Ok(p) = outbound_rx.try_recv() {
                    let terminating = terminates_connection(&p);
                    meter.packet(&p);
                    if let Err(e) = gate.drive_io(stream.send_packet(p)).await {
                        warn!(session_id, "Send failed: {:?}", e);
                        break 'network;
                    }
                    if terminating {
                        break 'network;
                    }
                }
                // NO flush here - packets accumulate until tick signal for efficient batching
                // This reduces compression operations from N per tick to 1 per tick
            }
        }
    }

    meter.batches(&stream);
    // Close drains the terminal packet and earlier buffered output, never
    // packets queued after it. Every failure path also reaches this epilogue,
    // with the failure's reasoned `Disconnect` when it has one.
    let reason = refusal.or_else(|| {
        failure
            .as_ref()
            .and_then(|e| Some((e.disconnect_reason()?, e.disconnect_message())))
    });
    let closed = match reason {
        Some((reason, message)) => gate.drive_io(stream.disconnect(reason, message)).await,
        None => gate.drive_io(stream.close()).await,
    };
    if let Err(e) = closed {
        trace!(session_id, "Closing connection failed: {e}");
    }
    // Close the inbound queue before reporting `Disconnected`, so what the tick
    // loop drops on `Disconnected` is all this session will ever send.
    drop(gate);
    goodbye.say().await;
    info!(session_id, "Network task ended");
}

#[cfg(test)]
mod tests;
