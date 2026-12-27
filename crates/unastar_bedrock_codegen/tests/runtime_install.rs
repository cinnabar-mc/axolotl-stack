use std::path::Path;
use unastar_bedrock_codegen::{blocks::BlockPalette, runtime};

#[test]
fn load_local_distributions() {
    let Some(paths) = std::env::var_os("UNASTAR_TEST_BDS") else {
        eprintln!("skipping: UNASTAR_TEST_BDS not set");
        return;
    };
    let native = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../valentine_gen/protocolgen/data/source/inputs/1.26.51/native");
    let ids =
        serde_json::from_slice(&std::fs::read(native.join("biome_id_map.json")).unwrap()).unwrap();
    for path in std::env::split_paths(&paths) {
        let palette = BlockPalette::load(&native).unwrap();
        let start = std::time::Instant::now();
        let data = runtime::load(&path, palette, &ids).unwrap();
        let model = &data.model;
        eprintln!(
            "{:?}: {} biomes, {} unbound, {} features, {} rules, {} templates in {:?}",
            data.version,
            model.biomes.len(),
            data.unbound_biomes.len(),
            model.features.len(),
            model.rules.len(),
            model.structures.templates.len(),
            start.elapsed()
        );
        assert!(
            !model.rules.is_empty()
                && !model.features.is_empty()
                && !model.structures.templates.is_empty()
        );
    }
}
