//! Compile a base pack in its own process without the samples' authoring metadata.
use std::path::PathBuf;
use std::sync::Arc;

use unastar::entity::definition::properties::ActorPropertyRegistry;
use unastar::entity::mob::MobRegistry;
use unastar::registry::ItemRegistry;
use unastar::registry::entity::ActorDefinitionRegistry;

#[test]
fn zombies_and_projectiles_compile_without_authoring_metadata() {
    let root = std::env::var_os("UNASTAR_TEST_PACK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../unastar-data/data/vanilla_bp")
        });
    // Point straight at the pack to leave the sibling metadata directory out.
    let root = if root.join("behavior_pack").is_dir() {
        root.join("behavior_pack")
    } else {
        root
    };
    if !root.join("behavior_packs").is_dir() && !root.join("entities").is_dir() {
        eprintln!(
            "missing fixture: BDS server or vanilla behavior pack at {}",
            root.display()
        );
        return;
    }
    unastar_data::runtime::install(Some(&root)).unwrap();
    let definitions = ActorDefinitionRegistry::vanilla();
    let properties = ActorPropertyRegistry::compile(&definitions).unwrap();
    let mut items = ItemRegistry::new();
    items.load_vanilla();
    let mobs = MobRegistry::compile(&definitions, &properties, &Arc::new(items)).unwrap();
    for name in [
        "minecraft:zombie",
        "minecraft:cat",
        "minecraft:dolphin",
        "minecraft:ghast",
        "minecraft:happy_ghast",
        "minecraft:ender_dragon",
        "minecraft:turtle",
    ] {
        assert!(
            mobs.get(name).is_some(),
            "{name}: {:?}",
            mobs.unsupported_reason(name)
        );
    }

    let mut projectiles = 0;
    for actor in definitions.iter() {
        if actor.components.contains_key("minecraft:projectile") {
            let name = actor.identifier();
            if name == "minecraft:ice_ball" {
                // What its `iceballbreak` is on the wire is not measured.
                let reason = mobs.unsupported_reason(name).unwrap();
                assert!(reason.contains("Iceballbreak"), "{reason}");
                continue;
            }
            assert!(
                mobs.get(name).is_some_and(|mob| mob.projectile),
                "{name}: {:?}",
                mobs.unsupported_reason(name)
            );
            projectiles += 1;
        }
    }
    assert!(
        projectiles > 0,
        "no projectile definitions in {}",
        root.display()
    );
}
