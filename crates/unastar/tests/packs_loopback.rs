//! End to end over loopback RakNet: a server folder as BDS has it, with a
//! `server.properties` and a world that lists a resource pack, and a client
//! that joins and downloads the pack.
//!
//! Exclusive loopback socket run: take the native lock first
//! (`native-lock.sh acquire items ...`).

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::Duration;

use jolyne::BedrockStream;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::transport::RakNetTransport;
use jolyne::stream::{Client, Handshake};
use unastar::config::UnastarConfig;
use unastar_packs::zip::{Archive, Limits};

const TIMEOUT: Duration = Duration::from_secs(30);
const PACK: &str = "11111111-1111-4111-8111-111111111111";

#[test]
fn a_client_downloads_the_packs_of_the_world() {
    let directory = tempfile::tempdir().unwrap();
    // The runtime keeps worlds, players and packs below the working directory.
    std::env::set_current_dir(directory.path()).unwrap();
    let address: SocketAddr = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    std::fs::write(
        "server.properties",
        "level-name=My world\nonline-mode=false\ntexturepack-required=true\nview-distance=5\n\
         server-port=1\n",
    )
    .unwrap();
    std::fs::write(
        "unastar.toml",
        format!(
            "[server]\ntransport = 'raknet'\nbind_address = '{address}'\n\
             [world.generator]\nkind = 'void_spawn_platform'\nplatform_radius_chunks = 1\n"
        ),
    )
    .unwrap();
    std::fs::create_dir_all("resource_packs/ours/textures").unwrap();
    std::fs::write(
        "resource_packs/ours/manifest.json",
        format!(
            r#"{{"format_version": 2,
                "header": {{"uuid": "{PACK}", "name": "Ours", "version": [1, 2, 3]}},
                "modules": [{{"type": "resources"}}]}}"#
        ),
    )
    .unwrap();
    std::fs::write("resource_packs/ours/textures/a.png", [7; 5000]).unwrap();
    std::fs::create_dir_all("worlds/My world").unwrap();
    std::fs::write(
        "worlds/My world/world_resource_packs.json",
        format!(r#"[{{"pack_id": "{PACK}", "version": [1, 2, 3]}}]"#),
    )
    .unwrap();

    let config = UnastarConfig::load_or_create("unastar.toml").unwrap();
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
        assert!(std::path::Path::new("worlds/My world/db").is_dir());
        assert!(!std::path::Path::new("worlds/default").exists());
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
        let handshake = ClientHandshakeConfig::random(address, "Steve");
        let (client, _game) = tokio::time::timeout(TIMEOUT, client.join(handshake))
            .await
            .expect("join in time")
            .expect("the client joins with the pack");
        assert!(client.resource_packs_required());
        let [pack] = client.resource_packs() else {
            panic!("one pack");
        };
        assert_eq!(pack.offer.name(), format!("{PACK}_1.2.3"));
        let archive = Archive::open("pack", &pack.content, &Limits::default()).unwrap();
        let texture = archive.read("textures/a.png", 5000).unwrap().unwrap();
        assert_eq!(texture, [7; 5000]);
        server_task.abort();
    });
}
