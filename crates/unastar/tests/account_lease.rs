//! One session an account, over loopback RakNet: a second login is refused
//! while the first session plays, and once that one left the account joins
//! again, with what the first session was saved with.
//!
//! Exclusive loopback socket run, like `container_loopback.rs`.

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::Duration;

use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::transport::RakNetTransport;
use jolyne::stream::{Client, Handshake, Play};
use jolyne::valentine::*;
use jolyne::{BedrockStream, JolyneError};
use unastar::config::{SpawnLocation, SpawnRule, UnastarConfig};

type ClientPlay = BedrockStream<Play, Client, RakNetTransport>;

const TIMEOUT: Duration = Duration::from_secs(20);
const NAME: &str = "Twice";

/// Log in as `account`; the play stream and the network id of the diamond.
async fn join(address: SocketAddr, account: uuid::Uuid) -> Result<(ClientPlay, i16), JolyneError> {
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
    let mut handshake = ClientHandshakeConfig::random(address, NAME);
    handshake.uuid = account;
    let (client, game) = tokio::time::timeout(TIMEOUT, client.join(handshake))
        .await
        .expect("join in time")?;
    let diamond = game
        .item_registry
        .item_data
        .iter()
        .find(|item| &*item.item_name == "minecraft:diamond")
        .expect("diamond registered")
        .item_id;
    Ok((client, diamond))
}

async fn send(client: &mut ClientPlay, packet: impl Into<McpePacket>) {
    client.send_packet(packet.into()).await.unwrap();
    client.flush().await.unwrap();
}

/// End the join, so that the server shows the player its inventory.
async fn spawn(client: &mut ClientPlay) {
    let radius = RequestChunkRadiusPacket {
        chunk_radius: 2,
        ..Default::default()
    };
    send(client, radius).await;
    send(client, SetLocalPlayerAsInitializedPacket::default()).await;
}

/// Have the console put five diamonds into the player's first slot, as often as it
/// takes: the console finds the player only from the tick on in which it joined.
async fn give(client: &mut ClientPlay, console: &std::sync::mpsc::Sender<String>, diamond: i16) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let command = format!("replaceitem entity {NAME} slot.hotbar 0 minecraft:diamond 5");
    loop {
        console.send(command.clone()).unwrap();
        let shown = tokio::time::timeout(Duration::from_millis(500), shown(client, diamond));
        if let Ok(count) = shown.await {
            assert_eq!(count, 5);
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "no diamonds came");
    }
}

/// How many of `item` the next packet that shows some in the player's own
/// inventory shows.
async fn shown(client: &mut ClientPlay, item: i16) -> u16 {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let shown = match client.recv_packet().await.expect("client receives").data {
                McpePacketData::InventoryContentPacket(content) if content.container_id == 0 => {
                    let slots = content.slots.iter().filter(|slot| slot.id == item);
                    slots.map(|slot| slot.stacksize).sum::<u16>()
                }
                McpePacketData::InventorySlotPacket(slot)
                    if slot.container_id == 0 && slot.item.id == item =>
                {
                    slot.item.stacksize
                }
                _ => 0,
            };
            if shown > 0 {
                return shown;
            }
        }
    })
    .await
    .expect("the inventory in time")
}

#[test]
fn an_account_plays_once_and_comes_back_with_what_it_left_with() {
    let directory = tempfile::tempdir().unwrap();
    std::env::set_current_dir(directory.path()).unwrap();
    let port = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut config = UnastarConfig::default();
    config.server.transport = unastar::config::ServerTransport::RakNet;
    config.server.bind_address = format!("127.0.0.1:{port}");
    config.server.online_mode = false;
    config.server.default_gamemode = unastar::entity::components::GameMode::Survival;
    config.server.max_chunk_radius = 2;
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
        let (console, lines) = unastar::server::game::ConsoleCommands::channel();
        server.set_console(lines);
        let server_task =
            tokio::spawn(async move { server.run().await.map_err(|e| e.to_string()) });
        let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let account = uuid::Uuid::new_v4();
        let (mut first, diamond) = join(address, account).await.expect("the first login");
        spawn(&mut first).await;
        give(&mut first, &console, diamond).await;

        match join(address, account).await {
            Err(JolyneError::Disconnected(refusal)) => assert_eq!(
                refusal.reason,
                EnumsConnectionDisconnectFailReason::Loggedinotherlocation
            ),
            Err(error) => panic!("refused without a word: {error}"),
            Ok(_) => panic!("the account is in the world twice"),
        }

        // Another account may play meanwhile.
        let (other, _) = join(address, uuid::Uuid::new_v4())
            .await
            .expect("another account");
        other.close().await.unwrap();

        // Until the first session is saved the account stays taken.
        first.close().await.unwrap();
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let mut again = loop {
            match join(address, account).await {
                Ok((client, _)) => break client,
                Err(error) => assert!(
                    tokio::time::Instant::now() < deadline,
                    "the account never came free: {error}"
                ),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        spawn(&mut again).await;
        assert_eq!(shown(&mut again, diamond).await, 5);
        server_task.abort();
    });
}
