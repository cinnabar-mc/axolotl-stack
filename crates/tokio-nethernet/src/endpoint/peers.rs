//! What one address may ask of the HTTP endpoint.
//!
//! An offer costs a session until its data channels open or its deadline passes, and all
//! peers share the listener's places for those. So that one address never has them all,
//! it gets a number of offers in the time such a place can be held.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::time::Instant;

/// HTTP connections one address may have open. A client has one or two.
const MAX_CONNECTIONS: usize = 16;
/// The longest a negotiation lasts at the listener's default deadline: 15 s for its
/// answer, 15 s for its data channels.
const OFFER_WINDOW: Duration = Duration::from_secs(30);
/// Addresses kept in mind; a new one is refused beyond that.
const MAX_ADDRESSES: usize = 16_384;

#[derive(Default)]
struct Peer {
    connections: usize,
    /// When it made its last offers, oldest first.
    offers: VecDeque<Instant>,
}

impl Peer {
    fn forget_old_offers(&mut self, now: Instant) {
        let old = |made: &Instant| now.duration_since(*made) >= OFFER_WINDOW;
        while self.offers.front().is_some_and(old) {
            self.offers.pop_front();
        }
    }

    fn is_idle(&self) -> bool {
        self.connections == 0 && self.offers.is_empty()
    }
}

pub(super) struct Peers {
    /// Offers an address may make in [`OFFER_WINDOW`].
    max_offers: usize,
    peers: Mutex<HashMap<IpAddr, Peer>>,
}

impl Peers {
    pub(super) fn new(max_offers: usize) -> Arc<Self> {
        Arc::new(Self {
            max_offers,
            peers: Mutex::default(),
        })
    }

    /// Lets `address` open a connection, unless it has too many.
    pub(super) fn connect(self: &Arc<Self>, address: IpAddr) -> Option<PeerConnection> {
        let address = holder(address);
        let mut peers = self.peers.lock();
        if !peers.contains_key(&address) && peers.len() >= MAX_ADDRESSES {
            let now = Instant::now();
            peers.retain(|_, peer| {
                peer.forget_old_offers(now);
                !peer.is_idle()
            });
            if peers.len() >= MAX_ADDRESSES {
                return None;
            }
        }
        let peer = peers.entry(address).or_default();
        if peer.connections >= MAX_CONNECTIONS {
            return None;
        }
        peer.connections += 1;
        Some(PeerConnection {
            peers: self.clone(),
            address,
        })
    }
}

/// An open connection of one address.
pub(super) struct PeerConnection {
    peers: Arc<Peers>,
    address: IpAddr,
}

impl PeerConnection {
    /// Whether its address may make another offer now; counts it if so.
    pub(super) fn may_offer(&self) -> bool {
        let now = Instant::now();
        let mut peers = self.peers.peers.lock();
        let peer = peers.entry(self.address).or_default();
        peer.forget_old_offers(now);
        let allowed = peer.offers.len() < self.peers.max_offers;
        if allowed {
            peer.offers.push_back(now);
        }
        allowed
    }
}

impl Drop for PeerConnection {
    fn drop(&mut self) {
        let mut peers = self.peers.peers.lock();
        let Some(peer) = peers.get_mut(&self.address) else {
            return;
        };
        peer.connections -= 1;
        peer.forget_old_offers(Instant::now());
        if peer.is_idle() {
            peers.remove(&self.address);
        }
    }
}

/// Who is behind `address`: an IPv6 customer has a whole /64, and a socket for both
/// families shows IPv4 peers as IPv6 ones.
fn holder(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX)).into(),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn one_address_never_has_all_connections() {
        let peers = Peers::new(1);
        let mut open: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| peers.connect(address("192.0.2.1")).unwrap())
            .collect();
        assert!(peers.connect(address("192.0.2.1")).is_none());
        assert!(peers.connect(address("::ffff:192.0.2.1")).is_none());
        assert!(peers.connect(address("192.0.2.2")).is_some());
        open.pop();
        assert!(peers.connect(address("192.0.2.1")).is_some());
        drop(open);
        assert!(peers.peers.lock().is_empty(), "nobody is kept in mind");
    }

    #[tokio::test(start_paused = true)]
    async fn offers_are_counted_past_the_connection_that_made_them() {
        let peers = Peers::new(2);
        let offer = |from: &str| peers.connect(address(from)).unwrap().may_offer();
        assert!(offer("2001:db8::1"));
        assert!(offer("2001:db8::2"), "the same customer");
        assert!(!offer("2001:db8::3"));
        assert!(offer("2001:db8:0:1::1"), "another one");
        tokio::time::advance(OFFER_WINDOW).await;
        assert!(offer("2001:db8::3"));
    }
}
