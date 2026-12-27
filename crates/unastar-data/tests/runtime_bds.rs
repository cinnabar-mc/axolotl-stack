//! Versioned pack and archive selection.
use std::fs;
use unastar_data::actor_components::{body::Physics, decode};
use unastar_data::{loot, recipes, runtime};
use unastar_packs::brarchive::{Entry, encode};

#[test]
fn archived_pack_and_newer_loose_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let packs = dir.path().join("behavior_packs");
    let archive = packs.join("vanilla/__brarchive");
    fs::create_dir_all(&archive).unwrap();
    let recipe = |out: &str| {
        format!(
            r#"{{"format_version":"1.12","minecraft:recipe_furnace":{{"description":{{"identifier":"fixture:bake"}},"tags":["furnace"],"input":"minecraft:sand","output":"{out}"}}}}"#
        )
    };
    fs::write(
        archive.join("recipes.brarchive"),
        encode(&[Entry {
            name: "old.json".into(),
            data: recipe("minecraft:stone").into_bytes(),
        }]),
    )
    .unwrap();
    fs::write(
        archive.join("loot_tables.brarchive"),
        encode(&[Entry {
            name: "probe.json".into(),
            data: br#"{"pools":[]}"#.to_vec(),
        }]),
    )
    .unwrap();
    let recipes = packs.join("vanilla_1.20.10/recipes");
    fs::create_dir_all(&recipes).unwrap();
    fs::write(recipes.join("new.json"), recipe("minecraft:glass")).unwrap();
    let future = packs.join("vanilla_1.26.71/recipes");
    fs::create_dir_all(&future).unwrap();
    fs::write(future.join("future.json"), recipe("minecraft:dirt")).unwrap();
    runtime::install(Some(dir.path())).unwrap();
    let physics = decode::<Physics>(&serde_json::json!({})).unwrap();
    assert!(physics.has_gravity && physics.has_collision);
    assert!(loot::get("probe").is_some());
    let jump =
        decode::<unastar_data::actor_components::body::JumpStatic>(&serde_json::json!({})).unwrap();
    assert_eq!(jump.jump_power, 0.42);
    let explicit = decode::<Physics>(&serde_json::json!({"has_gravity":false})).unwrap();
    assert!(!explicit.has_gravity && explicit.has_collision);
    let herd: unastar_data::spawn_rules::body::SpawnHerd =
        serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!((herd.min_size, herd.max_size), (1, 1));
    let rows = recipes::decode_vanilla().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        matches!(&rows[0].kind,recipes::RecipeKind::Furnace{output,..} if output.name=="minecraft:glass")
    );
}
