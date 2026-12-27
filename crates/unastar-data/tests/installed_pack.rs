//! Optional comparison against a local Bedrock install.
use unastar_data::{actor_definitions, recipes, runtime};

#[test]
fn load_installed_pack() {
    let Some(dir) = std::env::var_os("UNASTAR_TEST_PACK") else {
        eprintln!("missing fixture: UNASTAR_TEST_PACK");
        return;
    };
    runtime::install(Some(std::path::Path::new(&dir))).unwrap();
    assert!(actor_definitions::get("minecraft:player").is_some());
    assert!(!recipes::decode_vanilla().unwrap().is_empty());
    recipes::RecipeRegistry::vanilla().unwrap();
}
