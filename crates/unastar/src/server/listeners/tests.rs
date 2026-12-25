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
        .unwrap();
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
        let listeners = bind(&server("127.0.0.1:0", &v6), config()).await.unwrap();
        assert_eq!(listeners.len(), 1);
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
