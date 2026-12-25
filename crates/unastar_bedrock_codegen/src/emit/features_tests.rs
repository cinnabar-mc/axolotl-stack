//! Compile and run emitted features in a small in-memory world. The
//! definitions are authored for these tests; the palette is BDS's own.

use super::*;
use crate::blocks::{BlockDescriptor, BlockPalette, StateValue};
use crate::model::Model;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

fn model(features: &[(&str, &str, Value)]) -> Model {
    let native = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../valentine_gen/protocolgen/data/source/inputs/1.26.51/native");
    let features = features
        .iter()
        .map(|(kind, id, body)| {
            let feature = Feature {
                identifier: (*id).to_owned(),
                kind: format!("minecraft:{kind}"),
                body: body.clone(),
                source: (*id).to_owned(),
                refs: Vec::new(),
            };
            ((*id).to_owned(), feature)
        })
        .collect();
    Model {
        palette: BlockPalette::load(&native).unwrap(),
        biomes: Vec::new(),
        rules: BTreeMap::new(),
        features,
        spawn_rules: BTreeMap::new(),
        structures: Default::default(),
        inputs: Vec::new(),
    }
}

fn emitter(model: &Model) -> Emitter<'_> {
    Emitter {
        model,
        compiled: model.features.keys().cloned().collect(),
        blocks: BTreeMap::new(),
        used_names: BTreeSet::new(),
    }
}

/// The error of compiling one feature.
fn compile_error(kind: &str, body: Value) -> String {
    let model = model(&[(kind, "test:broken", body)]);
    emit_all(&mut emitter(&model)).unwrap_err().to_string()
}

fn state(model: &Model, name: &str, states: &[(&str, i32)]) -> u32 {
    let mut block = BlockDescriptor::named(name);
    for (key, value) in states {
        block
            .states
            .insert((*key).to_owned(), StateValue::Int(*value));
    }
    model.palette.resolve("test", &block).unwrap()
}

