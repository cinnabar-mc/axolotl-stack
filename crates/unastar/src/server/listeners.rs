//! Where the server takes players.
//!
//! HTTP signaling and optional LAN discovery share one login policy, player limit,
//! roster and set of UDP ports. The HTTP listener must stay open for the server to run.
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

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use jolyne::listener::PlayerSlots;
use jolyne::{BedrockListener, BedrockListenerConfig};
use p384::SecretKey;
use tokio_nethernet::discovery::{DiscoveryListenerConfig, LanGuard};
use tokio_nethernet::endpoint::HandlerConfig;
use tokio_nethernet::{
    NetherNetListener, NetherNetListenerConfig, SharedPorts, TransportConfig, UdpPorts,
};
use tracing::{info, warn};

use crate::config::ServerConfigFile;
use crate::network::inbound;

/// The endpoint and optional LAN discovery listener share one player count.
pub(super) struct Doors {
    pub endpoint: BedrockListener<NetherNetListener>,
    pub lan: Option<BedrockListener<NetherNetListener>>,
    pub address: SocketAddr,
    pub slots: PlayerSlots,
}

const V6: &str = "IPv6 players";
const LAN: &str = "clients on the local network";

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
    let lan = server.lan_visibility && reaches_out(first.ip());
    let nethernet = NetherNet {
        first,
        lan: lan.then_some(NETHERNET_LAN_PORT),
        udp: udp_addresses(server, first),
    };
    bind_nethernet(server, nethernet, key, config).await
}

/// The port at which clients look for NetherNet servers on the local network.
const NETHERNET_LAN_PORT: u16 = tokio_nethernet::discovery::DEFAULT_PORT;

/// Where a NetherNet server is.
pub(super) struct NetherNet {
    /// The HTTP port.
    pub first: SocketAddr,
    /// The UDP port for clients on the local network.
    pub lan: Option<u16>,
    /// The addresses its players' UDP ports are on.
    pub udp: TransportConfig,
}

/// Every address of the machine, whatever the one of the HTTP port, as on BDS.
fn udp_addresses(server: &ServerConfigFile, first: SocketAddr) -> TransportConfig {
    TransportConfig {
        // Tools of ours do come by 127.0.0.1.
        include_loopback: !reaches_out(first.ip()),
        udp4: true,
        udp6: first.is_ipv6() || !server.bind_address_v6.is_empty(),
        // Clients send no names to look up, and this would open a port for them.
        resolve_mdns: false,
        ..TransportConfig::default()
    }
}

/// Opens the ports of a NetherNet server: HTTP, the UDP ports its players share and, if it
/// is to be found on the local network, the one for that.
pub(super) async fn bind_nethernet(
    server: &ServerConfigFile,
    NetherNet { first, lan, udp }: NetherNet,
    key: &SecretKey,
    mut config: BedrockListenerConfig,
) -> Result<Doors, Box<dyn std::error::Error>> {
    // As BDS, one socket for both families where every address is meant.
    let every = first.ip() == IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let both = SocketAddr::from((Ipv6Addr::UNSPECIFIED, first.port()));
    let both = if every && !server.bind_address_v6.is_empty() {
        let opened = HandlerConfig::default().serve_at(both).await;
        opened
            .inspect_err(|error| warn!(%error, "Not listening for {V6}"))
            .ok()
    } else {
        None
    };
    let takes_v6 = both.is_some() || first.is_ipv6();
    let handler = match both {
        Some(handler) => handler,
        None => HandlerConfig::default().serve_at(first).await?,
    };
    let address = handler.local_addr().ok_or("the HTTP port has no address")?;

    // Both were checked when the configuration was read.
    let ports = server.udp_ports()?;
    let ports = ports.unwrap_or_else(|| UdpPorts::single(address.port()));
    let here_only = !reaches_out(first.ip());
    let shared = SharedPorts::bind(ports, server.public_address()?, udp.clone(), here_only)?;
    let ports = match ports.count {
        1 => ports.local.to_string(),
        count => format!("{}-{}", ports.local, ports.local + (count - 1)),
    };
    if here_only {
        info!(
            "Only this machine can join. Its players' UDP port {ports} is open on the machine's \
             own addresses all the same, because clients never use {}, and drops what comes from \
             elsewhere. If a firewall asks, joining from this machine works whatever the answer",
            first.ip()
        );
    } else {
        info!("Players' UDP port {ports} is open on every address of this machine");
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
    let mut discovery_listener = None;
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
                discovery_listener = Some(listener);
            }
            Err(error) => warn!(%address, %error, "Not listening for {LAN}"),
        }
    }
    Ok(Doors {
        endpoint: door,
        lan: discovery_listener,
        address,
        slots,
    })
}

#[cfg(test)]
pub(crate) mod tests;
