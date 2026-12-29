//! Places for connections nobody has proven anything about yet.
//!
//! Connecting costs a stranger nothing, so whoever has not logged in takes no player's
//! place: it waits here, for as long as its login takes. There are more places than most
//! servers have players, one address has a small share of them, and when all are taken a
//! newcomer gets the oldest place of the address that holds the most. So nobody can keep
//! the others out by connecting and saying nothing.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

use crate::peers::{Network, networks};
use parking_lot::Mutex;
use tokio::sync::Notify;

/// Places at least, however few players the server takes. Each costs up to 17 MiB while a
/// login is read (docs/decisions/0078-bound-inbound-memory-by-decoded-size.md).
const MIN_PLACES: usize = 32;
/// Places one IPv4 address or IPv6 /64 may hold; an IPv6 /48 three times that. A login
/// takes about a second, so a household gets in at once.
const SHARE: usize = 8;

/// The places of one server, whatever its transports ([module](self)).
pub struct Newcomers {
    places: usize,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    next: u64,
    /// In the order they came.
    newcomers: Vec<Waiting>,
}

struct Waiting {
    id: u64,
    networks: Vec<Network>,
    /// Told when its place goes to somebody else.
    displaced: Arc<Notify>,
}

/// A place; given back when dropped.
pub struct Newcomer {
    all: Arc<Newcomers>,
    id: u64,
    displaced: Arc<Notify>,
}

impl Newcomers {
    /// For a server that takes `max_players`.
    pub fn new(max_players: u32) -> Arc<Self> {
        Arc::new(Self {
            places: MIN_PLACES.max(max_players as usize),
            held: Mutex::default(),
        })
    }

    /// A place for a connection from `address`, unless that has its share. This machine
    /// itself has no share: a proxy on it brings everybody.
    pub fn admit(self: &Arc<Self>, address: IpAddr) -> Option<Newcomer> {
        let shares = networks(address);
        let mut held = self.held.lock();
        let mut count: HashMap<Network, usize> = HashMap::new();
        for network in held.newcomers.iter().flat_map(|waiting| &waiting.networks) {
            *count.entry(*network).or_default() += 1;
        }
        let of = |network: &Network| count.get(network).copied().unwrap_or(0);
        let local = address.to_canonical().is_loopback();
        if !local
            && shares
                .iter()
                .any(|(network, share)| of(network) >= SHARE * share)
        {
            return None;
        }
        if held.newcomers.len() >= self.places {
            // The first of those that hold the most, which is the oldest.
            let most = |waiting: &Waiting| waiting.networks.iter().map(of).max();
            let most = held.newcomers.iter().map(most).max()?;
            let at = held
                .newcomers
                .iter()
                .position(|waiting| waiting.networks.iter().map(of).max() == most)?;
            held.newcomers.remove(at).displaced.notify_one();
        }
        let id = held.next;
        held.next += 1;
        let displaced = Arc::new(Notify::new());
        held.newcomers.push(Waiting {
            id,
            networks: shares.into_iter().map(|(network, _)| network).collect(),
            displaced: displaced.clone(),
        });
        Some(Newcomer {
            all: self.clone(),
            id,
            displaced,
        })
    }
}

impl Newcomers {
    /// How many wait now.
    pub fn waiting(&self) -> usize {
        self.held.lock().newcomers.len()
    }
}

impl Newcomer {
    /// Completes when the place went to somebody else.
    pub async fn displaced(&self) {
        self.displaced.notified().await;
    }
}

impl Drop for Newcomer {
    fn drop(&mut self) {
        let mut held = self.all.held.lock();
        held.newcomers.retain(|waiting| waiting.id != self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt as _;

    /// Whether its place went to somebody else, which it is told once.
    fn gone(newcomer: &Newcomer) -> bool {
        newcomer.displaced().now_or_never().is_some()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn an_address_has_a_share() {
        let all = Newcomers::new(1);
        let admit = |text: &str| all.admit(ip(text));
        let mut held: Vec<_> = (0..SHARE).map(|_| admit("192.0.2.1").unwrap()).collect();
        assert!(admit("192.0.2.1").is_none());
        assert!(admit("::ffff:192.0.2.1").is_none(), "the same address");
        assert!(admit("192.0.2.2").is_some());
        held.pop();
        held.extend(admit("192.0.2.1"));
        assert_eq!(held.len(), SHARE);
        // An IPv6 /64 is one, and the /48 around it is no way out.
        let all = Newcomers::new(200);
        let site: Vec<_> = (0..100)
            .filter_map(|n| all.admit(ip(&format!("2001:db8:0:{n:x}::1"))))
            .collect();
        assert_eq!(site.len(), 3 * SHARE);
        assert!(all.admit(ip("2001:db8:1::1")).is_some());
        // A proxy on this machine brings everybody from one address.
        let local: Vec<_> = (0..100)
            .filter_map(|_| all.admit(ip("127.0.0.1")))
            .collect();
        assert_eq!(local.len(), 100);
    }

    /// However many addresses a stranger has, the next one gets in.
    #[test]
    fn a_full_house_makes_room_at_the_cost_of_who_holds_the_most() {
        let all = Newcomers::new(1);
        let honest = all.admit(ip("198.51.100.1")).unwrap();
        let strangers: Vec<_> = (0..MIN_PLACES - 1)
            .map(|n| all.admit(ip(&format!("192.0.2.{}", n / SHARE))).unwrap())
            .collect();
        let next = all.admit(ip("198.51.100.2")).expect("room is made");
        assert_eq!(all.held.lock().newcomers.len(), MIN_PLACES);
        assert!(!gone(&honest) && !gone(&next));
        let displaced: Vec<_> = strangers.iter().map(gone).collect();
        assert_eq!(displaced.iter().filter(|gone| **gone).count(), 1);
        assert!(
            displaced[0],
            "the oldest of the first that has a whole share"
        );
        drop((honest, next, strangers));
        assert!(all.held.lock().newcomers.is_empty());
    }
}
