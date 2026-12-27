//! Optional comparison against a local Bedrock install.
use unastar_data::actor_components::{body::Physics, decode};
use unastar_data::{actor_definitions, recipes, runtime};

#[test]
fn load_installed_pack() {
    let Some(dir) = std::env::var_os("UNASTAR_TEST_PACK") else {
        eprintln!("missing fixture: UNASTAR_TEST_PACK");
        return;
    };
    runtime::install(Some(std::path::Path::new(&dir))).unwrap();

    let physics = decode::<Physics>(&serde_json::json!({})).unwrap();
    assert!(physics.has_gravity && physics.has_collision);
    for name in ["minecraft:cow", "minecraft:zombie"] {
        let mob = actor_definitions::get(name).unwrap();
        let physics = decode::<Physics>(&mob.components["minecraft:physics"]).unwrap();
        assert!(physics.has_gravity && physics.has_collision, "{name}");
    }
    assert!(actor_definitions::get("minecraft:player").is_some());
    assert!(!recipes::decode_vanilla().unwrap().is_empty());
    recipes::RecipeRegistry::vanilla().unwrap();
}
