//! Which doors the server opens, and what they have in common.

#[path = "../../../tests/support/loopback.rs"]
mod loopback;

use super::*;
use jolyne::status::StaticStatus;
use std::sync::Arc;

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

fn key() -> SecretKey {
    SecretKey::random(&mut rand::thread_rng())
}

/// A NetherNet server at a free port of 127.0.0.1, whose UDP port is there as well: a test
/// opens no port a firewall asks about.
pub(crate) fn on_loopback(lan: bool) -> NetherNet {
    NetherNet {
        first: loopback::address(),
        lan: lan.then_some(0),
        udp: TransportConfig::loopback_v4(),
    }
}

/// A busy discovery port must not close the endpoint.
#[tokio::test]
async fn only_the_first_door_has_to_open() {
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let net = NetherNet {
        lan: Some(taken.local_addr().unwrap().port()),
        ..on_loopback(false)
    };
    let doors = bind_nethernet(&server("127.0.0.1:0", ""), net, &key(), config())
        .await
        .unwrap();
    assert!(doors.lan.is_none());
    assert_eq!(doors.endpoint.local_addr(), Some(doors.address));
    assert!(
        bind(&server("nowhere", ""), &key(), config())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn nethernet_shows_the_server_at_its_http_port() {
    let server = server("127.0.0.1:0", "[::1]:0");
    let key = key();
    let doors = bind_nethernet(&server, on_loopback(false), &key, config());
    let doors = doors.await.unwrap();
    assert!(doors.lan.is_none());
    let door = &doors.endpoint;
    let _player = doors.slots.try_acquire().unwrap();
    door.refresh_status().await.unwrap();
    let client = tokio_nethernet::endpoint::Client::new();
    let url = format!("http://{}", doors.address);
    let status = client.status(&url).await.unwrap();
    assert_eq!(status.server_name, "Doors");
    assert_eq!(status.level_name, "Unastar");
    assert_eq!((status.player_count, status.max_player_count), (1, 2));

    let taken = NetherNet {
        first: doors.address,
        ..on_loopback(false)
    };
    let taken = bind_nethernet(&server, taken, &key, config()).await;
    assert!(taken.is_err(), "the port is taken");

    let hidden = ServerConfigFile {
        lan_visibility: false,
        ..server
    };
    let doors = bind_nethernet(&hidden, on_loopback(false), &key, config());
    let doors = doors.await.unwrap();
    doors.endpoint.refresh_status().await.unwrap();
    let url = format!("http://{}", doors.address);
    assert!(client.status(&url).await.is_err(), "an empty answer");
}

/// The players' UDP port has to open, as the HTTP port has to: nobody could play.
#[tokio::test]
async fn a_server_without_its_udp_port_does_not_start() {
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let server = ServerConfigFile {
        udp_ports: taken.local_addr().unwrap().port().to_string(),
        ..server("127.0.0.1:0", "")
    };
    let key = key();
    let failed = bind_nethernet(&server, on_loopback(false), &key, config()).await;
    assert!(failed.is_err());
    drop(taken);
    let opened = bind_nethernet(&server, on_loopback(false), &key, config()).await;
    assert!(opened.is_ok());
}

#[test]
fn nethernet_players_come_to_every_address_of_the_machine() {
    let of = |first: &str, v6: &str| udp_addresses(&server(first, v6), first.parse().unwrap());
    let local = of("127.0.0.1:19132", "[::1]:19133");
    assert_eq!(local.addresses, None);
    assert!(local.include_loopback && local.udp4 && local.udp6 && !local.resolve_mdns);
    let every = of("0.0.0.0:19132", "[::]:19133");
    assert!(!every.include_loopback && every.udp4 && every.udp6);
    assert!(!of("0.0.0.0:19132", "").udp6, "no IPv6 is wanted");
    let one = of("192.0.2.1:19132", "[::1]:19133");
    assert_eq!(one.addresses, None, "that is where HTTP is");
}
