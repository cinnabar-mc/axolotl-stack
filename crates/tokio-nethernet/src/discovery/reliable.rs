//! Signals that arrive although datagrams get lost, as peers since 1.26.70 exchange them:
//! the sender repeats a packet until it is acknowledged, and the receiver acknowledges
//! every copy but handles the first alone.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::net::UdpSocket;

use super::packet::{self, Delivery};
use crate::signaling::holder;

/// How long vanilla waits for the acknowledgement before each repeat; it gives up after
/// the last. Upstream `discovery/reliable.go:resendDelays`.
const REPEATS: [Duration; 7] = [
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(500),
    Duration::from_millis(500),
    Duration::from_millis(500),
    Duration::from_millis(500),
];
/// How long a packet is known, so that its repeats are; well above the sum of [`REPEATS`].
const REMEMBERED: Duration = Duration::from_secs(15);
/// Packets known at once; the oldest makes room for a new one. Local resource policy.
const MAX_REMEMBERED: usize = 1024;
/// Packets repeated at once; one beyond that is sent a single time. Local resource policy.
const MAX_PENDING: usize = 1024;

/// A packet of the peer with an ID: the ID, its nonce and the sequence.
type Received = (u64, u64, u64);

pub(super) struct Reliable {
    nonce: u64,
    last_sequence: AtomicU64,
    /// What waits for its acknowledgement: to whom, its sequence, and from whose address
    /// the acknowledgement is to come.
    pending: Mutex<HashMap<(u64, u64), IpAddr>>,
    received: Mutex<Remembered>,
}

#[derive(Default)]
struct Remembered {
    known: HashSet<Received>,
    /// The same, oldest first.
    order: VecDeque<(Instant, Received)>,
}

impl Reliable {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            nonce: rand::random(),
            last_sequence: AtomicU64::new(0),
            pending: Mutex::default(),
            received: Mutex::default(),
        })
    }

    /// Sends `text` from `own_id` to the peer `peer_id` at `addr`, and repeats it in the
    /// background until the peer says it has it.
    pub(super) async fn send(
        self: &Arc<Self>,
        socket: &Arc<UdpSocket>,
        own_id: u64,
        (peer_id, addr): (u64, SocketAddr),
        text: &str,
    ) -> std::io::Result<()> {
        let sequence = self.last_sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let delivery = Delivery {
            recipient_id: peer_id,
            nonce: self.nonce,
            sequence,
        };
        let packet = packet::encode_reliable(own_id, &delivery, text);
        let key = (peer_id, sequence);
        let repeats = {
            let mut pending = self.pending.lock();
            let room = pending.len() < MAX_PENDING;
            if room {
                pending.insert(key, holder(addr.ip()));
            }
            room
        };
        if let Err(error) = socket.send_to(&packet, addr).await {
            self.pending.lock().remove(&key);
            return Err(error);
        }
        if repeats {
            let (reliable, socket) = (self.clone(), socket.clone());
            tokio::spawn(async move {
                for delay in REPEATS {
                    tokio::time::sleep(delay).await;
                    if !reliable.pending.lock().contains_key(&key) {
                        return;
                    }
                    let _ = socket.send_to(&packet, addr).await;
                }
                reliable.pending.lock().remove(&key);
            });
        }
        Ok(())
    }

    /// `peer_id` has a packet, if it says so from where that was sent.
    pub(super) fn acknowledged(&self, peer_id: u64, from: IpAddr, delivery: &Delivery) {
        let key = (peer_id, delivery.sequence);
        let mut pending = self.pending.lock();
        if delivery.nonce == self.nonce && pending.get(&key) == Some(&holder(from)) {
            pending.remove(&key);
        }
    }

    /// Whether this packet of `peer_id` came before.
    pub(super) fn knows(&self, peer_id: u64, delivery: &Delivery) -> bool {
        let key = (peer_id, delivery.nonce, delivery.sequence);
        self.received.lock().known.contains(&key)
    }

    /// Remembers a packet of `peer_id` that came for the first time.
    pub(super) fn remember(&self, peer_id: u64, delivery: &Delivery, now: Instant) {
        let key = (peer_id, delivery.nonce, delivery.sequence);
        let mut received = self.received.lock();
        while let Some(&(at, oldest)) = received.order.front()
            && (received.order.len() >= MAX_REMEMBERED
                || now.saturating_duration_since(at) > REMEMBERED)
        {
            received.order.pop_front();
            received.known.remove(&oldest);
        }
        if received.known.insert(key) {
            received.order.push_back((now, key));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    async fn socket() -> (Arc<UdpSocket>, SocketAddr) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        (Arc::new(socket), addr)
    }

    async fn delivery_of(peer: &UdpSocket) -> Delivery {
        let mut buf = [0; 2048];
        let len = tokio::time::timeout(Duration::from_secs(5), peer.recv(&mut buf))
            .await
            .expect("a copy")
            .unwrap();
        match packet::decode(&buf[..len]).unwrap() {
            (packet::Packet::Reliable(reliable), 1) => reliable.delivery,
            other => panic!("{other:?}"),
        }
    }

    /// Eight copies in 2.7 s, unless the peer acknowledges one: from its own address, with
    /// the nonce and the sequence of the packet.
    #[tokio::test]
    async fn a_packet_is_repeated_until_the_peer_has_it() {
        let ((own, _), (peer, addr)) = (socket().await, socket().await);
        let reliable = Reliable::new();
        let started = Instant::now();
        reliable.send(&own, 1, (2, addr), "x").await.unwrap();
        let first = delivery_of(&peer).await;
        assert_eq!((first.recipient_id, first.sequence), (2, 1));
        for _ in REPEATS {
            assert_eq!(delivery_of(&peer).await, first);
        }
        assert!(started.elapsed() >= REPEATS.iter().sum::<Duration>());

        reliable.send(&own, 1, (2, addr), "x").await.unwrap();
        let second = delivery_of(&peer).await;
        assert_eq!((second.nonce, second.sequence), (first.nonce, 2));
        let other = Delivery {
            nonce: !second.nonce,
            ..second
        };
        reliable.acknowledged(3, ADDRESS, &second);
        reliable.acknowledged(2, "192.0.2.1".parse().unwrap(), &second);
        reliable.acknowledged(2, ADDRESS, &other);
        assert_eq!(delivery_of(&peer).await, second, "none of those had it");
        reliable.acknowledged(2, ADDRESS, &second);
        let mut buf = [0; 2048];
        let more = tokio::time::timeout(Duration::from_millis(600), peer.recv(&mut buf));
        assert!(more.await.is_err());
        assert!(reliable.pending.lock().is_empty());
    }

    #[test]
    fn what_came_is_known_for_a_while_and_in_a_number() {
        let reliable = Reliable::new();
        let delivery = |sequence| Delivery {
            recipient_id: 1,
            nonce: 7,
            sequence,
        };
        let now = Instant::now();
        assert!(!reliable.knows(2, &delivery(1)));
        reliable.remember(2, &delivery(1), now);
        assert!(reliable.knows(2, &delivery(1)));
        assert!(!reliable.knows(3, &delivery(1)), "another peer's");
        for sequence in 2..=MAX_REMEMBERED as u64 + 1 {
            reliable.remember(2, &delivery(sequence), now);
        }
        assert!(!reliable.knows(2, &delivery(1)), "the oldest made room");
        assert_eq!(reliable.received.lock().known.len(), MAX_REMEMBERED);
        reliable.remember(2, &delivery(1), now + REMEMBERED * 2);
        assert_eq!(reliable.received.lock().known.len(), 1);
    }
}
