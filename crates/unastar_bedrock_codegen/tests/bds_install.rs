//! Ingestion checks against the local BDS 1.26.51 install.
//!
//! The pack files are under the Minecraft EULA and are never committed, so
//! these tests read the install named by `UNASTAR_BDS_DIR` and skip (with a
//! message) when it is not set.

use std::path::PathBuf;
use unastar_packs::packs::{Family, PackStack};

fn bds_dir() -> Option<PathBuf> {
    match std::env::var_os("UNASTAR_BDS_DIR") {
        Some(dir) => Some(PathBuf::from(dir)),
        None => {
            eprintln!(
                "skipping: UNASTAR_BDS_DIR is not set (point it at a BDS 1.26.51 server directory)"
            );
            None
        }
    }
}

#[test]
fn resolves_the_1_26_51_stack() {
    let Some(dir) = bds_dir() else { return };
    let stack = PackStack::open(&dir).unwrap();
    assert_eq!(stack.layers[0].name, "definitions");
    assert_eq!(stack.layers[1].name, "vanilla");
    assert_eq!(stack.layers.last().unwrap().name, "vanilla_1.26.51");

    let rules = stack.resolve(Family::FeatureRules).unwrap();
    let features = stack.resolve(Family::Features).unwrap();
    let biomes = stack.resolve(Family::Biomes).unwrap();
    assert_eq!(rules.len(), 267);
    assert_eq!(features.len(), 290);
    assert_eq!(biomes.len(), 89);
    // Since the 1.18 ore rework the old coal rule is disabled by the newest pack.
    let coal = &rules["minecraft:overworld_underground_coal_ore_feature"];
    assert!(coal.source.starts_with("vanilla_"), "{}", coal.source);
    assert_eq!(coal.body["distribution"]["iterations"], 0);
}

fn native_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../valentine_gen/protocolgen/data/source/inputs/1.26.51/native")
}

#[test]
fn every_document_parses_and_every_reachable_feature_resolves() {
    use unastar_bedrock_codegen::builtin::{BUILTIN_FEATURES, NETHER_BUILTIN_FEATURES};
    use unastar_bedrock_codegen::model::{Dimension, Model};
    let Some(dir) = bds_dir() else { return };
    let model = Model::load(&dir, &native_dir()).unwrap();
    assert_eq!(model.biomes.len(), 89);
    assert_eq!(model.overworld_biomes().count(), 83);
    assert_eq!(model.rules.len(), 267);
    assert_eq!(model.features.len(), 290);
    assert!(!model.spawn_rules.is_empty());
    let active = model.active_rules();
    assert_eq!(active.len(), 181);
    let nether = model.active_rules_in(Dimension::Nether);
    assert_eq!(nether.len(), 20);
    assert_eq!(model.biomes_in(Dimension::Nether).count(), 5);
    assert_eq!(model.biomes_in(Dimension::End).count(), 1);
    assert!(model.active_rules_in(Dimension::End).is_empty());
    // Every built-in listed for the Nether is there for a Nether rule, and
    // none of them for an Overworld one.
    let compiled = model.compiled_features().unwrap();
    for builtin in NETHER_BUILTIN_FEATURES {
        assert!(compiled.contains(*builtin), "{builtin}");
        assert!(
            nether.iter().any(|r| r.places_feature == *builtin),
            "{builtin}"
        );
        assert!(!BUILTIN_FEATURES.contains(builtin), "{builtin}");
    }
    let reachable = model.reachable_features(BUILTIN_FEATURES).unwrap();
    let builtins: Vec<_> = reachable
        .iter()
        .filter(|f| !model.features.contains_key(*f))
        .collect();
    assert_eq!(
        builtins.len(),
        BUILTIN_FEATURES.len(),
        "every listed built-in is reachable"
    );
    // Dropping one built-in from the registry must fail resolution.
    let missing: Vec<&str> = BUILTIN_FEATURES
        .iter()
        .copied()
        .filter(|f| *f != "minecraft:kelp_feature")
        .collect();
    let err = model.reachable_features(&missing).unwrap_err().to_string();
    assert!(err.contains("minecraft:kelp_feature"), "{err}");
}

#[test]
fn the_whole_stack_compiles_to_parseable_rust() {
    use unastar_bedrock_codegen::model::Model;
    let Some(dir) = bds_dir() else { return };
    let model = Model::load(&dir, &native_dir()).unwrap();
    let (source, report) = unastar_bedrock_codegen::emit::generate(&model).unwrap();
    assert_eq!(report.rules, 181 + 20);
    assert_eq!(
        report.builtins,
        unastar_bedrock_codegen::builtin::all_builtin_features().len()
    );
    // Every biome BDS ships generates in one of the three dimensions.
    assert_eq!(report.biomes, model.biomes.len());
    // Every shipped definition compiles, also those no overworld rule reaches.
    assert_eq!(report.features, model.features.len());
    let reachable = model
        .reachable_features(unastar_bedrock_codegen::builtin::BUILTIN_FEATURES)
        .unwrap();
    assert!(!reachable.contains("minecraft:crimson_roots_feature"));
    assert!(source.contains("fn f_crimson_roots_feature<"));
    // The Nether has its rules, its climate and its fossils.
    assert!(source.contains("fn rule_delta_feature<"));
    assert!(source.contains("(super::JavaDimension::Nether, super::Pass::Surface)"));
    assert!(source.contains("pub static NETHER_CLIMATE: [ClimatePoint; 5usize]"));
    assert!(source.contains("pub static NETHER_FOSSILS: [u16; 14usize]"));
}
