//! Connections of one listener on one UDP port, over the HTTP endpoint and real sockets.

#![cfg(feature = "endpoint")]

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use p384::ecdsa::SigningKey;
use p384::elliptic_curve::rand_core::OsRng;
use tokio::time::timeout;
use tokio_nethernet::endpoint::{Client, HandlerConfig};
use tokio_nethernet::identity::Identity;
use tokio_nethernet::{
    Message, NetherNetDialer, NetherNetDialerConfig, NetherNetListener, NetherNetListenerConfig,
    NetherNetStream, SharedPorts, TransportConfig, UdpPorts,
};

fn shared() -> SharedPorts {
    for _ in 0..20 {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        let policy = TransportConfig::loopback_v4();
        if let Ok(ports) = SharedPorts::bind(UdpPorts::single(port), None, policy, false) {
            return ports;
        }
    }
    panic!("no port");
}

async fn dial(url: &str) -> NetherNetStream {
    let key = SigningKey::random(&mut OsRng);
    let config = NetherNetDialerConfig {
        transport: TransportConfig::loopback_v4(),
        identity: Some(Identity::generate_server(key, "self").unwrap().into()),
        ..NetherNetDialerConfig::default()
    };
    let dialer = NetherNetDialer::connect_with_signaling(Client::new(), config);
    dialer.dial(url.to_owned()).await.unwrap()
}

async fn echoes(stream: &mut NetherNetStream, text: &str) {
    let sent = Message::reliable(text.to_owned().into());
    stream.send(sent).await.unwrap();
    let answer = timeout(Duration::from_secs(10), stream.next()).await;
    let answer = answer.expect("an answer").expect("open").unwrap();
    assert_eq!(answer.buffer, text.as_bytes());
}

/// Many players at one port: each hears its own, one that leaves takes nothing with it, and
/// the server is the same to all by its key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connections_share_a_port() {
    let handler = HandlerConfig::default()
        .serve_at("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let url = format!("http://{}", handler.local_addr().unwrap());
    let ports = shared();
    let bound = ports.local_addrs();
    assert_eq!(bound.len(), 1);
    let key = SigningKey::random(&mut OsRng);
    let public = *key.verifying_key();
    let config = NetherNetListenerConfig {
        transport: TransportConfig {
            shared: Some(ports.clone()),
            ..TransportConfig::loopback_v4()
        },
        identity_key: Some(key),
        ..NetherNetListenerConfig::default()
    };
    let mut listener = NetherNetListener::bind_with_signaling(handler, config);
    tokio::spawn(async move {
        while let Ok(mut stream) = listener.accept().await {
            tokio::spawn(async move {
                while let Some(Ok(message)) = stream.next().await {
                    if stream.send(message).await.is_err() {
                        break;
                    }
                }
            });
        }
    });

    let all = futures::future::join_all((0..8).map(|_| dial(&url)));
    let mut streams = timeout(Duration::from_secs(20), all).await.unwrap();
    for stream in &streams {
        assert_eq!(stream.remote_identity().unwrap().public_key, public);
    }
    for round in 0..3 {
        for (player, stream) in streams.iter_mut().enumerate() {
            echoes(stream, &format!("player {player}, round {round}")).await;
        }
        streams.pop();
    }
    echoes(&mut dial(&url).await, "one more").await;
    assert_eq!(ports.local_addrs(), bound, "no other socket");
}
