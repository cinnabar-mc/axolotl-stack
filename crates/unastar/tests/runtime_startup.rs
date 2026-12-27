//! Startup owns process-wide registries, so exercise a retry in its own test binary.
use std::fs;
use std::sync::Arc;

use jolyne::valentine::bedrock::codec::BedrockCodec;
use unastar::registry::cameras::Cameras;
use unastar::world::WorldConfig;
use unastar::{UnastarConfig, UnastarServer};

#[tokio::test]
async fn rejected_pack_can_be_replaced_after_an_early_camera_lookup() {
    let world = tempfile::tempdir().unwrap();
    let bad = tempfile::tempdir().unwrap();
    let good = tempfile::tempdir().unwrap();
    let mut config = UnastarConfig {
        world: WorldConfig::void_spawn_platform(1),
        ..Default::default()
    };
    config.server.level_name = world.path().join("world").to_string_lossy().into_owned();
    config.players.data_dir = world.path().join("players");
    let mut camera = Cameras::vanilla().join_packets().0.clone();
    camera.camera_presets.presets[0].pos_x = Some(18.5);
    let mut bytes = Vec::new();
    camera.encode(&mut bytes).unwrap();
    fs::write(good.path().join("camera_presets.bin"), bytes).unwrap();

    let entities = bad.path().join("entities");
    fs::create_dir(&entities).unwrap();
    let invalid = serde_json::json!({"format_version":"1.20.0","minecraft:entity":{
        "description":{"identifier":"minecraft:player"},"components":{}
    }});
    fs::write(entities.join("player.json"), invalid.to_string()).unwrap();
    config.server.data_dir = Some(bad.path().to_owned());
    let error = UnastarServer::new(Arc::new(config.clone()))
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("player.json"), "{error}");

    config.server.data_dir = Some(good.path().to_owned());
    let _server = UnastarServer::new(Arc::new(config)).await.unwrap();
    assert_eq!(Cameras::vanilla().join_packets().0, &camera);
}
