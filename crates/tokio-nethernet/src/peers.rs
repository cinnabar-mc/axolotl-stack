//! What one address may ask of a signaling that anybody can reach.
//!
//! An offer costs a session until its data channels open or its deadline passes, and all
//! peers share the listener's places for those. So that one address never has them all,
//! it gets a number of offers in the time such a place can be held. Whatever else is
//! answered is counted as well, because an answer goes where the question says it is from.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::time::Instant;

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
const MAX_REQUESTS: usize = 120;
/// How many times what a /64 may an IPv6 site may, a /48: whoever has one can be in 65,536
/// of the former. Three quarters of a listener's negotiations, so others still get in.
const SITE_SHARE: usize = 3;
/// Addresses kept in mind; a new one is refused beyond that.
const MAX_ADDRESSES: usize = 16_384;

/// A network whose addresses are one peer: its address and the length of its prefix.
pub type Network = (IpAddr, u8);

/// Whom `address` counts for, and how many times what one peer may that one may: an IPv4
/// address for itself, an IPv6 one for its /64 and its /48.
pub fn networks(address: IpAddr) -> Vec<(Network, usize)> {
    match address.to_canonical() {
        IpAddr::V6(v6) => [(64, 1), (48, SITE_SHARE)]
            .map(|(prefix, share)| {
                let network = v6.to_bits() & (u128::MAX << (128 - prefix));
                let network = Ipv6Addr::from_bits(network).into();
                ((network, prefix as u8), share)
            })
            .to_vec(),
        v4 => vec![((v4, 32), 1)],
    }
}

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
    peers: Mutex<HashMap<Network, Peer>>,
}

impl Peers {
    pub(crate) fn new(max_offers: usize) -> Arc<Self> {
        Arc::new(Self {
            max_offers,
            peers: Mutex::default(),
        })
    }

    /// Counts something `address` asks, if it may, given what it did lately and how many
    /// times the usual it may; so for each of its networks. Not if there is no room to
    /// keep it in mind.
    fn take(
        &self,
        address: IpAddr,
        may: impl Fn(&Peer, usize) -> bool,
        count: impl Fn(&mut Peer, Instant),
    ) -> bool {
        let networks = networks(address);
        let now = Instant::now();
        let mut peers = self.peers.lock();
        let new = networks
            .iter()
            .filter(|(network, _)| !peers.contains_key(network))
            .count();
        if peers.len() + new > MAX_ADDRESSES {
            peers.retain(|_, peer| {
                peer.forget(now);
                !peer.is_idle()
            });
            if peers.len() + networks.len() > MAX_ADDRESSES {
                return false;
            }
        }
        let allowed = networks.iter().all(|(network, share)| {
            peers.get_mut(network).is_none_or(|peer| {
                peer.forget(now);
                may(peer, *share)
            })
        });
        if allowed {
            for (network, _) in networks {
                count(peers.entry(network).or_default(), now);
            }
        }
        allowed
    }

    /// Whether `address` may make another offer now; counts it if so.
    pub(crate) fn may_offer(&self, address: IpAddr) -> bool {
        self.take(
            address,
            |peer, share| peer.offers.len() < self.max_offers * share,
            |peer, now| peer.offers.push_back(now),
        )
    }

    /// Whether `address` may ask something else now; counts it if so.
    #[cfg(feature = "discovery")]
    pub(crate) fn may_ask(&self, address: IpAddr) -> bool {
        self.take(
            address,
            |peer, share| {
                let asked = peer.requests.map_or(0, |(asked, _)| asked);
                (asked as usize) < MAX_REQUESTS * share
            },
            |peer, now| peer.requests.get_or_insert((0, now)).0 += 1,
        )
    }

    /// Lets `address` open a connection, unless it has too many.
    #[cfg(feature = "endpoint")]
    pub(crate) fn connect(self: &Arc<Self>, address: IpAddr) -> Option<PeerConnection> {
        let taken = self.take(
            address,
            |peer, share| peer.connections < MAX_CONNECTIONS * share,
            |peer, _| peer.connections += 1,
        );
        taken.then(|| PeerConnection {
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
        let now = Instant::now();
        let mut peers = self.peers.peers.lock();
        for (network, _) in networks(self.address) {
            let Some(peer) = peers.get_mut(&network) else {
                continue;
            };
            peer.connections -= 1;
            peer.forget(now);
            if peer.is_idle() {
                peers.remove(&network);
            }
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
        // They are at one site, which may three times as much.
        assert!(offer("2001:db8:0:1::1"));
        assert!(offer("2001:db8:0:2::1"));
        assert!(offer("2001:db8:0:3::1"));
        assert!(!offer("2001:db8:0:4::1"), "the site");
        assert!(offer("2001:db8:1::1"), "another site");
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
