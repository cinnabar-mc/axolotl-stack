//! Network events for communication between network tasks and main thread.

use glam::DVec3;
use jolyne::valentine::McpePacket;
use tokio::sync::{OwnedSemaphorePermit, mpsc};

use super::inbound::InboundReceiver;

/// Unique session identifier.
pub type SessionId = u64;

/// Session lifecycle events from network tasks to the main thread.
///
/// Client packets do not travel here: each session has its own bounded inbound
/// queue (see [`super::inbound`]), handed over in [`NetworkEvent::Joined`].
#[derive(Debug)]
pub enum NetworkEvent {
    /// Player requested its chunk radius at the end of the join (streamed
    /// spawn: `PlayStatus(PlayerSpawn)` and the client's
    /// `SetLocalPlayerAsInitialized` are still to come).
    Joined {
        session_id: SessionId,
        display_name: String,
        xuid: Option<String>,
        uuid: Option<String>,
        runtime_id: i64,
        /// Where it spawns: a dimension the server runs, and its eyes there.
        dimension: crate::dimension::Dimension,
        initial_position: DVec3,
        saved_data: Option<Box<crate::storage::PlayerData>>,
        /// The enchanting seed the player's `StartGame` carried.
        enchanting_seed: u32,
        /// The player's list entry, built from its validated login by the
        /// connection task: checking a skin is too slow for the game loop.
        /// `None` in tests.
        roster_entry: Option<Box<crate::server::game::roster::RosterEntry>>,
        /// The chunk radius granted to the client (`ChunkRadiusUpdated`).
        chunk_radius: i32,
        /// Bounded channel to send packets to this player.
        /// Uses bounded capacity to prevent memory explosion on slow connections.
        outbound_tx: mpsc::Sender<McpePacket>,
        /// This session's inbound packet queue.
        inbound_rx: InboundReceiver,
        /// Bytes the transport has queued towards this player, when it
        /// tracks them; chunk streaming stays under the transport's limit.
        send_queue: Option<jolyne::stream::transport::SendQueueProbe>,
    },

    /// Player disconnected (network task exiting).
    Disconnected {
        session_id: SessionId,
        /// The connection's place under the player limit, given back when this is dropped:
        /// after the despawn, because the tick loop still holds what the session sent and
        /// logged in with, and a new connection would add its own. `None` in tests.
        place: Option<OwnedSemaphorePermit>,
    },
}

impl NetworkEvent {
    /// Get the session ID for any event type.
    pub fn session_id(&self) -> SessionId {
        match self {
            NetworkEvent::Joined { session_id, .. } => *session_id,
            NetworkEvent::Disconnected { session_id, .. } => *session_id,
        }
    }
}
