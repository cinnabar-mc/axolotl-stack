//! NetherNet HTTP signaling for live captures. Historical recordings are read offline.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use clap::ValueEnum;
use jolyne::stream::NetherNetTransport;
use p384::SecretKey;
use tokio_nethernet::Message;

/// How long a connection may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// `--transport` of the tools.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum TransportKind {
    /// WebRTC with HTTP signaling at the server's port.
    #[default]
    Nethernet,
}

impl TransportKind {
    /// Opens a live capture session using the key that signs the login.
    pub async fn connect(
        self,
        addr: SocketAddr,
        local: Option<IpAddr>,
        login_key: &SecretKey,
    ) -> Result<NetherNetTransport> {
        match self {
            Self::Nethernet => NetherNetTransport::connect(addr, local, login_key)
                .await
                .with_context(|| format!("NetherNet connection to {addr}")),
        }
    }
}

/// What a server answers over NetherNet to `RequestNetworkSettings` with
/// `protocol`: its first message, as it came. Needs no codec of that
/// protocol.
pub async fn ask_network_settings(addr: SocketAddr, protocol: i32) -> Result<Bytes> {
    use futures::{SinkExt, StreamExt};
    let key = SecretKey::random(&mut p384::elliptic_curve::rand_core::OsRng);
    let mut stream = TransportKind::Nethernet
        .connect(addr, None, &key)
        .await?
        .into_inner();
    // Length 6, packet 193, the protocol number (big-endian).
    let mut request = vec![6, 0xc1, 0x01];
    request.extend(protocol.to_be_bytes());
    stream.send(Message::reliable(request.into())).await?;
    let answer = tokio::time::timeout(CONNECT_TIMEOUT, stream.next())
        .await
        .context("no answer to RequestNetworkSettings")?
        .context("closed without an answer")??;
    ensure!(!answer.buffer.is_empty(), "an empty answer");
    Ok(answer.buffer)
}
