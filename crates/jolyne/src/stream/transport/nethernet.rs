//! NetherNet (WebRTC) adapter over `tokio_nethernet::NetherNetStream`.

use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures::{Sink, Stream};
use tokio_nethernet::{Message, NetherNetError, NetherNetStream};

use super::{Datagram, Framing, Security, Transmit, Transport};

/// A NetherNet connection. Batches carry no `0xFE` prefix and DTLS already
/// encrypts the channel, so the game does not.
pub struct NetherNetTransport {
    stream: NetherNetStream,
    /// WebRTC has no peer socket address; this is a logging label.
    addr: SocketAddr,
}

impl NetherNetTransport {
    /// Signs the HTTP offer with the login key, optionally restricting local ICE candidates.
    #[cfg(feature = "endpoint")]
    pub async fn connect(
        addr: SocketAddr,
        local: Option<std::net::IpAddr>,
        login_key: &p384::SecretKey,
    ) -> Result<Self, crate::JolyneError> {
        use crate::JolyneError;
        use tokio_nethernet::{
            NetherNetDialer, NetherNetDialerConfig, TransportConfig, endpoint::Client,
            identity::Identity,
        };
        let identity =
            Identity::generate_client(login_key.into()).map_err(JolyneError::transport)?;
        let config = NetherNetDialerConfig {
            connection_timeout: std::time::Duration::from_secs(30),
            transport: TransportConfig {
                addresses: local.map(|ip| vec![ip]),
                include_loopback: addr.ip().is_loopback(),
                resolve_mdns: false,
                ..Default::default()
            },
            identity: Some(identity.into()),
            ..Default::default()
        };
        let stream = NetherNetDialer::connect_with_signaling(Client::new(), config)
            .dial(format!("http://{addr}"))
            .await
            .map_err(JolyneError::transport)?;
        Ok(Self::with_addr(stream, addr))
    }

    /// Wraps `stream` with an unspecified (`0.0.0.0:0`) logging address.
    pub fn new(stream: NetherNetStream) -> Self {
        Self::with_addr(stream, SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
    }

    /// Wraps `stream`, reporting `addr` as its peer address for logging.
    pub fn with_addr(stream: NetherNetStream, addr: SocketAddr) -> Self {
        Self { stream, addr }
    }

    /// Returns the underlying NetherNet stream.
    pub fn into_inner(self) -> NetherNetStream {
        self.stream
    }
}

impl Transport for NetherNetTransport {
    type Error = NetherNetError;

    const FRAMING: Framing = Framing::Unprefixed;
    const SECURITY: Security = Security::Transport;

    fn poll_send_ready(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        <NetherNetStream as Sink<Message>>::poll_ready(Pin::new(&mut self.stream), cx)
    }

    fn start_send(mut self: Pin<&mut Self>, message: Transmit) -> Result<(), Self::Error> {
        <NetherNetStream as Sink<Message>>::start_send(
            Pin::new(&mut self.stream),
            Message::new(message.payload, message.reliable),
        )
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        <NetherNetStream as Sink<Message>>::poll_flush(Pin::new(&mut self.stream), cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        <NetherNetStream as Sink<Message>>::poll_close(Pin::new(&mut self.stream), cx)
    }

    fn poll_recv(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Datagram, Self::Error>>> {
        Pin::new(&mut self.stream)
            .poll_next(cx)
            .map(|message| message.map(|message| message.map(|m| Datagram::Contiguous(m.buffer))))
    }

    fn peer_addr(&self) -> SocketAddr {
        self.addr
    }

    fn latency(&self) -> Option<std::time::Duration> {
        self.stream.rtt()
    }

    fn send_queue_probe(&self) -> Option<super::SendQueueProbe> {
        let queue = self.stream.monitor();
        let link = queue.clone();
        Some(
            super::SendQueueProbe::new(move || queue.queued_bytes())
                .with_round_trip(move || link.rtt()),
        )
    }

    fn proven_peer_key(&self) -> Option<p384::PublicKey> {
        self.stream
            .remote_identity()
            .map(|identity| p384::PublicKey::from(&identity.public_key))
    }
}
