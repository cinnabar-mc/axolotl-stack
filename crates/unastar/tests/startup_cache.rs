//! What a start keeps for the next one, seen from outside: whole server processes.
use std::fs;
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

use serde_json::json;
use tokio::io::AsyncWriteExt;

const SPAWN: &str = "worlds/.unastar-cache/spawn";

/// A world of one biome on a slope of density, whose surface is at half of `top`.
fn inputs(root: &Path, top: i32) {
    let write = |path: &str, value: serde_json::Value| {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    };
    write(
        "definitions/biomes/plains.json",
        json!({"minecraft:biome":{
            "description":{"identifier":"minecraft:plains"},
            "components":{"minecraft:tags":{"tags":["overworld"]},
                          "minecraft:climate":{"temperature":0.5,"downfall":0.5}}
        }}),
    );
    write(
        "noise_settings/overworld.json",
        json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
            "sea_level":63,
            "noise_router":{"final_density":{"type":"minecraft:y_clamped_gradient",
                "from_y":0,"to_y":top,"from_value":1,"to_value":-1}}
        }),
    );
    fs::write(
        root.join("unastar.toml"),
        "[server]\nbind_address = \"127.0.0.1:0\"\nbind_address_v6 = \"\"\nonline_mode = false\n\
         [world.generator]\nkind = \"bedrock\"\nseed = 42\n",
    )
    .unwrap();
}

/// Starts the server in `root` and stops it as soon as it is ready.
async fn start(root: &Path, cache: Option<&Path>) -> Output {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_unastar"));
    command
        .current_dir(root)
        .env_remove("UNASTAR_CONFIG")
        .env_remove("UNASTAR_JAVA_SERVER_JAR")
        .env_remove("UNASTAR_TEST_PACK")
        .env_remove("UNASTAR_CACHE_DIR")
        .env("UNASTAR_DATA_DIR", root)
        .env("UNASTAR_BDS_DIR", root)
        .env("UNASTAR_JAVA_DATA_DIR", root)
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cache) = cache {
        command.env("UNASTAR_CACHE_DIR", cache);
    }
    let mut server = command.spawn().unwrap();
    let mut console = server.stdin.take().unwrap();
    console.write_all(b"stop\n").await.unwrap();
    let output = tokio::time::timeout(Duration::from_secs(120), server.wait_with_output())
        .await
        .expect("server did not stop")
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(log.contains("Server ready"), "{output:?}");
    output
}

fn complains(output: &Output) -> bool {
    String::from_utf8_lossy(&output.stdout).contains("Cannot keep startup data")
}

#[tokio::test]
async fn a_start_keeps_the_spawn_until_its_inputs_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    inputs(root, 160);
    start(root, None).await;
    let first = fs::read(root.join(SPAWN)).unwrap();
    let height = |file: &[u8]| i32::from_le_bytes(file[file.len() - 8..][..4].try_into().unwrap());
    assert_eq!(height(&first), 80);
    assert_eq!(
        fs::read_dir(root.join("worlds/.unastar-cache"))
            .unwrap()
            .count(),
        1,
        "no parts are left"
    );

    // The file is not written again, so its time stays.
    let modified = || fs::metadata(root.join(SPAWN)).unwrap().modified().unwrap();
    let before = modified();
    start(root, None).await;
    assert_eq!(modified(), before);

    inputs(root, 224);
    start(root, None).await;
    assert_eq!(height(&fs::read(root.join(SPAWN)).unwrap()), 112);
}

#[tokio::test]
async fn no_cache_can_stop_a_start() {
    // A damaged one is made anew.
    let damaged = async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        inputs(root, 160);
        fs::create_dir_all(root.join("worlds/.unastar-cache")).unwrap();
        fs::write(root.join(SPAWN), "damaged").unwrap();
        assert!(!complains(&start(root, None).await));
        assert!(fs::read(root.join(SPAWN)).unwrap().len() > 12);
    };
    // One that cannot be written, whoever runs the server, costs a line in the log.
    let unwritable = async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        inputs(root, 160);
        let file = root.join("unastar.toml");
        assert!(complains(&start(root, Some(&file.join("cache"))).await));
        assert!(!root.join("worlds/.unastar-cache").exists());
    };
    // An empty variable turns it off.
    let off = async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        inputs(root, 160);
        assert!(!complains(&start(root, Some(Path::new(""))).await));
        assert!(!root.join("worlds/.unastar-cache").exists());
    };
    // And another folder takes the place of the default one.
    let elsewhere = async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        inputs(root, 160);
        start(root, Some(&root.join("elsewhere/cache"))).await;
        assert!(root.join("elsewhere/cache/spawn").exists());
        assert!(!root.join("worlds/.unastar-cache").exists());
    };
    tokio::join!(damaged, unwritable, off, elsewhere);
}
