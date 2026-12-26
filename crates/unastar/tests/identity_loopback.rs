//! End to end over loopback RakNet: a client that calls itself the server's
//! operator, by name and by XUID, in a login nobody signed. A server without
//! online authentication lets it in and gives it nothing.
//!
//! Exclusive loopback socket run: take the native lock first
//! (`native-lock.sh acquire items ...`).

use std::net::{SocketAddr, UdpSocket};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jolyne::BedrockStream;
use jolyne::error::AuthError;
use jolyne::stream::client::{ClientHandshakeConfig, MultiplayerTokenSource};
use jolyne::stream::transport::RakNetTransport;
use jolyne::stream::{Client, Handshake};
use jolyne::valentine::{CommandRequestPacket, McpePacket, McpePacketData};
use unastar::config::{SpawnLocation, SpawnRule, UnastarConfig};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The operator, in the config and in `permissions.json`.
const XUID: &str = "2535400000000001";
const NAME: &str = "Owner";

/// A multiplayer token with the operator's claims and no signature.
struct Forged;

impl MultiplayerTokenSource for Forged {
    fn multiplayer_token<'a>(
        &'a self,
        public_key_der: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = Result<String, AuthError>> + Send + 'a>> {
        let claims = serde_json::json!({
            "cpk": STANDARD.encode(public_key_der),
            "xname": NAME,
            "xid": XUID,
        });
        let token = format!("e30.{}.e30", URL_SAFE_NO_PAD.encode(claims.to_string()));
        Box::pin(async move { Ok(token) })
    }
}

#[test]
fn a_claimed_identity_gives_no_operator_rights() {
    let directory = tempfile::tempdir().unwrap();
    // The runtime keeps worlds, players and server files below the working
    // directory.
    std::env::set_current_dir(directory.path()).unwrap();
    std::fs::write(
        "permissions.json",
        format!(r#"[{{"permission":"operator","xuid":"{XUID}"}}]"#),
    )
    .unwrap();
    let address: SocketAddr = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut config = UnastarConfig::default();
    config.server.transport = unastar::config::ServerTransport::RakNet;
    config.server.bind_address = address.to_string();
    config.server.online_mode = false;
    config.server.max_chunk_radius = 2;
    config.server.operators = vec![XUID.into()];
    config.world = unastar::world::WorldConfig::void_spawn_platform(1);
    config.players.data_dir = directory.path().join("players");
    config.spawn_rules = vec![SpawnRule {
        always_at_location: true,
        location: Some(SpawnLocation::default()),
        ..SpawnRule::default()
    }];
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_stack_size(64 * 1024 * 1024)
        .build()
        .unwrap();
    runtime.block_on(async move {
        let mut server = unastar::server::UnastarServer::new(Arc::new(config))
            .await
            .unwrap();
        let server_task =
            tokio::spawn(async move { server.run().await.map_err(|e| e.to_string()) });
        let mut attempts = 0;
        let client = loop {
            match BedrockStream::<Handshake, Client, RakNetTransport>::connect(address).await {
                Ok(client) => break client,
                Err(_) if attempts < 50 => {
                    attempts += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => panic!("connect: {error}"),
            }
        };
        let handshake = ClientHandshakeConfig::with_xbox_live(
            address,
            p384::SecretKey::random(&mut rand::thread_rng()),
            NAME,
            uuid::Uuid::new_v4(),
            Arc::new(Forged),
        );
        let (mut client, _game) = tokio::time::timeout(TIMEOUT, client.join(handshake))
            .await
            .expect("join in time")
            .expect("a server without online authentication lets anybody in");
        client
            .send_packet(McpePacket::from(CommandRequestPacket {
                command: "/difficulty hard".into(),
                ..Default::default()
            }))
            .await
            .unwrap();
        client.flush().await.unwrap();
        let answer = tokio::time::timeout(TIMEOUT, async {
            loop {
                let packet = client.recv_packet().await.expect("connection open");
                if let McpePacketData::CommandOutputPacket(answer) = packet.data {
                    return answer;
                }
            }
        })
        .await
        .expect("an answer in time");
        let keys: Vec<&str> = answer
            .output
            .output_messages
            .iter()
            .map(|message| &*message.message_id)
            .collect();
        assert_eq!(keys, ["commands.generic.error.permissions"]);
        server_task.abort();
    });
}
