//! Which addresses are on the networks this machine is on.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use tracing::warn;

/// How long the networks of the machine are believed.
pub(super) const REFRESH: Duration = Duration::from_secs(10);

/// The networks of every interface, or the one at an address. With an IPv6 address, its
/// neighbours' link-local ones on that interface are near too: a client asks from there.
pub(super) struct OnLink {
    interface: Option<IpAddr>,
    networks: RwLock<Vec<Network>>,
    read_at: RwLock<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Network {
    address: IpAddr,
    prefix: u8,
    /// The interface, where the same addresses are on each: link-local IPv6.
    scope: Option<u32>,
}

/// An address of an interface.
struct Local {
    name: String,
    index: Option<u32>,
    address: IpAddr,
    prefix: u8,
}

fn is_link_local(address: IpAddr) -> bool {
    matches!(address, IpAddr::V6(v6) if v6.is_unicast_link_local())
}

impl Network {
    fn contains(self, address: IpAddr, scope: u32) -> bool {
        if self.scope.is_some_and(|ours| scope != 0 && ours != scope) {
            return false;
        }
        // A prefix of nothing says nothing about who is near.
        let same = |ours: u128, theirs: u128, bits: u8| {
            let host = bits.saturating_sub(self.prefix);
            self.prefix > 0 && ours >> host == theirs >> host
        };
        match (self.address, address) {
            (IpAddr::V4(ours), IpAddr::V4(theirs)) => {
                same(ours.to_bits().into(), theirs.to_bits().into(), 32)
            }
            (IpAddr::V6(ours), IpAddr::V6(theirs)) => same(ours.to_bits(), theirs.to_bits(), 128),
            _ => false,
        }
    }
}

impl OnLink {
    pub(super) fn new(interface: Option<IpAddr>) -> Self {
        let found = Self {
            interface,
            networks: RwLock::default(),
            read_at: RwLock::new(Instant::now()),
        };
        found.read();
        found
    }

    /// Reads the networks again if that is some time ago: interfaces come and go.
    pub(super) fn refresh(&self) {
        if self.read_at.read().elapsed() >= REFRESH {
            *self.read_at.write() = Instant::now();
            self.read();
        }
    }

    fn read(&self) {
        if let Some(locals) = locals() {
            *self.networks.write() = chosen(&locals, self.interface);
        }
    }

    pub(super) fn contains(&self, from: SocketAddr) -> bool {
        let address = from.ip().to_canonical();
        let scope = match from {
            SocketAddr::V6(v6) => v6.scope_id(),
            SocketAddr::V4(_) => 0,
        };
        self.networks
            .read()
            .iter()
            .any(|network| network.contains(address, scope))
    }
}

fn locals() -> Option<Vec<Local>> {
    let interfaces = match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces,
        Err(error) => {
            warn!(%error, "The networks of this machine cannot be read");
            return None;
        }
    };
    let locals = interfaces.into_iter().map(|interface| {
        let (address, prefix) = match interface.addr {
            if_addrs::IfAddr::V4(v4) => (v4.ip.into(), v4.prefixlen),
            if_addrs::IfAddr::V6(v6) => (v6.ip.into(), v6.prefixlen),
        };
        Local {
            name: interface.name,
            index: interface.index,
            address,
            prefix,
        }
    });
    Some(locals.collect())
}

/// The interfaces with an IPv6 address of a network: all, or the one that has `only`.
pub(super) fn ipv6_interfaces(only: Option<IpAddr>) -> HashSet<u32> {
    let locals = locals().unwrap_or_default();
    locals
        .iter()
        .filter(|local| local.address.is_ipv6() && !local.address.is_loopback())
        .filter(|local| only.is_none_or(|only| only == local.address))
        .filter_map(|local| local.index)
        .collect()
}

/// The networks at `interface`, or all of them.
fn chosen(locals: &[Local], interface: Option<IpAddr>) -> Vec<Network> {
    let named = |address: IpAddr| {
        let local = locals.iter().find(|local| local.address == address)?;
        address.is_ipv6().then_some(&*local.name)
    };
    let beside = interface.and_then(named);
    locals
        .iter()
        .filter(|local| {
            interface.is_none_or(|interface| interface == local.address)
                || is_link_local(local.address) && beside == Some(&*local.name)
        })
        .map(|local| Network {
            address: local.address,
            prefix: local.prefix,
            scope: local.index.filter(|_| is_link_local(local.address)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_neighbours_are_on_link() {
        let at = |text: &str| -> IpAddr { text.parse().unwrap() };
        let locals = [
            ("lan", 1, "192.168.1.20", 24),
            ("lan", 1, "2001:db8::7", 64),
            ("lan", 1, "fe80::7", 64),
            ("office", 2, "10.4.0.7", 16),
            ("office", 2, "2001:db8:0:9::7", 64),
            ("office", 2, "fe80::8", 64),
            ("tunnel", 3, "172.16.0.9", 32),
            ("tunnel", 3, "198.51.100.1", 0),
        ]
        .map(|(name, index, address, prefix)| Local {
            name: name.into(),
            index: Some(index),
            address: at(address),
            prefix,
        });
        let near = |interface: Option<&str>, address: &str| {
            let on_link = OnLink {
                interface: None,
                networks: RwLock::new(chosen(&locals, interface.map(at))),
                read_at: RwLock::new(Instant::now()),
            };
            // `address%scope`, as a link-local one comes.
            let (address, scope) = address.split_once('%').unwrap_or((address, "0"));
            let mut from = SocketAddr::new(at(address), 7551);
            if let SocketAddr::V6(v6) = &mut from {
                v6.set_scope_id(scope.parse().unwrap());
            }
            on_link.contains(from)
        };
        for neighbour in [
            "192.168.1.255",
            "::ffff:192.168.1.3",
            "10.4.255.1",
            "2001:db8::1:2",
            "fe80::1%1",
            "fe80::1%2",
            "172.16.0.9",
        ] {
            assert!(near(None, neighbour), "{neighbour}");
        }
        for stranger in ["192.168.2.1", "8.8.8.8", "2001:db8:0:1::1", "172.16.0.8"] {
            assert!(!near(None, stranger), "{stranger}");
        }
        assert!(near(Some("10.4.0.7"), "10.4.1.1"));
        assert!(!near(None, "fe80::1%3"), "no link-local address there");
        assert!(near(Some("2001:db8::7"), "fe80::1%1"), "the same interface");
        assert!(!near(Some("2001:db8::7"), "fe80::1%2"), "another one");
        assert!(!near(Some("2001:db8::7"), "192.168.1.3"));
        assert!(!near(Some("192.168.1.20"), "fe80::1%1"), "it takes no IPv6");
        assert!(!near(Some("10.4.0.7"), "192.168.1.3"));
        assert!(
            !near(Some("203.0.113.1"), "192.168.1.3"),
            "no such interface"
        );
    }
}
