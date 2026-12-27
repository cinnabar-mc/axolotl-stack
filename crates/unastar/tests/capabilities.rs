//! A launcher can query the binary in an empty directory without starting a server.

use serde_json::{Value, json};
use std::process::Command;

#[test]
fn capabilities_need_no_config_and_create_no_files() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_unastar"))
        .arg("--capabilities")
        .current_dir(directory.path())
        .env("UNASTAR_CONFIG", "missing/unastar.toml")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert!(directory.path().read_dir().unwrap().next().is_none());

    let mut generators = vec!["super_flat", "void_spawn_platform", "runtime_overworld"];
    if cfg!(feature = "java-worldgen") {
        generators.push("java");
    }
    if cfg!(feature = "bedrock-worldgen") {
        generators.push("bedrock");
    }
    let actual: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        actual,
        json!({
            "runtime_data": true,
            "protocol": jolyne::PROTOCOL_VERSION,
            "game_version": jolyne::GAME_VERSION,
            "generators": generators,
            "transports": ["raknet", "nethernet"],
        })
    );
    assert_eq!(output.stdout, format!("{actual}\n").as_bytes());
}
