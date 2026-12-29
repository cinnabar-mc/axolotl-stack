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
        .env("UNASTAR_CACHE_DIR", directory.path().join("cache"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert!(directory.path().read_dir().unwrap().next().is_none());

    let mut generators = vec!["super_flat", "void_spawn_platform", "runtime_overworld"];
    if cfg!(feature = "java-worldgen") {
        generators.push("java");
    }
    generators.push("bedrock");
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

/// Compare with the independent packet recordings without putting their bytes in the test.
#[test]
fn server_does_not_contain_join_captures() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_unastar")).unwrap();
    let member = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bds-extractor/captures");
    for path in [
        "1.26.51/member/join/00030-ItemRegistryPacket.bin",
        "1.26.51/member/join/00041-AvailableActorIdentifiersPacket.bin",
        "1.26.71/member/definitions/00014-JigsawStructureDataPacket.bin",
        "1.26.71/member/join/00015-VoxelShapesPacket.bin",
        "1.26.71/member/join/00044-CameraPresetsPacket.bin",
        "1.26.71/member/join/00045-CameraAimAssistPresetsPacket.bin",
        "1.26.71/member/join/00049-TrimDataPacket.bin",
    ] {
        let bytes = std::fs::read(member.join(path)).unwrap();
        let payload = &bytes[bytes.iter().position(|byte| byte & 128 == 0).unwrap() + 1..];
        assert!(
            !exe.windows(payload.len()).any(|part| part == payload),
            "{path} embedded"
        );
    }
}

/// Compare the executable with the canonical tables reconstructed from a local pack.
#[test]
fn server_does_not_contain_sample_tables() {
    let samples = std::env::var_os("UNASTAR_TEST_PACK")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../unastar-data/data/vanilla_bp")
        });
    if !samples.join("behavior_pack").is_dir() && !samples.join("behavior_packs").is_dir() {
        eprintln!(
            "missing fixture: samples or BDS packs at {}",
            samples.display()
        );
        assert!(unastar_data::actor_definitions::vanilla().is_empty());
        assert!(unastar_data::trades::vanilla().is_empty());
        assert!(unastar_data::recipes::decode_vanilla().unwrap().is_empty());
        return;
    }
    unastar_data::runtime::install(Some(&samples)).unwrap();
    let exe = std::fs::read(env!("CARGO_BIN_EXE_unastar")).unwrap();
    for family in unastar_data::pack_manifest::families() {
        let bytes = match family.name {
            "actor_component_bodies" | "actor_wire" => continue,
            "item_files" | "recipe_files" => family
                .bytes
                .split(|&b| b == b'\n')
                .max_by_key(|doc| doc.len())
                .unwrap(),
            _ => &family.bytes[..],
        };
        if family.count > 0 {
            assert!(
                !exe.windows(bytes.len()).any(|part| part == bytes),
                "{} embedded",
                family.name
            );
        }
    }
}

#[test]
fn data_dir_errors_happen_before_opening_the_world() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("unastar.toml");
    fs::write(&config, "[server]\ndata_dir='pack'\n").unwrap();
    let tables = dir.path().join("pack/behavior_pack/loot_tables");
    fs::create_dir_all(&tables).unwrap();
    fs::write(tables.join("bad.json"), "{").unwrap();
    let other = dir.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("jigsaw_structure_data.nbt"), [10, 0]).unwrap();
    for (env, expected) in [
        (None, "bad.json"),
        (Some(&other), "jigsaw_structure_data.nbt"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_unastar"));
        command
            .current_dir(dir.path())
            .env("UNASTAR_CONFIG", &config)
            .env_remove("UNASTAR_DATA_DIR");
        if let Some(path) = env {
            command.env("UNASTAR_DATA_DIR", path);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
        assert!(!dir.path().join("worlds").exists());
    }
}
