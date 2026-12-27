//! Where the server takes players.
//!
//! `server.bind_address` must open, or the server does not start. The others are further
//! doors to the same server: one for IPv6 (`server.bind_address_v6`), and, for clients
//! that look for servers on the local network, the default ports when its own are others
//! (`server.lan_visibility`). One that cannot be opened is said in the log and left out.
//!
//! That is RakNet. With `server.transport = "nethernet"`, the default since clients of
//! 1.26.70 speak nothing else, there is one TCP port instead, where clients ask and offer
//! over HTTP, and UDP ports that the players share; discovery on the local network has a
//! UDP port of its own.
//!
//! What holds for one holds for all, because they have it in common: the login and what
//! it asks for, the player limit and the number shown ([`PlayerSlots`]), the gate, the
//! roster and the accounts (`super::runtime`). The memory for received bytes is shared
//! out among them. The limits for each address of a peer are each listener's own. When the
//! first door ends, the server does; without another one it goes on.
//!
//! BDS 1.26.51 describes the first two settings in its `server.properties`. Not measured,
//! and in docs/research/verification-backlog.md: what BDS does with a port that is taken,
//! and whether it lets players in at the default ports or only answers there. Here they
//! get in: a client may join at the port that answered it.
//!
//! # NetherNet
//!
//! DTLS encrypts it, so the game's own encryption is off, and the key of a login is proven
//! by the signature of the client's offer. Offers from the local network may come without
//! one, and nothing else proves the key then: a server for signed-in players refuses such
//! a login and says to join by address (`super::connect`).
//!
//! `server.bind_address` is where the HTTP port is, as `server-ip` is on BDS. The UDP ports
//! are on every address of the machine, because clients offer none of 127.0.0.1 and take
//! none. A server whose HTTP port only this machine reaches has them hear this machine
//! alone: what comes from elsewhere is dropped before anything looks at it, and without an
//! offer over HTTP there is no session it could be for.
//!
//! The port for the local network listens to neighbours alone ([`LanGuard`]), because the
//! source of a datagram can be forged. At both ports a client is checked at the address
//! it offered from, whatever addresses its offer names.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};

use jolyne::listener::PlayerSlots;
use jolyne::{BedrockListener, BedrockListenerConfig, JolyneError};
use p384::SecretKey;
use tokio_nethernet::discovery::{DiscoveryListenerConfig, LanGuard};
use tokio_nethernet::endpoint::HandlerConfig;
use tokio_nethernet::{
    NetherNetListener, NetherNetListenerConfig, SharedPorts, TransportConfig, UdpPorts,
};
use tokio_raknet::RaknetListener;
use tracing::{info, warn};

use crate::config::{ServerConfigFile, ServerTransport};
use crate::network::inbound;

/// The ports at which clients look for servers on the local network, IPv4 and IPv6.
const LAN_PORTS: [u16; 2] = [19132, 19133];

type Listener = BedrockListener<RaknetListener>;

/// The open doors of a server. One of the two lists is empty.
pub(super) struct Doors {
    pub raknet: Vec<Listener>,
    pub nethernet: Vec<BedrockListener<NetherNetListener>>,
    /// Where the first one is.
    pub address: SocketAddr,
    /// What the players of all of them count in.
    pub slots: PlayerSlots,
}

/// A door besides the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Further {
    address: SocketAddr,
    what: &'static str,
}

const V6: &str = "IPv6 players";
const LAN: &str = "clients on the local network";

/// The doors besides `first`: for IPv6 players at `v6`, and with `lan` at the default
/// ports of every address other machines reach.
fn further(first: SocketAddr, v6: Option<SocketAddrV6>, lan: bool) -> Vec<Further> {
    let v6 = v6.map(|address| Further {
        address: address.into(),
        what: V6,
    });
    let own: Vec<SocketAddr> = std::iter::once(first)
        .chain(v6.map(|further| further.address))
        .collect();
    let at_default = own.iter().filter_map(|address| {
        let ip = address.ip();
        let port = LAN_PORTS[usize::from(ip.is_ipv6())];
        // One that only this machine reaches is not where others ask.
        let found = |own: &SocketAddr| {
            own.port() == port && own.is_ipv6() == ip.is_ipv6() && reaches_out(own.ip())
        };
        let needed = lan && reaches_out(ip) && !own.iter().any(found);
        needed.then_some(Further {
            address: SocketAddr::new(ip, port),
            what: LAN,
        })
    });
    let mut further: Vec<Further> = v6.into_iter().chain(at_default).collect();
    further.dedup_by_key(|further| further.address);
    further
}

