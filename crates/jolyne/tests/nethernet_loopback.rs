//! End-to-end over real NetherNet (WebRTC data channels on IPv4 loopback,
//! in-process signaling): the listener admits a client, both run the whole
//! join, and a packet crosses each way.

#![cfg(all(feature = "server", feature = "client", feature = "nethernet"))]

use std::net::SocketAddr;
use std::time::Duration;

use async_trait::async_trait;
use jolyne::stream::NetherNetTransport;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::valentine::{McpePacketName, TextPacket};
use jolyne::{
    BedrockListener, BedrockListenerConfig, BedrockStream, Client, ClientConfig, JolyneError,
    WorldTemplate,
};
use p384::SecretKey;
use tokio::sync::{Mutex, mpsc};
use tokio_nethernet::identity::Identity;
use tokio_nethernet::{
    NetherNetDialer, NetherNetDialerConfig, NetherNetListener, NetherNetListenerConfig, Signal,
    Signaling, SignalingChannel, TransportConfig,
};

/// One side of an in-memory signaling pipe.
struct Local {
    id: &'static str,
    sender: mpsc::Sender<Signal>,
    receiver: Mutex<Option<mpsc::Receiver<Signal>>>,
}

#[async_trait]
impl Signaling for Local {
    async fn signal(&self, mut signal: Signal) -> anyhow::Result<()> {
        signal.network_id = self.id.into();
        self.sender.send(signal).await?;
        Ok(())
    }
    fn network_id(&self) -> String {
        self.id.into()
    }
    fn disable_trickle_ice(&self) -> bool {
        true
    }
    fn requires_identity(&self) -> bool {
        false
    }
}

#[async_trait]
impl SignalingChannel for Local {
    async fn take_signal_receiver(&self) -> Option<mpsc::Receiver<Signal>> {
        self.receiver.lock().await.take()
    }
}

/// A real loopback transport with in-process signaling.
fn peers(offer: Option<SecretKey>) -> (NetherNetListener, NetherNetDialer) {
    let (to_server, server_rx) = mpsc::channel(16);
    let (to_client, client_rx) = mpsc::channel(16);
    let raw = NetherNetListener::bind_with_signaling(
        Local {
            id: "1",
            sender: to_client,
            receiver: Mutex::new(Some(server_rx)),
        },
        NetherNetListenerConfig {
            transport: TransportConfig::loopback_v4(),
            allow_identityless_client: true,
            ..Default::default()
        },
    );
    let dialer = NetherNetDialer::connect_with_signaling(
        Local {
            id: "2",
            sender: to_server,
            receiver: Mutex::new(Some(client_rx)),
        },
        NetherNetDialerConfig {
            transport: TransportConfig::loopback_v4(),
            allow_identityless_server: true,
            identity: offer.map(|key| Identity::generate_client(key.into()).unwrap().into()),
            ..Default::default()
        },
    );

    (raw, dialer)
}

#[tokio::test]
async fn send_probe_tracks_backpressure_without_driving_the_stream() {
    use jolyne::stream::Transport;
    use jolyne::stream::transport::Transmit;
    use std::pin::Pin;
    use std::task::Context;

    let (mut listener, dialer) = peers(None);
    let (client, server) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(dialer.dial("1".into()), listener.accept())
    })
    .await
    .unwrap();
    let _client = client.unwrap();
    let mut server = NetherNetTransport::new(server.unwrap());
    let probe = server.send_queue_probe().expect("NetherNet queue probe");
    let mut cx = Context::from_waker(std::task::Waker::noop());
    let mut transport = Pin::new(&mut server);
    assert!(transport.as_mut().poll_send_ready(&mut cx).is_ready());
    // No yield on this single-thread runtime: the peer cannot acknowledge the batch.
    let payload = bytes::Bytes::from(vec![1; 2 * 1024 * 1024]);
    let size = payload.len();
    transport
        .as_mut()
        .start_send(Transmit {
            payload,
            reliable: true,
        })
        .unwrap();
    assert!(transport.as_mut().poll_send_ready(&mut cx).is_pending());
    assert!(probe.queued_bytes() >= size);
    assert_eq!(probe.round_trip(), transport.latency());
}

/// A client whose offer is signed with `offer` (`None`: no identity, as on
/// the local network) logs in with `login`; how that ends for the server.
async fn join(offer: Option<SecretKey>, login: SecretKey) -> Result<(), JolyneError> {
    let (raw, dialer) = peers(offer);
    // DTLS encrypts NetherNet. The default setting changes nothing.
    let mut listener = BedrockListener::from_listener(
        raw,
        BedrockListenerConfig {
            online_mode: false,
            ..Default::default()
        },
    );
    let key = SecretKey::random(&mut rand::thread_rng());
    let server = tokio::spawn(async move {
        let stream = listener.accept().await.unwrap();
        let (mut play, _) = stream
            .accept_join_sequence(&WorldTemplate::default(), &key)
            .await?;
        while !play
            .recv_packet_raw()
            .await
            .unwrap()
            .is(McpePacketName::TextPacket)
        {}
        play.send_packet(TextPacket::default().into())
            .await
            .unwrap();
        // Dropping the listener closes its connections: keep it with `play`.
        Ok::<_, JolyneError>((play, listener))
    });

    let client = async {
        let stream = dialer.dial("1".into()).await.unwrap();
        let handshake = BedrockStream::<_, Client, _>::from_transport(
            NetherNetTransport::new(stream),
            ClientConfig::default(),
        )
        .await
        .unwrap();
        let label = SocketAddr::from(([127, 0, 0, 1], 0));
        let mut config = ClientHandshakeConfig::random(label, "Nether");
        config.identity_key = login;
        let (mut client, _) = handshake.join(config).await.ok()?;
        client
            .send_packet(TextPacket::default().into())
            .await
            .unwrap();
        while !client
            .recv_packet_raw()
            .await
            .unwrap()
            .is(McpePacketName::TextPacket)
        {}
        Some(client)
    };
    let (client, server) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(client, server)
    })
    .await
    .expect("join over NetherNet loopback timed out");
    let joined = server.unwrap();
    assert_eq!(client.is_some(), joined.is_ok());
    let (server, _listener) = joined?;
    assert!(server.metrics().packets_in > 0);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_join_over_nethernet_loopback() {
    let key = SecretKey::random(&mut rand::thread_rng());
    join(None, key.clone()).await.unwrap();
    join(Some(key.clone()), key).await.unwrap();
}

/// Whoever has a copy of somebody's login has not the key it was signed with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_of_another_key_than_the_offers_is_refused() {
    let [offer, login] = [(); 2].map(|()| SecretKey::random(&mut rand::thread_rng()));
    let refused = join(Some(offer), login).await;
    assert!(matches!(
        refused,
        Err(JolyneError::Auth(jolyne::error::AuthError::KeyMismatch))
    ));
}
