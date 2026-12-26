//! End to end over loopback RakNet: console commands send a client to the Nether, the
//! End and back, and it gets the terrain of each; then it disconnects on the loading
//! screen of the Nether and joins again there.
//!
//! Exclusive loopback socket run: take the native lock first
//! (`native-lock.sh acquire items ...`).

use std::net::{SocketAddr, UdpSocket};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use jolyne::BedrockStream;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::transport::RakNetTransport;
use jolyne::stream::{Client, Handshake, Play};
use jolyne::valentine::types::{
    DimensionType, EnumsPlayerActionType, EnumsServerboundLoadingScreenPacketType as Screen,
    EnumsSubChunkPacketPayloadSubChunkRequestResult as Answer,
    SubChunkPacketPayloadSubChunkPosOffset, SubChunkPos,
};
use jolyne::valentine::{
    ChangeDimensionPacket, McpePacket, McpePacketData, PlayerActionPacket,
    ServerboundLoadingScreenPacket, StartGamePacket, SubChunkRequestPacket,
};
use unastar::config::UnastarConfig;
use unastar::server::game::ConsoleCommands;

const TIMEOUT: Duration = Duration::from_secs(60);
const STACK_SIZE: usize = 64 * 1024 * 1024;

type Connection = BedrockStream<Play, Client, RakNetTransport>;

#[test]
fn a_client_travels_and_joins_again_where_it_left() {
    let directory = tempfile::tempdir().unwrap();
    // The runtime keeps worlds, players and plugins below the working directory.
    std::env::set_current_dir(directory.path()).unwrap();
    let port = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let players = directory.path().join("players");
    let mut config = UnastarConfig::default();
    config.server.transport = unastar::config::ServerTransport::RakNet;
    config.server.bind_address = address.to_string();
    config.server.online_mode = false;
    config.server.max_chunk_radius = 2;
    config.world = unastar::world::WorldConfig::void_spawn_platform(1);
    config.players.data_dir = players.clone();
    // Who leaves is written by the next saving pass; the default is a minute away.
    config.autosave.interval_seconds = 1;
    config.validate().expect("test config is valid");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_stack_size(STACK_SIZE)
        .build()
        .unwrap();
    runtime.block_on(async move {
        let (console, lines) = ConsoleCommands::channel();
        let mut server = unastar::server::UnastarServer::new(Arc::new(config))
            .await
            .unwrap();
        server.set_console(lines);
        let _server_task =
            tokio::spawn(async move { server.run().await.map_err(|e| e.to_string()) });
        let scenario = async {
            let identity = ClientHandshakeConfig::random(address, "Traveller");
            let (mut client, game) = join(address, &identity).await;
            assert_eq!(dimension_of(&game), 0);
            // The last packet of the join.
            until(&mut client, |packet| {
                matches!(packet, McpePacketData::AvailableCommandsPacket(_)).then_some(())
            })
            .await;
            for (name, dimension) in [("nether", 1), ("the_end", 2), ("overworld", 0)] {
                travel(&mut client, &console, name, dimension).await;
            }
            // Gone before it has answered.
            send_to(&mut client, &console, "nether").await;
            client.close().await.unwrap();

            // A saving pass has written where the player is once it is gone.
            while !left_in_the_nether(&players) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let (mut client, game) = join(address, &identity).await;
            assert_eq!(dimension_of(&game), 1);
            let at = &game.position;
            assert!(
                (at.x, at.z) == (1.5, 2.5) && (at.y - 18.62).abs() < 0.01,
                "{at:?}"
            );
            let terrain = until(&mut client, |packet| match packet {
                McpePacketData::LevelChunkPacket(chunk) => Some(chunk.dimension_id.value),
                _ => None,
            });
            assert_eq!(terrain.await, 1);
        };
        tokio::time::timeout(TIMEOUT, scenario)
            .await
            .expect("the journey ends in time");
    });
}

