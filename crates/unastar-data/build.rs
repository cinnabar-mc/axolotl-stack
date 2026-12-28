//! Build open registry facts independently of optional runtime packs.

#[path = "build/actor_components.rs"]
mod actor_components;
#[path = "build/actor_types.rs"]
mod actor_types;
#[path = "build/actor_wire.rs"]
mod actor_wire;
#[path = "build/actors.rs"]
mod actors;
#[path = "build/biomes.rs"]
mod biomes;
#[path = "build/block_fire.rs"]
mod block_fire;
#[path = "build/block_light.rs"]
mod block_light;
#[path = "build/component_defaults.rs"]
mod component_defaults;
#[path = "build/map_colors.rs"]
mod map_colors;
#[path = "build/spawn_rules.rs"]
mod spawn_rules;

use std::path::PathBuf;

fn main() {
    let root =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"));
    let native = root.join("../valentine_gen/protocolgen/data/source/inputs/1.26.51/native");
    assert!(
        native.join("biome_id_map.json").is_file(),
        "protocolgen native data is missing: run `git submodule update --init crates/valentine_gen/protocolgen`"
    );
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    actor_types::write(&root.join("output/actor_identifiers.json"), &out);
    actor_wire::write(&root.join("../bds-extractor/captures/1.26.51"), &out, None);
    biomes::write(&native, &out);
    block_fire::write(&native, &out);
    block_light::write(&native, &out);
    map_colors::write(&native, &root.join("data/overrides/map_tints.json"), &out);
    println!("cargo:rerun-if-env-changed=UNASTAR_CHECK_BINDINGS");
    if let Some(input) = std::env::var_os("UNASTAR_CHECK_BINDINGS") {
        let pack = PathBuf::from(input).join("behavior_pack");
        actors::write(&pack, &out);
        spawn_rules::write(&pack, &out);
        for name in ["actor_components.rs", "spawn_rules.rs"] {
            let generated = out.join(name);
            let committed = root.join("bindings").join(name);
            assert!(
                std::fs::read(&generated).unwrap() == std::fs::read(&committed).unwrap(),
                "review {} and update {}",
                generated.display(),
                committed.display()
            );
        }
    }
}
