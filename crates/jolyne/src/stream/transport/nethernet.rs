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
    /// Where the peer's offer came from, without a port.
    addr: SocketAddr,
}

impl NetherNetTransport {
    /// Wraps `stream`. Its peer address is where the offer came from, with port 0;
    /// unspecified (`0.0.0.0:0`) if the signaling does not tell.
    pub fn new(stream: NetherNetStream) -> Self {
        let from = stream.offered_from();
        let ip = from.unwrap_or(Ipv4Addr::UNSPECIFIED.into()).to_canonical();
        Self::with_addr(stream, SocketAddr::new(ip, 0))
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
