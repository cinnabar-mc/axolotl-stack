//! A session's outbound queue: what the tick hands its network task to send.
//!
//! A packet for several players is one [`SharedPacket`]. The first network task
//! that sends it encodes it, the others copy its bytes into their batches.

use std::ops::Deref;
use std::sync::{Arc, OnceLock};

use jolyne::proto::raw::RawPacket;
use jolyne::valentine::McpePacket;
use tokio::sync::mpsc;

/// Packets a session's queue holds: a second or more of a crowd, where 500 players in
/// sight of each other are 512 packets a tick for each. A queued one costs a pointer.
pub const PACKETS: usize = 16 * 1024;

/// Packets that may wait before those whose sender can try again later
/// (terrain, a mob's whole state) are held back, so they leave room for the rest.
pub const DEFERRABLE_PACKETS: usize = 1024;

/// One packet for several players.
#[derive(Clone)]
pub struct SharedPacket(Arc<Shared>);

struct Shared {
    packet: McpePacket,
    /// Set by the first session that sends it: `None` if it does not encode.
    frame: OnceLock<Option<RawPacket>>,
}

impl SharedPacket {
    pub fn new(packet: impl Into<McpePacket>) -> Self {
        Self(Arc::new(Shared {
            packet: packet.into(),
            frame: OnceLock::new(),
        }))
    }

    /// The encoded packet, the same bytes for every session. `None` if it does
    /// not encode.
    pub(super) fn frame(&self) -> Option<&RawPacket> {
        let Shared { packet, frame } = &*self.0;
        frame.get_or_init(|| encode(packet)).as_ref()
    }
}

fn encode(packet: &McpePacket) -> Option<RawPacket> {
    #[cfg(test)]
    ENCODED.set(ENCODED.get() + 1);
    RawPacket::from_packet(packet).ok()
}

#[cfg(test)]
thread_local! {
    /// Calls of [`encode`].
    static ENCODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Deref for SharedPacket {
    type Target = McpePacket;

    fn deref(&self) -> &McpePacket {
        &self.0.packet
    }
}

impl std::fmt::Debug for SharedPacket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.packet.fmt(f)
    }
}

/// A queued packet.
#[derive(Debug, Clone)]
pub enum Outbound {
    /// For this session alone. Boxed, so a queue of shared packets stays small.
    Own(Box<McpePacket>),
    Shared(SharedPacket),
}

impl Deref for Outbound {
    type Target = McpePacket;

    fn deref(&self) -> &McpePacket {
        match self {
            Self::Own(packet) => packet,
            Self::Shared(packet) => packet,
        }
    }
}

impl From<McpePacket> for Outbound {
    fn from(packet: McpePacket) -> Self {
        Self::Own(Box::new(packet))
    }
}

impl From<&SharedPacket> for Outbound {
    fn from(packet: &SharedPacket) -> Self {
        Self::Shared(packet.clone())
    }
}

pub type Sender = mpsc::Sender<Outbound>;
pub type WeakSender = mpsc::WeakSender<Outbound>;

/// The end of the queue a network task sends from.
#[derive(Debug)]
pub struct Receiver(mpsc::Receiver<Outbound>);

/// A queue for `packets` packets.
pub fn channel(packets: usize) -> (Sender, Receiver) {
    let (tx, rx) = mpsc::channel(packets);
    (tx, Receiver(rx))
}

impl Receiver {
    /// The next packet itself, for a reader that does not send it on.
    pub fn try_recv(&mut self) -> Result<McpePacket, mpsc::error::TryRecvError> {
        self.0.try_recv().map(|packet| match packet {
            Outbound::Own(packet) => *packet,
            Outbound::Shared(packet) => packet.0.packet.clone(),
        })
    }

    pub(super) async fn next(&mut self) -> Option<Outbound> {
        self.0.recv().await
    }

    pub(super) fn try_next(&mut self) -> Option<Outbound> {
        self.0.try_recv().ok()
    }
}

