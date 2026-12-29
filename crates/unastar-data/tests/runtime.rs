//! A process installs exactly one immutable base pack before registry construction.
use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use unastar_data::actor_components::{body::Physics, decode};
use unastar_data::{actor_definitions, biomes, lang, loot, recipes, runtime, trades};
use unastar_packs::actor;

fn write(root: &Path, path: &str, value: Value) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value.to_string()).unwrap();
}

#[test]
fn runtime_sample_pack_populates_existing_lookups() {
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("behavior_pack");
    write(
        &pack,
        "loot_tables/entities/probe.json",
        json!({"pools":[]}),
    );
    write(
        &pack,
        "trading/economy_trades/probe.json",
        json!({"tiers":[{"trades":[]}]}),
    );
    write(
        &pack,
        "recipes/probe.json",
        json!({"format_version":"1.12","minecraft:recipe_furnace":{
            "description":{"identifier":"fixture:glass"}, "tags":["furnace"],
            "input":"minecraft:sand", "output":"minecraft:glass"
        }}),
    );
    write(
        &pack,
        "entities/probe.json",
        json!({"format_version":"1.20.0","minecraft:entity":{
            "description":{"identifier":"fixture:probe"},"components":{"minecraft:health":{"value":37}}
        }}),
    );
    write(
        &pack,
        "biomes/probe.json",
        json!({"format_version":"1.20.0","minecraft:biome":{
            "description":{"identifier":"minecraft:plains"},"components":{"minecraft:tags":{"tags":["fixture"]}}
        }}),
    );
    let texts = dir.path().join("resource_pack/texts");
    fs::create_dir_all(&texts).unwrap();
    fs::write(texts.join("en_US.lang"), "fixture.greeting=Hello %s").unwrap();
    let current = json!({"format_version":"1.26.70","minecraft:entity":{
        "description":{"identifier":"fixture:current"},"components":{}
    }});
    write(&pack, "entities/current.json", current.clone());
    write(
        &pack,
        "items/current.json",
        json!({"format_version":"1.26.80","minecraft:item":{
            "description":{"identifier":"minecraft:fixture_new_item"},"components":{}
        }}),
    );
    write(
        &pack,
        "recipes/new.json",
        json!({"format_version":"1.12","minecraft:recipe_furnace":{
            "description":{"identifier":"fixture:future"}, "tags":["furnace"],
            "input":"minecraft:sand", "output":"minecraft:fixture_new_item"
        }}),
    );
    let schemas = dir
        .path()
        .join("metadata/json_schemas/server/entity/1.26.70");
    write(
        &schemas,
        "Entity component definitions.json",
        json!({"x-format-version":"1.26.70","properties":{"minecraft:physics":{"$ref":"minecraft_physics.json"}}}),
    );
    write(
        &schemas,
        "minecraft_physics.json",
        json!({"properties":{"has_gravity":{"default":true},"has_collision":{"default":false}}}),
    );
    runtime::install(Some(dir.path())).unwrap();
    let physics = decode::<Physics>(&serde_json::json!({})).unwrap();
    assert!(physics.has_gravity && !physics.has_collision);
    assert_eq!(recipes::decode_vanilla().unwrap().len(), 1);
    // Add-ons may use the documents of our own version, and none of a later one.
    assert_eq!(
        actor_definitions::get("fixture:current")
            .unwrap()
            .format_version,
        "1.26.70"
    );
    assert!(actor::load_value("addon", &current, actor_definitions::parser()).is_ok());
    let mut later = current;
    later["format_version"] = json!("1.26.71");
    assert!(actor::load_value("addon", &later, actor_definitions::parser()).is_err());

    assert_eq!(
        actor_definitions::get("fixture:probe").unwrap().components["minecraft:health"]["value"],
        37
    );
    assert_eq!(biomes::get("minecraft:plains").unwrap().tags, ["fixture"]);
    assert!(loot::get("entities/probe").is_some());
    assert_eq!(
        trades::get("trading/economy_trades/probe.json")
            .unwrap()
            .tiers
            .len(),
        1
    );
    assert_eq!(
        recipes::decode_vanilla().unwrap()[0].identifier,
        "fixture:glass"
    );
    assert_eq!(
        lang::en_us().format("fixture.greeting", &["world".into()]),
        "Hello world"
    );
    runtime::install(Some(dir.path())).unwrap();
    assert!(runtime::install(None).is_err());
}
