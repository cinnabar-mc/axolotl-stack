//! End-to-end over real RakNet loopback: listener admission (`max_players`),
//! status advertisement, a full client join, and what a server connection that is not
//! read holds.

#![cfg(all(feature = "server", feature = "client", feature = "raknet"))]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use jolyne::status::StaticStatus;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::valentine::{PlayStatusPacketStatus, TextPacket};
use jolyne::{BedrockListener, BedrockListenerConfig, BedrockStream, JolyneError, WorldTemplate};
use p384::SecretKey;

/// RakNet cannot prove the client's key, so online mode without Bedrock
/// encryption (replayable logins) is refused when binding.
#[tokio::test]
async fn online_raknet_listener_requires_encryption() {
    let result = BedrockListener::raknet()
        .addr("127.0.0.1:0")
        .config(BedrockListenerConfig {
            online_mode: true,
            encryption_enabled: false,
            ..Default::default()
        })
        .bind()
        .await;
    assert!(matches!(
        result,
        Err(JolyneError::Auth(
            jolyne::error::AuthError::OnlineModeRequiresEncryption
        ))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn listener_advertises_status_and_enforces_max_players() {
    let mut listener = BedrockListener::raknet()
        .addr("127.0.0.1:0")
        .config(BedrockListenerConfig {
            online_mode: false,
            max_players: 1,
            status: Some(Arc::new(StaticStatus::new("Test MOTD", "Sub"))),
            ..Default::default()
        })
        .bind()
        .await
        .unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let pong = String::from_utf8(listener.inner().get_advertisement()).unwrap();
    assert!(
        pong.starts_with("MCPE;Test MOTD;2259;1.26.70;0;1;"),
        "{pong}"
    );
    let guid = listener.inner().guid();
    assert!(
        pong.contains(&format!(";{guid};")),
        "pong GUID matches RakNet: {pong}"
    );

    let key = SecretKey::random(&mut rand::thread_rng());
    let server = tokio::spawn(async move {
        let mut joined = Vec::new();
        for _ in 0..2 {
            let stream = listener.accept().await.unwrap();
            let key = key.clone();
            joined.push(tokio::spawn(async move {
                stream
                    .accept_join_sequence(&WorldTemplate::default(), &key)
                    .await
                    .map(|(play, _)| play)
            }));
        }
        let first = joined.remove(0).await.unwrap();
        let second = joined.remove(0).await.unwrap();
        let pong = String::from_utf8(listener.inner().get_advertisement()).unwrap();
        (first, second, pong)
    });

    let join = |name: &'static str| async move {
        let stream = BedrockStream::connect(addr).await?;
        stream.join(ClientHandshakeConfig::random(addr, name)).await
    };
    let (mut first, _) = join("First").await.unwrap();
    assert!(
        first.latency().is_some(),
        "RakNet RTT measured during the join"
    );
    first
        .send_packet(TextPacket::default().into())
        .await
        .unwrap();
    let refused = join("Second").await.map(|_| ()).unwrap_err();
    assert!(
        matches!(
            refused,
            JolyneError::LoginRefused(PlayStatusPacketStatus::LoginFailedServerFullSubClient)
        ),
        "{refused}"
    );

    let (first_server, second_server, pong) = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .unwrap()
        .unwrap();
    let mut first_server = first_server.unwrap();
    assert!(matches!(
        second_server.map(|_| ()),
        Err(JolyneError::Refused(_))
    ));
    assert!(
        pong.contains(";1;1;"),
        "player count refreshed on join: {pong}"
    );
    loop {
        let packet = first_server.recv_packet_raw().await.unwrap();
        if packet.is(jolyne::valentine::McpePacketName::TextPacket) {
            break;
        }
    }
}

/// A connection that says nothing, or stops after its login, is no player: it does not fill
/// a server for one, and is gone when its first packet does not come.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_connection_takes_no_players_slot() {
    let mut listener = BedrockListener::raknet()
        .addr("127.0.0.1:0")
        .config(BedrockListenerConfig {
            online_mode: false,
            max_players: 1,
            first_packet_timeout: Duration::from_millis(1500),
            ..Default::default()
        })
        .bind()
        .await
        .unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let slots = listener.player_slots();
    let key = SecretKey::random(&mut rand::thread_rng());
    let server = tokio::spawn(async move {
        let mut ended = Vec::new();
        for _ in 0..2 {
            let stream = listener.accept().await.unwrap();
            let key = key.clone();
            ended.push(tokio::spawn(async move {
                let template = WorldTemplate::default();
                let joined = stream.accept_join_sequence(&template, &key).await;
                joined.map(|(play, _)| play)
            }));
        }
        (ended, listener)
    });
    let started = std::time::Instant::now();
    // Without the game's client, which asks for the settings as it connects.
    let _silent = tokio_raknet::RaknetStream::connect(addr).await.unwrap();
    let client = BedrockStream::connect(addr).await.unwrap();
    assert_eq!(slots.count(), 0, "nobody has logged in");
    let player = client.join(ClientHandshakeConfig::random(addr, "Player"));
    let _player = player.await.unwrap();
    let (mut ended, _listener) = server.await.unwrap();
    let silent = tokio::time::timeout(Duration::from_secs(10), ended.remove(0));
    let silent = silent.await.expect("closed").unwrap();
    assert!(matches!(
        silent.map(|_| ()),
        Err(JolyneError::Protocol(
            jolyne::error::ProtocolError::Timeout(jolyne::error::HandshakePhase::NetworkSettings)
        ))
    ));
    assert!(started.elapsed() >= Duration::from_millis(1400));
    let play = ended.remove(0).await.unwrap().unwrap();
    assert_eq!(slots.count(), 1);
    drop(play);
    assert_eq!(slots.count(), 0);
}

/// A limit changed while the server runs shows in the server list without a
/// join, a leave or the periodic refresh.
#[tokio::test]
async fn a_new_player_limit_is_advertised() {
    let mut listener = BedrockListener::raknet()
        .addr("127.0.0.1:0")
        .config(BedrockListenerConfig {
            online_mode: false,
            max_players: 1,
            status_refresh: Duration::from_secs(3600),
            ..Default::default()
        })
        .bind()
        .await
        .unwrap();
    let slots = listener.player_slots();
    // Nobody connects: waiting for a connection publishes what changed.
    let mut wait_for = async |numbers: &str| {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let accepting = listener.accept();
                let _ = tokio::time::timeout(Duration::from_millis(20), accepting).await;
                let pong = String::from_utf8(listener.inner().get_advertisement()).unwrap();
                if pong.contains(numbers) {
                    break;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the pong never named {numbers}"));
    };
    wait_for(";0;1;").await;
    slots.set_max(5);
    wait_for(";0;5;").await;
}

/// A server connection nobody reads from (a session waiting for room) keeps what its
/// client sends up to `max_inbound_bytes`; over it the client is disconnected, however
/// few messages it sent. Many small messages stay readable, in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unread_messages_are_bounded_by_bytes() {
    use tokio_raknet::protocol::reliability::Reliability;
    use tokio_raknet::transport::{Message, RaknetListenerConfig};
    use tokio_raknet::{RaknetListener, RaknetStream};

    const LIMIT: usize = 256 * 1024;
    let mut listener = RaknetListener::bind_with_config(
        "127.0.0.1:0".parse().unwrap(),
        RaknetListenerConfig {
            max_inbound_bytes: LIMIT,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let address = listener.local_addr();
    // Always the game batch's ID: others, such as 0xa0 and 0xc0, are RakNet's own.
    let message = |index: u32, len: usize| {
        let mut payload = vec![0; len];
        payload[0] = 0xfe;
        payload[1..5].copy_from_slice(&index.to_le_bytes());
        Message::new(payload).reliability(Reliability::ReliableOrdered)
    };

    let mut client = RaknetStream::connect(address).await.unwrap();
    let mut server = listener.accept().await.unwrap();
    for index in 0..300u32 {
        client.send_encoded(message(index, 200)).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    for index in 0..300u32 {
        let received = tokio::time::timeout(Duration::from_secs(5), server.recv_message())
            .await
            .expect("every message was kept")
            .expect("the connection is open")
            .expect("the connection is open");
        assert_eq!(received.id, 0xfe);
        assert_eq!(received.payload[..4], index.to_le_bytes());
    }

    // Read messages no longer count: this one alone is under the limit.
    client.send_encoded(message(0, 200 * 1024)).await.unwrap();
    // This one is not, with the first still unread.
    client.send_encoded(message(0, 200 * 1024)).await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(_)) = client.recv_message().await {}
    });
    ended.await.expect("the client is disconnected");
}
