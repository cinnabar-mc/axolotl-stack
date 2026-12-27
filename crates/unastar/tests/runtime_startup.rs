//! Startup owns process-wide registries, so exercise a retry in its own test binary.
use std::fs;
use std::path::Path;
use std::sync::Arc;

use jolyne::valentine::bedrock::codec::BedrockCodec;
use serde_json::json;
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
    let invalid = json!({"format_version":"1.20.0","minecraft:entity":{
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

/// A separate process owns the base registries for each startup attempt.
async fn launch(root: &Path, java: &str, generator: &str) -> std::process::Output {
    use std::{process::Stdio, time::Duration};
    use tokio::io::AsyncWriteExt;

    fs::write(
        root.join("unastar.toml"),
        format!(
            r#"{java}
[server]
bind_address = "127.0.0.1:0"
bind_address_v6 = ""
online_mode = false
[world.generator]
{generator}
seed = 42
"#
        ),
    )
    .unwrap();
    fs::create_dir_all(root.join("definitions/biomes")).unwrap();
    fs::write(
        root.join("definitions/biomes/plains.json"),
        json!({"minecraft:biome":{
            "description":{"identifier":"minecraft:plains"},
            "components":{"minecraft:tags":{"tags":["overworld"]},
                          "minecraft:climate":{"temperature":0.5,"downfall":0.5}}
        }})
        .to_string(),
    )
    .unwrap();
    let mut server = tokio::process::Command::new(env!("CARGO_BIN_EXE_unastar"))
        .current_dir(root)
        .env_remove("UNASTAR_CONFIG")
        .env_remove("UNASTAR_JAVA_SERVER_JAR")
        .env_remove("UNASTAR_TEST_PACK")
        .env("UNASTAR_DATA_DIR", root)
        .env("UNASTAR_BDS_DIR", root)
        .env("UNASTAR_JAVA_DATA_DIR", root)
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    server
        .stdin
        .take()
        .unwrap()
        .write_all(b"stop\n")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(120), server.wait_with_output())
        .await
        .expect("server did not stop")
        .unwrap()
}

#[tokio::test]
async fn runtime_overworld_and_bedrock_reject_missing_java_inputs() {
    for (setting, path) in [
        ("java_server_jar", "missing.jar"),
        ("java_data_dir", "missing-data"),
    ] {
        for generator in [
            "kind = 'runtime_overworld'",
            "kind = 'bedrock'\nbds_dir = '.'",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let output = launch(dir.path(), &format!("{setting} = '{path}'"), generator).await;
            assert!(!output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(path),
                "{output:?}"
            );
        }
    }
}

#[cfg(not(feature = "bedrock-worldgen"))]
#[tokio::test]
async fn bedrock_starts_with_base_packs_and_java_terrain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("noise_settings")).unwrap();
    fs::write(
        root.join("noise_settings/overworld.json"),
        json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
            "sea_level":63,
            "noise_router":{"final_density":{"type":"minecraft:y_clamped_gradient",
                "from_y":0,"to_y":160,"from_value":1,"to_value":-1}}
        })
        .to_string(),
    )
    .unwrap();

    let entities = root.join("behavior_packs/vanilla_1.26.70/entities");
    fs::create_dir_all(&entities).unwrap();
    fs::write(
        entities.join("frostbite.json"),
        json!({"format_version":"1.26.70","minecraft:entity":{
            "description":{"identifier":"minecraft:frostbite"},
            "components":{"minecraft:can_stand_on_brittle_ice":{}, "minecraft:health":{"value":21}}
        }})
        .to_string(),
    )
    .unwrap();

    let output = launch(root, "", "kind = 'bedrock'").await;
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Server ready"),
        "{output:?}"
    );
    assert!(root.join("worlds/default/level.dat").exists());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().any(|line| {
            line.contains("warning:")
                && line.contains("vanilla_1.26.70/entities:frostbite.json")
                && line.contains("minecraft:can_stand_on_brittle_ice")
        }),
        "{stderr}"
    );
}