#[cfg(test)]
impl Receiver {
    /// Every packet that waits, as it is queued.
    pub(crate) fn drain(&mut self) -> Vec<Outbound> {
        std::iter::from_fn(|| self.try_next()).collect()
    }
}

/// Encodes `packets` as the sessions they wait for do. Returns how many encodings that took,
/// and checks that each session sends the bytes it would have made by itself.
#[cfg(test)]
pub(crate) fn encodings<'a>(packets: impl IntoIterator<Item = &'a Outbound>) -> usize {
    let before = ENCODED.get();
    for packet in packets {
        let own;
        let sent = match packet {
            Outbound::Own(packet) => {
                own = encode(packet);
                own.as_ref()
            }
            Outbound::Shared(packet) => packet.frame(),
        };
        let alone = RawPacket::from_packet(packet).expect("it encodes");
        assert_eq!(sent.expect("it encodes").inner_frame(), alone.inner_frame());
    }
    ENCODED.get() - before
}

#[cfg(test)]
mod crowd_bench;

#[cfg(test)]
mod tests {
    use jolyne::FlushMode;
    use jolyne::config::ConnectionOptions;
    use jolyne::proto::conn::{Connection, Framing, Security};
    use jolyne::valentine::{ChunkRadiusUpdatedPacket, TextPacket};
    use std::time::Instant;

    use super::*;
    use crate::entity::components::PlayerSession;

    fn connection() -> Connection {
        let options = ConnectionOptions {
            flush: FlushMode::Manual,
            ..ConnectionOptions::default()
        };
        Connection::new(Framing::Unprefixed, Security::Transport, options)
    }

    /// Every session sends the same encoding of a shared packet, and the batch is the one
    /// each would have made by itself.
    #[test]
    fn a_shared_packet_is_encoded_once_for_all_sessions() {
        let packets = [
            McpePacket::from(TextPacket::default()),
            McpePacket::from(ChunkRadiusUpdatedPacket { chunk_radius: 300 }),
        ];
        let shared = packets.clone().map(SharedPacket::new);
        let sessions: Vec<_> = (0..3)
            .map(|id| {
                let (tx, rx) = channel(4);
                (PlayerSession::new(id, String::new(), None, None, tx), rx)
            })
            .collect();
        for (session, _) in &sessions {
            assert!(session.share_all(&shared));
        }
        assert!(shared.iter().all(|packet| packet.0.frame.get().is_none()));

        let now = Instant::now();
        let mut alone = connection();
        for packet in &packets {
            alone.queue_packet(packet, now).unwrap();
        }
        alone.flush().unwrap();
        let batch = alone.poll_transmit().unwrap().payload;
        for (_, mut rx) in sessions {
            let mut connection = connection();
            for packet in &shared {
                let Some(Outbound::Shared(queued)) = rx.try_next() else {
                    panic!("queued as shared");
                };
                let frame = queued.frame().unwrap();
                let first = packet.frame().unwrap();
                assert_eq!(frame.inner_frame().as_ptr(), first.inner_frame().as_ptr());
                connection.queue_raw(frame, now).unwrap();
            }
            connection.flush().unwrap();
            assert_eq!(connection.poll_transmit().unwrap().payload, batch);
        }
    }

    /// A tick of thousands of updates fits, and terrain, which can wait, leaves it room.
    #[test]
    fn a_busy_tick_fits_and_what_can_wait_does() {
        let (tx, _rx) = channel(PACKETS);
        let session = PlayerSession::new(1, String::new(), None, None, tx);
        let news = SharedPacket::new(TextPacket::default());
        for _ in 0..DEFERRABLE_PACKETS - 1 {
            assert!(session.share(&news));
        }
        assert!(session.has_room() && !session.has_room_for(2));
        assert!(session.share(&news));
        assert!(!session.has_room() && session.reserve().is_none());
        for _ in DEFERRABLE_PACKETS..PACKETS {
            assert!(session.share(&news));
        }
        assert_eq!(session.packets_dropped(), 0);
        assert!(!session.share(&news));
        assert_eq!(session.packets_dropped(), 1);
    }
}