async fn join(
    address: SocketAddr,
    identity: &ClientHandshakeConfig,
) -> (Connection, StartGamePacket) {
    loop {
        // Refused while the server starts, and while the account's last session
        // is not saved.
        let connected = BedrockStream::<Handshake, Client, RakNetTransport>::connect(address);
        if let Ok(client) = connected.await
            && let Ok((client, game)) = client.join(identity.clone()).await
        {
            return (client, game.start_game);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn dimension_of(game: &StartGamePacket) -> i32 {
    game.settings.spawn_settings.dimension
}

/// Reads packets until `find` has what it looks for.
async fn until<T>(
    client: &mut Connection,
    mut find: impl FnMut(&McpePacketData) -> Option<T>,
) -> T {
    loop {
        let raw = client.recv_packet_raw().await.expect("connection open");
        if let Ok(packet) = raw.decode()
            && let Some(found) = find(&packet.data)
        {
            return found;
        }
    }
}

async fn say(client: &mut Connection, packet: impl Into<McpePacket>) {
    client.send_packet(packet.into()).await.unwrap();
}

/// Sends the player to another dimension from the console, until its client is told.
async fn send_to(
    client: &mut Connection,
    console: &Sender<String>,
    name: &str,
) -> ChangeDimensionPacket {
    console
        .send(format!("execute in {name} run tp Traveller 1.5 17 2.5"))
        .expect("the server reads its console");
    until(client, |packet| match packet {
        McpePacketData::ChangeDimensionPacket(change) => Some(change.clone()),
        _ => None,
    })
    .await
}

/// To another dimension, as a client goes there.
async fn travel(client: &mut Connection, console: &Sender<String>, name: &str, dimension: i32) {
    let change = send_to(client, console, name).await;
    assert_eq!(change.dimension_id.value, dimension);
    let to = &change.position;
    assert_eq!((to.x, to.y, to.z), (1.5, 17.0, 2.5));

    let screen = |kind| ServerboundLoadingScreenPacket {
        loading_screen_packet_type: kind,
        loading_screen_id: change.loading_screen_id,
    };
    say(client, screen(Screen::Startloadingscreen)).await;
    say(
        client,
        PlayerActionPacket {
            action: EnumsPlayerActionType::Changedimensionack,
            ..Default::default()
        },
    )
    .await;
    say(client, screen(Screen::Endloadingscreen)).await;
    // The server is done too, and the column the player stands in is here. All
    // terrain is of the new dimension by now.
    let (mut done, mut stands) = (false, false);
    until(client, |packet| {
        match packet {
            McpePacketData::PlayerActionPacket(action) => {
                done |= action.action == EnumsPlayerActionType::Changedimensionack;
            }
            McpePacketData::LevelChunkPacket(chunk) => {
                assert_eq!(chunk.dimension_id.value, dimension);
                let at = &chunk.chunk_position;
                stands |= (at.x, at.z) == (0, 0);
            }
            _ => {}
        }
        (done && stands).then_some(())
    })
    .await;
    // Its platform; the same request for another dimension is refused.
    for (dimension, answer) in [
        (dimension, Answer::Success),
        ((dimension + 2) % 3, Answer::Wrongdimension),
    ] {
        say(client, platform(dimension)).await;
        let answered = until(client, |packet| match packet {
            McpePacketData::SubChunkPacket(answer) => {
                Some(answer.sub_chunk_data[0].sub_chunk_request_result)
            }
            _ => None,
        });
        assert_eq!(answered.await, answer);
    }
}

/// Asks for the sub-chunk at y 0 to 15 of the column (0, 0).
fn platform(dimension: i32) -> SubChunkRequestPacket {
    SubChunkRequestPacket {
        dimension_type: DimensionType { value: dimension },
        center_pos: SubChunkPos {
            subchunk_position_x: 0,
            subchunk_position_y: 0,
            subchunk_position_z: 0,
        },
        sub_chunk_position_offset_list: vec![SubChunkPacketPayloadSubChunkPosOffset {
            subchunk_offset_x: 0,
            subchunk_offset_y: 0,
            subchunk_offset_z: 0,
        }],
    }
}

/// Whether a player's last position is in the Nether.
fn left_in_the_nether(players: &Path) -> bool {
    let files = std::fs::read_dir(players).into_iter().flatten().flatten();
    files
        .filter_map(|file| std::fs::read_to_string(file.path()).ok())
        .any(|text| text.lines().any(|line| line.trim() == "dimension = 1"))
}
