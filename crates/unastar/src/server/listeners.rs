//! Where the server takes players.
//!
//! `server.bind_address` must open, or the server does not start. The others are further
//! doors to the same server: one for IPv6 (`server.bind_address_v6`), and, for clients
//! that look for servers on the local network, the default ports when its own are others
//! (`server.lan_visibility`). One that cannot be opened is said in the log and left out.
//!
//! What holds for one holds for all, because they have it in common: the login and what
//! it asks for, the player limit and the number shown ([`PlayerSlots`]), the gate, the
//! roster and the accounts (`super::runtime`). The memory for received bytes is shared
//! out among them. The limits for each address of a peer are each listener's own.
//!
//! BDS 1.26.51 describes both settings in its `server.properties`. Not measured, and in
//! docs/research/verification-backlog.md: what BDS does with a port that is taken, and
//! whether it lets players in at the default ports or only answers there. Here they get
//! in: a client may join at the port that answered it.

use std::net::{IpAddr, SocketAddr, SocketAddrV6};

use jolyne::listener::PlayerSlots;
use jolyne::{BedrockListener, BedrockListenerConfig, JolyneError};
use tokio_raknet::RaknetListener;
use tracing::{info, warn};

use crate::config::ServerConfigFile;
use crate::network::inbound;

/// The ports at which clients look for servers on the local network, IPv4 and IPv6.
const LAN_PORTS: [u16; 2] = [19132, 19133];

type Listener = BedrockListener<RaknetListener>;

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
        let found = |own: &SocketAddr| own.port() == port && own.is_ipv6() == ip.is_ipv6();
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

/// Opens every door `server` asks for. All of them count in the player slots of the
/// first ([`BedrockListener::player_slots`]).
pub(super) async fn bind(
    server: &ServerConfigFile,
    config: BedrockListenerConfig,
) -> Result<Vec<Listener>, Box<dyn std::error::Error>> {
    let first: SocketAddr = server.bind_address.parse().map_err(|error| {
        format!(
            "`server.bind_address` is no address: {}: {error}",
            server.bind_address
        )
    })?;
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
    Ok(listeners)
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

/// The player slots all of `listeners` count in.
pub(super) fn slots(listeners: &[Listener]) -> PlayerSlots {
    let first = listeners.first().expect("the first door is open");
    first.player_slots()
}

#[cfg(test)]
pub(crate) mod tests;
