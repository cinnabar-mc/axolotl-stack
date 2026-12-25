//! What one address may ask of a signaling that anybody can reach.
//!
//! An offer costs a session until its data channels open or its deadline passes, and all
//! peers share the listener's places for those. So that one address never has them all,
//! it gets a number of offers in the time such a place can be held. Whatever else is
//! answered is counted as well, because an answer goes where the question says it is from.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::time::Instant;

use crate::signaling::holder;

/// HTTP connections one address may have open. A client has one or two.
#[cfg(feature = "endpoint")]
const MAX_CONNECTIONS: usize = 16;
/// The longest a negotiation lasts at the listener's default deadline: 15 s for its
/// answer, 15 s for its data channels.
const OFFER_WINDOW: Duration = Duration::from_secs(30);
/// A quarter of the negotiations a listener has room for by default.
pub(crate) const MAX_OFFERS_PER_ADDRESS: usize = 16;
/// Datagrams other than offers that are looked at in [`OFFER_WINDOW`]. A client that
/// looks for servers asks every 2 s, once for each of its networks.
#[cfg(feature = "discovery")]
const MAX_REQUESTS: u32 = 120;
/// Addresses kept in mind; a new one is refused beyond that.
const MAX_ADDRESSES: usize = 16_384;

#[derive(Default)]
struct Peer {
    /// HTTP connections it has open.
    connections: usize,
    /// When it made its last offers, oldest first.
    offers: VecDeque<Instant>,
    /// What else it asked, and since when that is counted.
    requests: Option<(u32, Instant)>,
}

impl Peer {
    fn forget(&mut self, now: Instant) {
        let old = |made: &Instant| now.duration_since(*made) >= OFFER_WINDOW;
        while self.offers.front().is_some_and(old) {
            self.offers.pop_front();
        }
        if self.requests.is_some_and(|(_, since)| old(&since)) {
            self.requests = None;
        }
    }

    fn is_idle(&self) -> bool {
        self.connections == 0 && self.offers.is_empty() && self.requests.is_none()
    }
}

pub(crate) struct Peers {
    /// Offers an address may make in [`OFFER_WINDOW`].
    max_offers: usize,
    peers: Mutex<HashMap<IpAddr, Peer>>,
}

impl Peers {
    pub(crate) fn new(max_offers: usize) -> Arc<Self> {
        Arc::new(Self {
            max_offers,
            peers: Mutex::default(),
        })
    }

    /// Shows `ask` what `address` did lately; `None` if there is no room for another one.
    fn with<T>(&self, address: IpAddr, ask: impl FnOnce(&mut Peer, Instant) -> T) -> Option<T> {
        let address = holder(address);
        let now = Instant::now();
        let mut peers = self.peers.lock();
        if !peers.contains_key(&address) && peers.len() >= MAX_ADDRESSES {
            peers.retain(|_, peer| {
                peer.forget(now);
                !peer.is_idle()
            });
            if peers.len() >= MAX_ADDRESSES {
                return None;
            }
        }
        let peer = peers.entry(address).or_default();
        peer.forget(now);
        Some(ask(peer, now))
    }

    /// Whether `address` may make another offer now; counts it if so.
    pub(crate) fn may_offer(&self, address: IpAddr) -> bool {
        let count = |peer: &mut Peer, now| {
            let allowed = peer.offers.len() < self.max_offers;
            if allowed {
                peer.offers.push_back(now);
            }
            allowed
        };
        self.with(address, count).unwrap_or(false)
    }

    /// Whether `address` may ask something else now; counts it if so.
    #[cfg(feature = "discovery")]
    pub(crate) fn may_ask(&self, address: IpAddr) -> bool {
        let count = |peer: &mut Peer, now| {
            let (asked, _) = peer.requests.get_or_insert((0, now));
            let allowed = *asked < MAX_REQUESTS;
            *asked += u32::from(allowed);
            allowed
        };
        self.with(address, count).unwrap_or(false)
    }

    /// Lets `address` open a connection, unless it has too many.
    #[cfg(feature = "endpoint")]
    pub(crate) fn connect(self: &Arc<Self>, address: IpAddr) -> Option<PeerConnection> {
        let count = |peer: &mut Peer, _| {
            let allowed = peer.connections < MAX_CONNECTIONS;
            peer.connections += usize::from(allowed);
            allowed
        };
        self.with(address, count)?.then(|| PeerConnection {
            peers: self.clone(),
            address,
        })
    }
}

/// An open connection of one address.
#[cfg(feature = "endpoint")]
pub(crate) struct PeerConnection {
    peers: Arc<Peers>,
    pub(crate) address: IpAddr,
}

#[cfg(feature = "endpoint")]
impl PeerConnection {
    pub(crate) fn may_offer(&self) -> bool {
        self.peers.may_offer(self.address)
    }
}

#[cfg(feature = "endpoint")]
impl Drop for PeerConnection {
    fn drop(&mut self) {
        let address = holder(self.address);
        let mut peers = self.peers.peers.lock();
        let Some(peer) = peers.get_mut(&address) else {
            return;
        };
        peer.connections -= 1;
        peer.forget(Instant::now());
        if peer.is_idle() {
            peers.remove(&address);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[cfg(feature = "endpoint")]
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
    async fn an_address_has_a_number_of_offers_in_a_window() {
        let peers = Peers::new(2);
        let offer = |from: &str| peers.may_offer(address(from));
        assert!(offer("2001:db8::1"));
        assert!(offer("2001:db8::2"), "the same customer");
        assert!(!offer("2001:db8::3"));
        assert!(offer("2001:db8:0:1::1"), "another one");
        tokio::time::advance(OFFER_WINDOW).await;
        assert!(offer("2001:db8::3"));
    }

    #[cfg(feature = "discovery")]
    #[tokio::test(start_paused = true)]
    async fn questions_are_counted_apart_from_offers() {
        let peers = Peers::new(1);
        let asker = address("192.0.2.1");
        for _ in 0..MAX_REQUESTS {
            assert!(peers.may_ask(asker));
        }
        assert!(!peers.may_ask(asker));
        assert!(peers.may_offer(asker));
        assert!(peers.may_ask(address("192.0.2.2")));
        tokio::time::advance(OFFER_WINDOW).await;
        assert!(peers.may_ask(asker));
    }
}
