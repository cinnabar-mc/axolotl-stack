//! Which doors the server opens, and what they have in common.

use super::*;
use jolyne::status::StaticStatus;
use std::sync::Arc;

fn addresses(first: &str, v6: &str, lan: bool) -> Vec<(String, &'static str)> {
    let first = first.parse().unwrap();
    further(first, v6.parse().ok(), lan)
        .iter()
        .map(|further| (further.address.to_string(), further.what))
        .collect()
}

#[test]
fn the_default_ports_are_opened_beside_others_where_somebody_can_ask() {
    let door = |address: &str, what| (address.to_owned(), what);
    // Its own ports are the default ones.
    let v6 = [door("[::]:19133", V6)];
    assert_eq!(addresses("0.0.0.0:19132", "[::]:19133", true), v6);
    // Both are others.
    assert_eq!(
        addresses("0.0.0.0:19140", "[::]:19141", true),
        [
            door("[::]:19141", V6),
            door("0.0.0.0:19132", LAN),
            door("[::]:19133", LAN),
        ]
    );
    let v6 = [door("[::]:19141", V6)];
    assert_eq!(addresses("0.0.0.0:19140", "[::]:19141", false), v6);
    // Only this machine reaches them.
    let v6 = [door("[::1]:19141", V6)];
    assert_eq!(addresses("127.0.0.1:19140", "[::1]:19141", true), v6);
    // One address, of either family.
    let lan = [door("192.0.2.1:19132", LAN)];
    assert_eq!(addresses("192.0.2.1:19140", "", true), lan);
    assert_eq!(addresses("[::]:19133", "", true), []);
    // An address of this machine alone with the default port is not where others ask.
    let both = [door("[::]:19141", V6), door("[::]:19133", LAN)];
    assert_eq!(addresses("[::1]:19133", "[::]:19141", true), both);
}

fn config() -> BedrockListenerConfig {
    BedrockListenerConfig {
        online_mode: false,
        max_players: 2,
        status: Some(Arc::new(StaticStatus::new("Doors", "Unastar"))),
        ..BedrockListenerConfig::default()
    }
}

fn server(first: &str, v6: &str) -> ServerConfigFile {
    ServerConfigFile {
        bind_address: first.into(),
        bind_address_v6: v6.into(),
        ..ServerConfigFile::default()
    }
}

/// Whether this machine has IPv6 at all.
pub(crate) fn has_v6() -> bool {
    std::net::UdpSocket::bind("[::1]:0").is_ok()
}

/// Each door shows both ports and everybody who plays, whichever door they took.
#[tokio::test]
async fn all_doors_show_one_server() {
    if !has_v6() {
        return;
    }
    let listeners = bind(&server("127.0.0.1:0", "[::1]:0"), config())
        .await
        .unwrap()
        .raknet;
    let [v4, v6] = &listeners[..] else {
        panic!("{} doors", listeners.len());
    };
    let ports = [v4, v6].map(|listener| listener.local_addr().unwrap().port());
    let shows = |players: u8| {
        for listener in &listeners {
            let pong = String::from_utf8(listener.inner().get_advertisement()).unwrap();
            let fields: Vec<&str> = pong.split(';').collect();
            assert_eq!(fields[1], "Doors");
            assert_eq!(fields[4..6], [&*players.to_string(), "2"], "{pong}");
            let [v4, v6] = ports.map(|port| port.to_string());
            assert_eq!(fields[10..12], [&*v4, &*v6], "{pong}");
        }
    };
    shows(0);
    let first = v6.player_slots().try_acquire().unwrap();
    let _second = v4.player_slots().try_acquire().unwrap();
    assert!(v6.player_slots().try_acquire().is_none(), "one limit");
    drop(first);
    for listener in &listeners {
        listener.refresh_status().await.unwrap();
    }
    shows(1);
}

/// A door that does not open is left out; without the first there is no server.
#[tokio::test]
async fn only_the_first_door_has_to_open() {
    if has_v6() {
        let taken = std::net::UdpSocket::bind("[::1]:0").unwrap();
        let v6 = taken.local_addr().unwrap().to_string();
        let doors = bind(&server("127.0.0.1:0", &v6), config()).await.unwrap();
        assert_eq!(doors.raknet.len(), 1);
    }
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let first = taken.local_addr().unwrap().to_string();
    assert!(bind(&server(&first, ""), config()).await.is_err());
    assert!(bind(&server("nowhere", ""), config()).await.is_err());
}

/// All doors together keep no more received bytes than one did.
#[test]
fn the_doors_share_the_memory_for_received_bytes() {
    for doors in 1..=4 {
        let each = inbound::raknet_config(doors);
        assert!(each.validate().is_ok());
        assert!(each.max_total_inbound_bytes * doors <= inbound::RAKNET_TOTAL_BYTES);
        assert_eq!(each.max_inbound_bytes, inbound::RAKNET_SESSION_BYTES);
    }
}

/// NetherNet has one port for everybody and tells there what RakNet's answer to a ping
/// does; the UDP sockets of its players are where the port is.
#[tokio::test]
async fn nethernet_shows_the_server_at_its_http_port() {
    let server = ServerConfigFile {
        transport: ServerTransport::NetherNet,
        ..server("127.0.0.1:0", "[::1]:0")
    };
    let doors = bind(&server, config()).await.unwrap();
    assert!(doors.raknet.is_empty());
    // Only this machine reaches it: nobody on the network is to find it.
    let [door] = &doors.nethernet[..] else {
        panic!("{} doors", doors.nethernet.len());
    };
    let _player = doors.slots.try_acquire().unwrap();
    door.refresh_status().await.unwrap();
    let client = tokio_nethernet::endpoint::Client::new();
    let url = format!("http://{}", doors.address);
    let status = client.status(&url).await.unwrap();
    assert_eq!(status.server_name, "Doors");
    assert_eq!(status.level_name, "Unastar");
    assert_eq!((status.player_count, status.max_player_count), (1, 2));

    let taken = ServerConfigFile {
        bind_address: doors.address.to_string(),
        ..server
    };
    assert!(bind(&taken, config()).await.is_err(), "the port is taken");
}

#[test]
fn nethernet_players_come_where_the_server_is() {
    let at = |ip: &str, v6| nethernet(ip.parse().unwrap(), v6).transport;
    let local = at("127.0.0.1", false);
    assert_eq!(local.addresses, Some(vec!["127.0.0.1".parse().unwrap()]));
    assert!(local.include_loopback && !local.udp6 && !local.resolve_mdns);
    let every = at("0.0.0.0", true);
    assert_eq!(every.addresses, None);
    assert!(!every.include_loopback && every.udp4 && every.udp6 && !every.resolve_mdns);
}
