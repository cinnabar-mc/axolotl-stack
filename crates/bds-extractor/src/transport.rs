//! The transports the tools join a server over.
//!
//! BDS 1.26.51 is recorded over RakNet and stays so; BDS 1.26.71 speaks only
//! NetherNet, joined through the HTTP signaling at its `server-port`
//! (measured: `docs/research/nethernet-bds-1.26.71.md`).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use clap::ValueEnum;
use jolyne::stream::transport::{NetherNetTransport, RakNetTransport};
use p384::SecretKey;
use tokio_nethernet::{
    Message, NetherNetDialer, NetherNetDialerConfig, NetherNetStream, TransportConfig,
    endpoint::Client, identity::Identity,
};

/// How long a connection may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// `--transport` of the tools.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum TransportKind {
    /// UDP at the server's port (BDS up to 1.26.51).
    #[default]
    Raknet,
    /// WebRTC, offered to the HTTP signaling at the server's port.
    Nethernet,
}

/// Connects over RakNet, from `local` when given.
pub async fn raknet(addr: SocketAddr, local: Option<IpAddr>) -> Result<RakNetTransport> {
    let config = tokio_raknet::transport::RaknetStreamConfig {
        local_addr: local.map(|ip| SocketAddr::new(ip, 0)),
        ..Default::default()
    };
    let connecting = tokio_raknet::RaknetStream::connect_with_config(addr, config);
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .context("RakNet connection timeout")??;
    Ok(RakNetTransport::new(stream))
}

/// Connects over NetherNet, only from `local` when given. `login_key` is the
/// key that signs the login: the offer has to name the same one.
pub async fn nethernet(
    addr: SocketAddr,
    local: Option<IpAddr>,
    login_key: &SecretKey,
) -> Result<NetherNetTransport> {
    let stream = dial(addr, local, login_key).await?;
    Ok(NetherNetTransport::with_addr(stream, addr))
}

async fn dial(
    addr: SocketAddr,
    local: Option<IpAddr>,
    login_key: &SecretKey,
) -> Result<NetherNetStream> {
    // BDS has its game port at the machine's own addresses, not at the
    // loopback one, where a server of ours may be instead: offer both.
    let config = NetherNetDialerConfig {
        connection_timeout: CONNECT_TIMEOUT,
        transport: TransportConfig {
            addresses: local.map(|ip| vec![ip]),
            include_loopback: addr.ip().is_loopback(),
            resolve_mdns: false,
            ..TransportConfig::default()
        },
        identity: Some(Arc::new(Identity::generate_client(
            login_key.clone().into(),
        )?)),
        ..NetherNetDialerConfig::default()
    };
    NetherNetDialer::connect_with_signaling(Client::new(), config)
        .dial(format!("http://{addr}"))
        .await
        .with_context(|| format!("NetherNet connection to {addr}"))
}

/// What a server answers over NetherNet to `RequestNetworkSettings` with
/// `protocol`: its first message, as it came. Needs no codec of that
/// protocol.
pub async fn ask_network_settings(addr: SocketAddr, protocol: i32) -> Result<Bytes> {
    use futures::{SinkExt, StreamExt};
    let key = SecretKey::random(&mut p384::elliptic_curve::rand_core::OsRng);
    let mut stream = dial(addr, None, &key).await?;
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
