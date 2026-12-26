//! The transports the tools join a server over.
//!
//! BDS 1.26.51 is recorded over RakNet and stays so; BDS 1.26.71 speaks only
//! NetherNet, joined through the HTTP signaling at its `server-port`
//! (measured: `docs/research/nethernet-bds-1.26.71.md`).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use bytes::Bytes;
use clap::ValueEnum;
use jolyne::stream::transport::{NetherNetTransport, RakNetTransport};
use p384::{
    SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    pkcs8::EncodePublicKey,
};
use serde_json::json;
use tokio_nethernet::{
    Message, NetherNetDialer, NetherNetDialerConfig, NetherNetStream, TransportConfig,
    endpoint::Client, identity::Identity,
};

/// How long a connection may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// The issuer an offline vanilla client names in its self-signed identity.
const OFFLINE_DOMAIN: &str = "https://authorization.franchise.minecraft-services.net/";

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
        identity: Some(Arc::new(offline_identity(login_key)?)),
        ..NetherNetDialerConfig::default()
    };
    NetherNetDialer::connect_with_signaling(Client::new(), config)
        .dial(format!("http://{addr}"))
        .await
        .with_context(|| format!("NetherNet connection to {addr}"))
}

/// The identity of a client without an account: a token it signed itself,
/// with its public key as base64 DER. BDS refuses the same token with a JWK
/// there, the form servers use.
fn offline_identity(login_key: &SecretKey) -> Result<Identity> {
    let key = SigningKey::from(login_key.clone());
    let public = STANDARD.encode(login_key.public_key().to_public_key_der()?.as_bytes());
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let header = json!({"alg": "ES384", "x5u": public});
    let claims = json!({"cpk": public, "iat": now, "exp": now + 60});
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let signature: Signature = key.sign(signed.as_bytes());
    Ok(Identity {
        private_key: key,
        token: format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes())),
        domain: OFFLINE_DOMAIN.to_owned(),
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use p384::ecdsa::signature::Verifier;

    #[test]
    fn an_offline_identity_names_the_login_key_in_der_and_is_signed_with_it() {
        let login_key = SecretKey::from_slice(&[1; 48]).unwrap();
        let identity = offline_identity(&login_key).unwrap();
        let parts: Vec<&str> = identity.token.split('.').collect();
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        let der = login_key.public_key().to_public_key_der().unwrap();
        assert_eq!(claims["cpk"], STANDARD.encode(der.as_bytes()));
        let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        SigningKey::from(login_key)
            .verifying_key()
            .verify(
                format!("{}.{}", parts[0], parts[1]).as_bytes(),
                &Signature::from_slice(&signature).unwrap(),
            )
            .unwrap();
    }
}