/// Whether other machines reach what listens at `ip`.
fn reaches_out(ip: IpAddr) -> bool {
    !ip.to_canonical().is_loopback()
}

/// Opens every door `server` asks for. Clients know a NetherNet server by `key`.
pub(super) async fn bind(
    server: &ServerConfigFile,
    key: &SecretKey,
    config: BedrockListenerConfig,
) -> Result<Doors, Box<dyn std::error::Error>> {
    let first: SocketAddr = server.bind_address.parse().map_err(|error| {
        format!(
            "`server.bind_address` is no address: {}: {error}",
            server.bind_address
        )
    })?;
    match server.transport {
        ServerTransport::RakNet => bind_raknet(server, first, config).await,
        ServerTransport::NetherNet => {
            bind_nethernet(server, NetherNet::new(server, first), key, config).await
        }
    }
}

async fn bind_raknet(
    server: &ServerConfigFile,
    first: SocketAddr,
    config: BedrockListenerConfig,
) -> Result<Doors, Box<dyn std::error::Error>> {
    // Checked when the configuration was read.
    let v6 = server.bind_address_v6.parse().ok();
    let further = further(first, v6, server.lan_visibility);
    let doors = 1 + further.len();

    let first = open(first, false, doors, config.clone()).await?;
    let slots = first.player_slots();
    let port = |listener: &Listener| listener.local_addr().map_or(0, |address| address.port());
    let v4_port = port(&first);
    let mut v6_port = v4_port;
    let mut listeners = vec![first];
    for Further { address, what } in further {
        match open(address, true, doors, config.clone()).await {
            Ok(mut listener) => {
                info!(%address, "Listening for {what}");
                listener.share_player_slots(slots.clone());
                if what == V6 {
                    v6_port = port(&listener);
                }
                listeners.push(listener);
            }
            Err(error) => warn!(%address, %error, "Not listening for {what}"),
        }
    }
    for listener in &mut listeners {
        listener.advertise_ports(v4_port, v6_port);
        listener.refresh_status().await?;
    }
    let address = listeners[0].inner().local_addr();
    Ok(Doors {
        raknet: listeners,
        nethernet: Vec::new(),
        address,
        slots,
    })
}

/// The port at which clients look for NetherNet servers on the local network.
const NETHERNET_LAN_PORT: u16 = tokio_nethernet::discovery::DEFAULT_PORT;

/// The largest offer: many times what clients send.
const MAX_OFFER_BYTES: usize = 64 * 1024;

fn http() -> HandlerConfig {
    HandlerConfig {
        max_offer_size: MAX_OFFER_BYTES,
        ..HandlerConfig::default()
    }
}

/// Where a NetherNet server is, and for whom.
pub(super) struct NetherNet {
    /// The HTTP port.
    pub first: SocketAddr,
    /// The UDP port for clients on the local network.
    pub lan: Option<u16>,
    /// The addresses its players' UDP ports are on.
    pub udp: TransportConfig,
    /// Whether those ports hear this machine alone.
    pub here_only: bool,
}

impl NetherNet {
    /// What `server` says, with HTTP at `first`.
    fn new(server: &ServerConfigFile, first: SocketAddr) -> Self {
        let out = reaches_out(first.ip());
        Self {
            first,
            lan: (server.lan_visibility && out).then_some(NETHERNET_LAN_PORT),
            // Every address of the machine, whatever the one of the HTTP port, as on BDS.
            udp: TransportConfig {
                // Tools of ours do come by 127.0.0.1.
                include_loopback: !out,
                udp4: true,
                udp6: first.is_ipv6() || !server.bind_address_v6.is_empty(),
                // Clients send no names to look up, and this would open a port for them.
                resolve_mdns: false,
                ..TransportConfig::default()
            },
            here_only: !out,
        }
    }
}

