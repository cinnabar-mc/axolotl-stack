//! Tier 1 over NetherNet by address: clients ask and offer over HTTP at a TCP port, as they
//! do with the dedicated server.
//!
//! ```text
//! cargo run -p jolyne --example nethernet_endpoint_server --features endpoint,discovery -- [ADDR=127.0.0.1:19132] [loopback|here|all] [LAN_PORT]
//! ```
//!
//! All players share one UDP port, with the number of the TCP port, as on the dedicated
//! server: on 127.0.0.1 (`loopback`), on the machine's addresses for this machine alone
//! (`here`) or for everybody (`all`, the default). With `LAN_PORT`, 7551 for Minecraft, the
//! server is in the list of local games as well, and a second listener takes those players.

use std::sync::Arc;

use jolyne::status::StaticStatus;
use jolyne::{BedrockListener, BedrockListenerConfig, WorldTemplate};
use p384::SecretKey;
use tokio_nethernet::discovery::{DiscoveryListenerConfig, LanGuard};
use tokio_nethernet::endpoint::HandlerConfig;
use tokio_nethernet::{
    NetherNetListener, NetherNetListenerConfig, SharedPorts, TransportConfig, UdpPorts,
};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let addr = std::env::args().nth(1);
    let addr: std::net::SocketAddr = addr.as_deref().unwrap_or("127.0.0.1:19132").parse()?;
    let whom = std::env::args().nth(2);
    let (policy, here_only) = match whom.as_deref() {
        Some("loopback") => (TransportConfig::loopback_v4(), false),
        whom => (TransportConfig::default(), whom == Some("here")),
    };
    let ports = UdpPorts::single(addr.port());
    let ports = SharedPorts::bind(ports, None, policy.clone(), here_only)?;
    info!(udp = ?ports.local_addrs(), "game port");
    let transport = TransportConfig {
        shared: Some(ports),
        ..policy
    };
    let nethernet = NetherNetListenerConfig {
        transport,
        ..NetherNetListenerConfig::default()
    };
    let config = BedrockListenerConfig {
        // DTLS encrypts.
        encryption_enabled: false,
        online_mode: false,
        status: Some(Arc::new(StaticStatus::new("Jolyne NetherNet", "World"))),
        ..BedrockListenerConfig::default()
    };
    let handler = HandlerConfig::default().serve_at(addr).await?;
    info!(address = ?handler.local_addr(), "listening");
    let listener = BedrockListener::nethernet()
        .endpoint(handler, nethernet.clone())
        .config(config.clone())
        .bind()
        .await?;
    if let Some(port) = std::env::args().nth(3) {
        let discovery = DiscoveryListenerConfig {
            guard: Some(LanGuard::default()),
            ..DiscoveryListenerConfig::default()
        };
        let lan = BedrockListener::nethernet()
            .lan_with(format!("[::]:{port}"), discovery, nethernet)
            .config(config)
            .bind()
            .await?;
        info!(address = ?lan.lan_addr(), "in the list of local games");
        tokio::spawn(serve(lan));
    }
    serve(listener).await
}

async fn serve(mut listener: BedrockListener<NetherNetListener>) -> anyhow::Result<()> {
    let world = Arc::new(WorldTemplate::default());
    let server_key = SecretKey::random(&mut rand::thread_rng());
    loop {
        let stream = listener.accept().await?;
        let (world, server_key) = (world.clone(), server_key.clone());
        tokio::spawn(async move {
            info!("connected");
            match stream.accept_join_sequence(&world, &server_key).await {
                Ok((mut play, login)) => {
                    info!(name = ?login.identity.display_name(), "joined");
                    while play.recv_packet_raw().await.is_ok() {}
                    info!("left");
                }
                Err(error) => warn!(%error, "join failed"),
            }
        });
    }
}