/// Build a program from `model`'s features and run `body` in it. `body` has a
/// `World` in `world` (air everywhere), `place(&mut world, feature, x, y, z)`,
/// `world.found(id)`, the sorted positions of a block, and `world.reported`,
/// the features that placed something.
fn execute(model: &Model, body: TokenStream) {
    let bedrock = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../unastar/src/world/generator/bedrock")
        .canonicalize()
        .unwrap();
    let path = |relative: &str| {
        let path = bedrock.join(relative).canonicalize().unwrap();
        path.to_string_lossy().into_owned()
    };
    // The generator's `rng` module re-exports `world::bedrock_random`.
    let rng = path("../../bedrock_random.rs");
    let scatter = path("scatter.rs");
    let block_world = path("world.rs");
    let mut em = emitter(model);
    let features = emit_all(&mut em).unwrap();
    let blocks = em.block_items();
    let air = state(model, "minecraft:air", &[]);
    let source = quote! {
        #![allow(dead_code, unused)]
        #[path = #rng] mod rng;
        #[path = #scatter] mod scatter;
        #[path = #block_world] mod block_world;
        mod world {
            pub mod block_entity { pub struct BlockEntity; }
            pub mod inhabitants { pub struct Inhabitant; }
        }
        use block_world::{BlockPos, BlockWorld, Ctx, NoiseSource};
        #[derive(Debug)]
        struct UnknownIdentifier;
        #blocks
        #features

        #[derive(Default)]
        struct World {
            blocks: std::collections::BTreeMap<(i32, i32, i32), u32>,
            reported: Vec<&'static str>,
        }
        impl World {
            fn put(&mut self, x: i32, y: i32, z: i32, id: u32) { self.blocks.insert((x, y, z), id); }
            fn found(&self, id: u32) -> Vec<(i32, i32, i32)> {
                self.blocks.iter().filter(|(_, b)| **b == id).map(|(p, _)| *p).collect()
            }
        }
        impl BlockWorld for World {
            fn min_y(&self) -> i32 { -64 }
            fn max_y(&self) -> i32 { 320 }
            fn get(&self, p: BlockPos) -> u32 {
                self.blocks.get(&(p.x, p.y, p.z)).copied().unwrap_or(#air)
            }
            fn get_layer(&self, _: BlockPos, _: u8) -> u32 { #air }
            fn set(&mut self, p: BlockPos, id: u32) -> bool { self.put(p.x, p.y, p.z, id); true }
            fn set_layers(&mut self, p: BlockPos, id: u32, _: Option<u32>) -> bool { self.set(p, id) }
            fn set_block_entity(&mut self, _: world::block_entity::BlockEntity) -> bool { true }
            fn biome(&self, _: BlockPos) -> u16 { 0 }
            fn heightmap(&mut self, _: i32, _: i32) -> i32 { 0 }
            fn above_top_solid(&mut self, _: i32, _: i32) -> i32 { 0 }
            fn placed(&mut self, feature: &'static str) { self.reported.push(feature); }
        }
        struct Flat;
        impl NoiseSource for Flat { fn noise(&self, _: f32, _: f32) -> f32 { 0.0 } }
        fn place(world: &mut World, feature: &str, x: i32, y: i32, z: i32) -> bool {
            let mut rng = rng::BedrockRandom::new(12345);
            let mut ctx = Ctx { world, rng: &mut rng, noise: &Flat, seed: 12345 };
            place_feature(feature, &mut ctx, BlockPos::new(x, y, z)).unwrap().is_some()
        }
        fn main() {
            let mut world = World::default();
            #body
        }
    };
    let temp = tempfile::tempdir().unwrap();
    let source_path = temp.path().join("feature_control.rs");
    let executable = temp
        .path()
        .join(format!("feature_control{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source_path,
        prettyplease::unparse(&syn::parse2(source).unwrap()),
    )
    .unwrap();
    let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compiled = Command::new(compiler)
        .arg("--edition=2024")
        .arg(&source_path)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "compiling the emitted features: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let result = Command::new(&executable).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// `top` and `bottom` must match whatever the sides do. A nest-like block (two
/// sides required: the trunk and the open front) searched up a trunk belongs
/// under the canopy, not at the first spot that has two sides.
#[test]
fn a_required_top_is_not_one_of_the_sides() {
    let model = model(&[
        (
            "single_block_feature",
            "test:nest",
            json!({
                "places_block": "minecraft:gold_block",
                "may_attach_to": {
                    "auto_rotate": false,
                    "min_sides_must_attach": 2,
                    "top": "minecraft:glass",
                    "west": "minecraft:stone",
                    "south": "minecraft:air"
                }
            }),
        ),
        (
            "search_feature",
            "test:nest_search",
            json!({
                "places_feature": "test:nest",
                "search_volume": {"min": [0, 0, 0], "max": [0, 12, 0]},
                "search_axis": "+y",
                "required_successes": 1
            }),
        ),
    ]);
    let id = |name| state(&model, name, &[]);
    let (gold, stone, glass) = (
        id("minecraft:gold_block"),
        id("minecraft:stone"),
        id("minecraft:glass"),
    );
    execute(
        &model,
        quote! {
            for y in 0..6 { world.put(0, y, 0, #stone); }
            assert!(!place(&mut world, "test:nest_search", 1, 0, 0), "no canopy, no nest");
            assert!(world.reported.is_empty());
            world.put(1, 4, 0, #glass);
            assert!(place(&mut world, "test:nest_search", 1, 0, 0));
            assert_eq!(world.found(#gold), [(1, 3, 0)]);
            assert_eq!(world.reported, ["test:nest", "test:nest_search"]);
            // One side short: the front is closed.
            world.put(1, 3, 0, #stone);
            world.put(1, 3, 1, #stone);
            assert!(!place(&mut world, "test:nest", 1, 3, 0));
        },
    );
}

/// Without `min_sides_must_attach` every listed side counts.
#[test]
fn every_listed_side_must_match_without_a_minimum() {
    let model = model(&[(
        "single_block_feature",
        "test:heart",
        json!({
            "places_block": "minecraft:gold_block",
            "may_replace": ["minecraft:stone"],
            "may_attach_to": {"auto_rotate": false, "all": "minecraft:stone"}
        }),
    )]);
    let stone = state(&model, "minecraft:stone", &[]);
    let gold = state(&model, "minecraft:gold_block", &[]);
    execute(
        &model,
        quote! {
            let faces = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
            for open in faces {
                let mut world = World::default();
                world.put(0, 0, 0, #stone);
                for (x, y, z) in faces.into_iter().filter(|f| *f != open) {
                    world.put(x, y, z, #stone);
                }
                assert!(!place(&mut world, "test:heart", 0, 0, 0), "open towards {open:?}");
            }
            world.put(0, 0, 0, #stone);
            for (x, y, z) in faces { world.put(x, y, z, #stone); }
            assert!(place(&mut world, "test:heart", 0, 0, 0));
            assert_eq!(world.found(#gold), [(0, 0, 0)]);
            // Now it holds gold, which the feature may not replace.
            assert!(!place(&mut world, "test:heart", 0, 0, 0));
        },
    );
}

/// Pods scattered over a grid around a log hang on it from more than one side
/// and face it, as the cocoa pods BDS places from the hand do
/// (`crates/unastar/src/server/game/testdata/bds-placements-crops.json`:
/// `direction` 0 north of the log, 2 south, 3 west, 1 east).
#[test]
fn pods_from_a_grid_face_the_log_they_hang_on() {
    let model = model(&[
        (
            "single_block_feature",
            "test:pod",
            json!({
                "places_block": {"name": "minecraft:cocoa", "states": {"age": 1}},
                "may_attach_to": {"min_sides_must_attach": 1, "sides": "minecraft:jungle_log"}
            }),
        ),
        (
            "scatter_feature",
            "test:pods",
            json!({
                "places_feature": "test:pod",
                "iterations": 4,
                "x": {"distribution": "fixed_grid", "extent": [-1, 1], "step_size": 2, "grid_offset": 1},
                "y": 0,
                "z": {"distribution": "fixed_grid", "extent": [-1, 1]}
            }),
        ),
    ]);
    let log = state(&model, "minecraft:jungle_log", &[]);
    let pod = |direction| {
        state(
            &model,
            "minecraft:cocoa",
            &[("age", 1), ("direction", direction)],
        )
    };
    let [south, west, north, east] = [0, 1, 2, 3].map(pod);
    execute(
        &model,
        quote! {
            world.put(0, 0, 0, #log);
            assert!(place(&mut world, "test:pods", 0, 0, 0));
            assert_eq!(world.found(#log), [(0, 0, 0)], "the log stays");
            assert_eq!(world.found(#south), [(0, 0, -1)]);
            assert_eq!(world.found(#west), [(1, 0, 0)]);
            assert_eq!(world.found(#north), [(0, 0, 1)]);
            assert_eq!(world.blocks.len(), 4, "the grid's fourth cell misses the log");
            assert!(place(&mut world, "test:pod", -1, 0, 0));
            assert_eq!(world.found(#east), [(-1, 0, 0)]);
            // The same pod again changes nothing, so it fails.
            assert!(!place(&mut world, "test:pod", -1, 0, 0));
        },
    );
}

/// The layer along the search axis is scanned with the earliest axis fastest.
#[test]
fn a_search_scans_x_before_z() {
    let model = model(&[
        (
            "single_block_feature",
            "test:mark",
            json!({"places_block": "minecraft:gold_block", "may_replace": ["minecraft:stone"]}),
        ),
        (
            "search_feature",
            "test:search",
            json!({
                "places_feature": "test:mark",
                "search_volume": {"min": [0, 0, 0], "max": [2, 2, 2]},
                "search_axis": "-y"
            }),
        ),
    ]);
    let stone = state(&model, "minecraft:stone", &[]);
    let gold = state(&model, "minecraft:gold_block", &[]);
    execute(
        &model,
        quote! {
            for (x, y, z) in [(0, 0, 0), (0, 1, 1), (2, 1, 0)] { world.put(x, y, z, #stone); }
            assert!(place(&mut world, "test:search", 0, 0, 0));
            assert_eq!(world.found(#gold), [(2, 1, 0)]);
        },
    );
}

#[test]
fn definitions_we_would_misread_do_not_compile() {
    let nest = |attach: Value| json!({"places_block": "minecraft:cocoa", "may_attach_to": attach});
    for (kind, body, expected) in [
        (
            "aggregate_feature",
            json!({"features": ["test:broken"], "early_out": true}),
            "early_out is not a string",
        ),
        (
            "search_feature",
            json!({
                "places_feature": "test:broken",
                "search_volume": {"min": [0, 0, 0], "max": [1, 1, 1]},
                "search_axis": "+y",
                "required_successes": 2
            }),
            "required_successes 2",
        ),
        (
            "single_block_feature",
            nest(json!({"north": "minecraft:stone", "south": "minecraft:stone"})),
            "auto_rotate with different sides",
        ),
        (
            "single_block_feature",
            nest(json!({"top": "minecraft:stone", "diagonal": "minecraft:stone"})),
            "unknown key \"diagonal\"",
        ),
        (
            "single_block_feature",
            json!({"places_block": "minecraft:furnace", "may_attach_to": {"sides": "minecraft:stone"}}),
            "auto_rotate is not measured for minecraft:furnace",
        ),
    ] {
        let err = compile_error(kind, body);
        assert!(err.contains(expected), "{kind}: {err}");
    }
}
