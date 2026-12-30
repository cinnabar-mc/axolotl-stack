//! Endpoint status updates and player admission over NetherNet loopback.

#![cfg(all(feature = "server", feature = "client", feature = "endpoint"))]

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use jolyne::listener::RawListener;
use jolyne::status::{ServerStatus, StaticStatus};
use jolyne::stream::NetherNetTransport;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::valentine::{PlayStatusPacketStatus, TextPacket};
use jolyne::{BedrockListener, BedrockListenerConfig, BedrockStream, JolyneError, WorldTemplate};
use p384::SecretKey;

/// Reads the published status over HTTP.
async fn status(addr: SocketAddr) -> tokio_nethernet::endpoint::Status {
    tokio_nethernet::endpoint::Client::new()
        .status(&format!("http://{addr}"))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn listener_advertises_status_and_enforces_max_players() {
    let mut listener = BedrockListener::bind_endpoint(
        "127.0.0.1:0".parse().unwrap(),
        BedrockListenerConfig {
            online_mode: false,
            max_players: 1,
            status: Some(Arc::new(StaticStatus::new("Test MOTD", "Sub"))),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let initial = status(addr).await;
    assert_eq!(initial.server_name, "Test MOTD");
    assert_eq!((initial.player_count, initial.max_player_count), (0, 1));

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
        listener.refresh_status().await.unwrap();
        (first, second, status(addr).await, listener)
    });

    let join = |name: &'static str| async move {
        let identity = ClientHandshakeConfig::random(addr, name);
        BedrockStream::connect(&identity)
            .await?
            .join(identity)
            .await
    };
    let (mut first, _) = join("First").await.unwrap();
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

    let (first_server, second_server, published, _listener) =
        tokio::time::timeout(Duration::from_secs(10), server)
            .await
            .unwrap()
            .unwrap();
    let mut first_server = first_server.unwrap();
    assert!(matches!(
        second_server.map(|_| ()),
        Err(JolyneError::Refused(_))
    ));
    assert_eq!((published.player_count, published.max_player_count), (1, 1));
    loop {
        let packet = first_server.recv_packet_raw().await.unwrap();
        if packet.is(jolyne::valentine::McpePacketName::TextPacket) {
            break;
        }
    }
}

/// A limit changed while the server runs shows in the server list without a
/// join, a leave or the periodic refresh.
#[tokio::test]
async fn a_new_player_limit_is_advertised() {
    let mut listener = BedrockListener::bind_endpoint(
        "127.0.0.1:0".parse().unwrap(),
        BedrockListenerConfig {
            online_mode: false,
            max_players: 1,
            status_refresh: Duration::from_secs(3600),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let slots = listener.player_slots();
    // Nobody connects: waiting for a connection publishes what changed.
    let addr = listener.local_addr().unwrap();
    let mut wait_for = async |max| {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::select! {
                    result = listener.accept() => panic!("unexpected accept: {:?}", result.err()),
                    published = status(addr) => {
                        if (published.player_count, published.max_player_count) == (0, max) {
                            break;
                        }
                    }
                }
            }
        })
        .await
        .expect("updated player limit");
    };
    wait_for(1).await;
    slots.set_max(5);
    wait_for(5).await;
}

#[tokio::test]
async fn quiet_endpoint_keeps_its_address_without_publishing_status() {
    let handler = tokio_nethernet::endpoint::HandlerConfig::default()
        .serve_at("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = handler.local_addr().unwrap();
    let listener = BedrockListener::nethernet()
        .endpoint(handler, Default::default())
        .quiet()
        .bind()
        .await
        .unwrap();
    assert_eq!(listener.local_addr(), Some(addr));
    listener.refresh_status().await.unwrap();
    assert!(
        tokio_nethernet::endpoint::Client::new()
            .status(&format!("http://{addr}"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn custom_listener_receives_status_and_advertised_ports() {
    type Published = (usize, Option<(u16, u16)>);
    #[derive(Default)]
    struct Custom(Mutex<Vec<Published>>);

    impl RawListener for Custom {
        type Transport = NetherNetTransport;

        fn poll_accept(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Transport>> {
            Poll::Pending
        }

        fn local_addr(&self) -> Option<SocketAddr> {
            None
        }

        fn publish_status(
            &self,
            status: &ServerStatus,
            ports: Option<(u16, u16)>,
        ) -> Result<(), JolyneError> {
            self.0.lock().unwrap().push((status.max_players, ports));
            Ok(())
        }
    }

    let mut listener = BedrockListener::from_listener(Custom::default(), Default::default());
    listener.player_slots().set_max(4);
    listener.refresh_status().await.unwrap();
    listener.advertise_ports(19140, 19141);
    listener.player_slots().set_max(5);
    listener.refresh_status().await.unwrap();
    assert_eq!(
        *listener.inner().0.lock().unwrap(),
        [(4, None), (5, Some((19140, 19141)))]
    );
}