/// Opens the ports of a NetherNet server: HTTP, the UDP ports its players share and, if it
/// is to be found on the local network, the one for that.
pub(super) async fn bind_nethernet(
    server: &ServerConfigFile,
    NetherNet {
        first,
        lan,
        udp,
        here_only,
    }: NetherNet,
    key: &SecretKey,
    mut config: BedrockListenerConfig,
) -> Result<Doors, Box<dyn std::error::Error>> {
    // As BDS, one socket for both families where every address is meant.
    let every = first.ip() == IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let both = SocketAddr::from((Ipv6Addr::UNSPECIFIED, first.port()));
    let both = if every && !server.bind_address_v6.is_empty() {
        let opened = http().serve_at(both).await;
        opened
            .inspect_err(|error| warn!(%error, "Not listening for {V6}"))
            .ok()
    } else {
        None
    };
    let takes_v6 = both.is_some() || first.is_ipv6();
    let handler = match both {
        Some(handler) => handler,
        None => http().serve_at(first).await?,
    };
    let address = handler.local_addr().ok_or("the HTTP port has no address")?;

    // Both were checked when the configuration was read.
    let ports = server.udp_ports()?;
    let ports = ports.unwrap_or_else(|| UdpPorts::single(address.port()));
    let shared = SharedPorts::bind(ports, server.public_address()?, udp.clone(), here_only)?;
    let udp_ports = shared.local_addrs();
    if here_only {
        info!(
            ?udp_ports,
            "Only this machine can join. Its players' UDP ports are open on the machine's own \
             addresses all the same, because clients never use {}, and drop what comes from \
             elsewhere. If a firewall asks, joining from this machine works whatever the answer",
            first.ip()
        );
    } else {
        info!(?udp_ports, "Listening for players");
    }
    let nethernet = NetherNetListenerConfig {
        stream_config: inbound::nethernet_config(),
        transport: TransportConfig {
            shared: Some(shared),
            ..udp
        },
        // Clients keep the keys of servers they trust.
        identity_key: Some(key.into()),
        ..NetherNetListenerConfig::default()
    };

    // The offer proves the key, and DTLS encrypts.
    config.encryption_enabled = false;
    let door = BedrockListener::nethernet().endpoint(handler, nethernet.clone());
    let door = match server.lan_visibility {
        true => door,
        false => door.quiet(),
    };
    let door = door.config(config.clone()).bind().await?;
    let slots = door.player_slots();
    let mut doors = vec![door];
    if let Some(port) = lan {
        // A question to everybody only reaches a socket on every address, so this is
        // one, and the guard keeps to the network of `first`.
        let ip: IpAddr = match takes_v6 {
            _ if first.ip().is_loopback() => first.ip(),
            true => Ipv6Addr::UNSPECIFIED.into(),
            false => Ipv4Addr::UNSPECIFIED.into(),
        };
        let address = SocketAddr::new(ip, port);
        let guard = LanGuard {
            interface: (!first.ip().is_unspecified()).then(|| first.ip()),
            ..LanGuard::default()
        };
        let discovery = DiscoveryListenerConfig {
            guard: Some(guard),
            ..DiscoveryListenerConfig::default()
        };
        let opened = BedrockListener::nethernet()
            .lan_with(address.to_string(), discovery, nethernet)
            .config(config)
            .bind()
            .await;
        match opened {
            Ok(mut listener) => {
                info!(%address, "Listening for {LAN}");
                listener.share_player_slots(slots.clone());
                listener.refresh_status().await?;
                doors.push(listener);
            }
            Err(error) => warn!(%address, %error, "Not listening for {LAN}"),
        }
    }
    Ok(Doors {
        raknet: Vec::new(),
        nethernet: doors,
        address,
        slots,
    })
}

async fn open(
    address: SocketAddr,
    only_v6: bool,
    doors: usize,
    config: BedrockListenerConfig,
) -> Result<Listener, JolyneError> {
    let mut raknet = inbound::raknet_config(doors);
    raknet.only_v6 = only_v6;
    BedrockListener::raknet()
        .addr(address.to_string())
        .config(config)
        .raknet_config(raknet)
        .bind()
        .await
}

#[cfg(test)]
pub(crate) mod tests;
