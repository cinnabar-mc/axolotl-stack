//! Bedrock generator invariants measured from the local BDS reference world.
#![cfg(feature = "bedrock-worldgen")]

use std::collections::BTreeSet;
use unastar::world::ChunkPos;
use unastar::world::generator::{
    Generator,
    bedrock::{BedrockGenerator, generated::bb},
};

/// The bedrock of four chunks, column by column, and what of BDS's stone and deepslate is the other
/// here, in 36 chunks of two seeds saved with every block.
#[test]
fn base_rocks_are_those_of_bds() {
    let reference: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/bds_1_26_51_seed_12345_geology.json")).unwrap();
    let generator = BedrockGenerator::new(12345);
    for chunk in reference["chunks"].as_array().unwrap() {
        let axis = |axis: &str| chunk[axis].as_i64().unwrap() as i32;
        let proto = generator.generate_proto(ChunkPos::new(axis("x"), axis("z")));
        for (i, bds) in chunk["bedrock_masks"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let (x, z) = ((i % 16) as u8, (i / 16) as u8);
            let bedrock = |dy: i16| proto.chunk.get_block(x, -64 + dy, z) == bb::BEDROCK;
            let ours = (0..6).fold(0, |mask, dy| mask | u64::from(bedrock(dy)) << dy);
            assert_eq!(Some(ours), bds.as_u64(), "column {x} {z}");
        }
    }
    let mut counted = 0;
    for name in ["sulfur_caves", "dappled_forest"] {
        for seed in [12345, 1] {
            let whole = Whole::load(&format!("bds_1_26_51_seed_{seed}_{name}.json"));
            let generator = BedrockGenerator::new(seed);
            for (pos, blocks) in &whole.chunks {
                let proto = generator.generate_proto(*pos);
                for (i, bds) in blocks.iter().enumerate() {
                    let (x, z, y) = (i / 384 / 16, i / 384 % 16, (i % 384) as i16 - 64);
                    let ours = proto.chunk.get_block(x as u8, y, z as u8);
                    let bds = match bds.as_str() {
                        "minecraft:stone" => bb::STONE,
                        "minecraft:deepslate" => bb::DEEPSLATE,
                        _ => continue,
                    };
                    if ours == bb::STONE || ours == bb::DEEPSLATE {
                        assert_eq!(ours, bds, "{name} of seed {seed}: {x} {y} {z} in {pos:?}");
                        counted += u32::from((1..8).contains(&y));
                    }
                }
            }
        }
    }
    assert!(counted > 27_000, "only {counted} blocks between y 1 and 7");
}

/// Blocks beside borders in worlds of BDS 1.26.71 whose seeds do not fit 31 bits, picked among those
/// that have another biome when the whole seed moves the borders, not its low half.
#[test]
fn borders_follow_the_low_half_of_the_seed() {
    for (seed, places) in [
        (
            -1,
            [
                [3976, -13, -4036, 1],
                [4012, 14, -4011, 7],
                [3988, 48, -4039, 1],
                [4045, 5, -3978, 4],
                [4044, 4, -3996, 1],
                [4014, 27, -4038, 25],
                [4042, -35, -4014, 7],
                [3985, 39, -4021, 1],
            ],
        ),
        (
            8_589_934_597,
            [
                [23, 28, -27, 188],
                [3978, 21, -4047, 7],
                [38, -28, 24, 186],
                [3992, -62, -4037, 5],
                [-6, -23, -12, 186],
                [-18, 24, 28, 188],
                [-9, 25, 43, 188],
                [16, 31, -1, 188],
            ],
        ),
    ] {
        let generator = BedrockGenerator::new(seed);
        for [x, y, z, biome] in places {
            let ours = biome_at(&generator, [x, y, z]);
            assert_eq!(i32::from(ours), biome, "{x} {y} {z} of seed {seed}");
        }
    }
}

#[test]
fn bedrock_style_vs_bds_reference_ratchets() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            use unastar::world::generator::{
                ChunkPipeline,
                parity::{Fixture, measure},
            };
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/bds_1_26_51_seed_12345.json");
            let fixture = Fixture::load(&path).unwrap();
            let pipeline =
                ChunkPipeline::new(unastar::world::WorldGenerator::bedrock(fixture.seed).build());
            let m = measure(&fixture, &pipeline).metrics;
            println!("Bedrock BDS seed12345: {m:#?}");
            // D8 (coordinator-delegated, 2026-10-28): the native-calibrated ore
            // frame alone lowers surface height exact (0.857479 -> 0.851333);
            // see the primitive-correction ablation in
            // unastar_bedrock_codegen/README.md. That floor was re-baselined;
            // per-position rule biome checks then raised every metric. The
            // single-block deep sea floor (coordinator-approved, 2026-10-28)
            // halves histogram error but re-baselines terrain within 2 and
            // terrain error: see "Single-block deep sea floor" in that README.
            // Open-space snapping then raised the terrain floors again.
            // Per-rule feature seeding (coordinator-approved, 2026-10-28) is
            // proven against native probe worlds and cuts histogram error by a
            // quarter, but re-baselines terrain within 2, terrain error and the
            // surface floors while feature algorithms still differ: see
            // "Per-rule seeding re-baseline" in that README. Measuring the
            // surface-relative threshold below water then raised the terrain
            // floors. Native scatter distributions (coordinator-approved)
            // raise the surface floors and lower terrain within 2 and terrain
            // error by one column: see "Native scatter distributions". Upper-
            // exclusive vegetation-patch ranges then raised the terrain floors.
            // Native-proven draw-order fixes (each pinned by a regression
            // against the BDS world) re-baseline these floors and the
            // ceilings below; each is tabled under "Roofed forest draw order"
            // in the codegen README. Native carver source seeding moves
            // tunnels onto BDS's caves but carves less volume than BDS so
            // far: see "Carver source seeding"; the measured carve height
            // then lifts tunnels one block: see "Carve height". Java-exact
            // terrain arithmetic then raised the terrain floors sharply and
            // cost surface blocks a fraction: see "Java-exact Bedrock terrain".
            // BDS's icebergs and generated snow raised all of them: see "Snow,
            // icebergs and pillars". BDS's own biome borders, caves, ravines and
            // base rocks then raised all but the surface blocks, 0.0008 lower: other
            // trees stand beside the moved borders.
            for (name, value, floor) in [
                ("terrain_exact", m.terrain_exact, 0.9769),
                ("terrain_within_2", m.terrain_within_2, 0.9852),
                ("surface_exact", m.surface_exact, 0.8942),
                ("surface_block", m.surface_block, 0.8891),
                ("surface_biome", m.surface_biome, 0.9996),
            ] {
                assert!(value >= floor, "{name} {value:.6} fell below {floor:.6}");
            }
            assert!(
                m.terrain_mean_abs_error <= 0.1258,
                "terrain error rose: {}",
                m.terrain_mean_abs_error
            );
            // Native-sized geodes leave deepslate their oversized cores used to
            // hollow out, and magma no longer covers over-generated sea-floor
            // stone, unmasking existing excesses (D8, one ceiling each time):
            // see "Geode point count" and "Magma depth below solid ground" in
            // that README. Block-exact geodes then lowered the error again.
            // Upper-exclusive vegetation-patch ranges stop overgrown moss
            // hiding a moss deficit (D8): see "Vegetation patch ranges". The
            // native dripleaf draws then cost the terrain error a fraction of
            // a column (D8): see "Dripleaf draws".
            assert!(
                m.histogram_l1 <= 0.00663,
                "histogram error rose: {}",
                m.histogram_l1
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn bedrock_decoration_is_independent_of_chunk_request_order() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            use std::sync::Arc;
            use unastar::world::generator::ChunkPipeline;
            let forward = ChunkPipeline::new(Arc::new(BedrockGenerator::new(12345)));
            let reverse = ChunkPipeline::new(Arc::new(BedrockGenerator::new(12345)));
            let positions = [ChunkPos::new(6, -4), ChunkPos::new(7, -4)];
            let a = positions.map(|p| forward.generate(p).unwrap());
            let b = [
                reverse.generate(positions[1]).unwrap(),
                reverse.generate(positions[0]).unwrap(),
            ];
            for i in 0..2 {
                for y in -64..320 {
                    for z in 0..16 {
                        for x in 0..16 {
                            assert_eq!(
                                a[i].get_block(x, y, z),
                                b[1 - i].get_block(x, y, z),
                                "request order changed ({x},{y},{z}) in {:?}",
                                positions[i]
                            );
                        }
                    }
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn frozen_ocean_temperature_patches_ratchet_against_bds() {
    use unastar::world::generator::{
        bedrock::{
            generated,
            surface::{self, Builder},
        },
        parity::Fixture,
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/bds_1_26_51_seed_12345.json");
    let fixture = Fixture::load(&path).unwrap();
    let java = unastar_noise::java_biomes::JavaBiome::from_name("minecraft:frozen_ocean").unwrap();
    let (mut ice, mut water, mut java_ice, mut java_water) = (0, 0, 0, 0);
    for chunk in &fixture.chunks {
        for i in 0..256 {
            let Some(biome) = generated::biome(chunk.surface_biome[i] as u16) else {
                continue;
            };
            if !matches!(biome.surface, Some(Builder::FrozenOcean(_))) {
                continue;
            }
            let actual = match chunk.surface_block[i].as_str() {
                "minecraft:ice" => true,
                "minecraft:water" => false,
                _ => continue,
            };
            let x = chunk.pos.x * 16 + (i % 16) as i32;
            let z = chunk.pos.z * 16 + (i / 16) as i32;
            let ours = surface::freezes(biome, x, z);
            let shared =
                unastar_noise::biome_climate::cold_enough_to_snow(java, x, chunk.surface[i], z, 63);
            ice += i32::from(actual && ours);
            water += i32::from(!actual && !ours);
            java_ice += i32::from(actual && shared);
            java_water += i32::from(!actual && !shared);
        }
    }
    println!("frozen-ocean correct ice/water: Bedrock {ice}/{water}, Java {java_ice}/{java_water}");
    // Separate class floors prevent an always-water predicate from passing.
    assert!(ice >= 111, "reference ice matches regressed to {ice}");
    assert!(water >= 561, "reference water matches regressed to {water}");
}

/// BDS fixture chunk (-4,-4) is ocean with 517 kelp and 65 seagrass blocks.
/// The vanilla rules pass `query.heightmap` (the first air above the water)
/// as the input height, so the built-ins must find the sea floor themselves.
/// Feature RNG seeding is unmeasured: the counts are a density band, and the
/// anchoring is checked structurally (plants stand on a solid floor block).
#[test]
fn ocean_kelp_and_seagrass_grow_from_the_floor_like_bds() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            use std::sync::Arc;
            use unastar::registry::BlockRegistry;
            use unastar::world::generator::ChunkPipeline;
            let registry = BlockRegistry::vanilla();
            let pipeline = ChunkPipeline::new(Arc::new(BedrockGenerator::new(12345)));
            let chunk = pipeline.generate(ChunkPos::new(-4, -4)).unwrap();
            let name = |id: u32| {
                registry
                    .get_by_runtime_id(id)
                    .map_or("?", |entry| entry.string_id.as_str())
            };
            let (mut kelp, mut seagrass) = (0, 0);
            for z in 0..16 {
                for x in 0..16 {
                    for y in -63..320 {
                        let block = name(chunk.get_block(x, y, z));
                        let below = name(chunk.get_block(x, y - 1, z));
                        let plant = match block {
                            "minecraft:kelp" => &mut kelp,
                            "minecraft:seagrass" => &mut seagrass,
                            _ => continue,
                        };
                        *plant += 1;
                        // A plant may sit on another plant: seagrass scattered
                        // from a neighbouring chunk's decoration region can
                        // replace a kelp base when the regions are merged.
                        // It must never hang in water or air.
                        assert!(
                            !["minecraft:air", "minecraft:water"].contains(&below),
                            "{block} at ({x},{y},{z}) floats above {below}"
                        );
                    }
                }
            }
            println!("chunk (-4,-4): kelp {kelp} (BDS 517), seagrass {seagrass} (BDS 65)");
            assert!(
                (259..=1034).contains(&kelp),
                "kelp {kelp} outside 0.5x..2x of BDS 517"
            );
            assert!(
                (22..=195).contains(&seagrass),
                "seagrass {seagrass} outside 1/3x..3x of BDS 65"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Generate one chunk of the seed-12345 Bedrock-style world on a big stack.
fn generate_chunk(x: i32, z: i32) -> unastar::world::chunk::Chunk {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            use std::sync::Arc;
            use unastar::world::generator::ChunkPipeline;
            ChunkPipeline::new(Arc::new(BedrockGenerator::new(12345)))
                .generate(ChunkPos::new(x, z))
                .unwrap()
        })
        .unwrap()
        .join()
        .unwrap()
}

/// Blocks named `name` in the chunk-local box `x0..=x1, y0..=y1, z0..=z1`.
fn blocks_named(
    chunk: &unastar::world::chunk::Chunk,
    name: &str,
    (x0, x1): (u8, u8),
    (y0, y1): (i16, i16),
    (z0, z1): (u8, u8),
) -> BTreeSet<(u8, i16, u8)> {
    let registry = unastar::registry::BlockRegistry::vanilla();
    let mut out = BTreeSet::new();
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                let id = chunk.get_block(x, y, z);
                if registry
                    .get_by_runtime_id(id)
                    .is_some_and(|e| e.string_id == name)
                {
                    out.insert((x, y, z));
                }
            }
        }
    }
    out
}

/// Natural seed-12345 BDS world, roofed forest chunk (4,-5): the first
/// iteration of `roofed_forest_surface_roofed_tree_feature_rules` grows a
/// fancy oak whose trunk starts at y 124 in column (77,-66).
#[test]
fn roofed_forest_chunk_starts_with_the_native_trees() {
    let chunk = generate_chunk(4, -5);
    let logs = blocks_named(&chunk, "minecraft:oak_log", (13, 13), (-63, 319), (14, 14));
    assert_eq!(logs.first().map(|&(_, y, _)| y), Some(124));
}

/// Natural seed-12345 BDS world, roofed forest chunk (4,-3): the first dark
/// oak (base (76,127,-36)) block for block: a straight 2x2 trunk of eight
/// logs and five hanging branch stubs. Its rule iteration draws the tree pick,
/// the 1-in-6 vine roll and one extra draw before the trunk, so this fails
/// when any of those draws is missing or misplaced.
#[test]
fn roofed_forest_first_dark_oak_is_block_exact() {
    let chunk = generate_chunk(4, -3);
    // Chunk-local x 11..=14, z 11..=14 is block x 75..=78, z -37..=-34.
    let actual = blocks_named(
        &chunk,
        "minecraft:dark_oak_log",
        (11, 14),
        (120, 140),
        (11, 14),
    );
    let mut expected = BTreeSet::new();
    // (local x, local z, lowest y, highest y) per column, from the BDS world.
    for (x, z, lo, hi) in [
        (12u8, 12u8, 127i16, 134i16),
        (12, 13, 127, 134),
        (13, 12, 127, 134),
        (13, 13, 127, 134),
        (11, 12, 131, 133),
        (11, 14, 131, 133),
        (12, 14, 131, 133),
        (13, 14, 132, 133),
        (14, 11, 132, 133),
    ] {
        for y in lo..=hi {
            expected.insert((x, y, z));
        }
    }
    assert_eq!(actual, expected);
}

/// Natural seed-12345 BDS world, roofed forest chunk (4,-4): after the first
/// dark oak, its 96-iteration leaf-litter scatter and its 20-iteration grass
/// scatter, the second rule iteration grows an oak whose trunk is exactly the
/// four logs y 124..=127 of column (74,-63). The tree pick lands on that oak
/// only when placing leaf litter draws nothing from the feature random.
#[test]
fn roofed_forest_second_tree_follows_the_litter_scatter() {
    let chunk = generate_chunk(4, -4);
    // Chunk-local (10, 1) is block (74, -63).
    let logs = blocks_named(&chunk, "minecraft:oak_log", (10, 10), (-63, 319), (1, 1));
    let expected: BTreeSet<_> = (124..=127).map(|y| (10u8, y, 1u8)).collect();
    assert_eq!(logs, expected);
}

/// Natural seed-12345 BDS world, roofed forest chunk (4,-4): the first dark
/// oak (base (75,122,-54)) draws two lean steps yet grows straight: its two
/// west trunk columns hold logs y 122..=128 and its only west branch hangs at
/// y 124..=127, with no log further west. (The east trunk columns stand on
/// higher BDS terrain and are left out.)
#[test]
fn roofed_forest_wide_trunk_grows_straight() {
    let chunk = generate_chunk(4, -4);
    // Chunk-local x 9..=11, z 8..=12 is block x 73..=75, z -56..=-52.
    let actual = blocks_named(
        &chunk,
        "minecraft:dark_oak_log",
        (9, 11),
        (118, 135),
        (8, 12),
    );
    let mut expected = BTreeSet::new();
    for (x, z, lo, hi) in [
        (11u8, 10u8, 122i16, 128i16),
        (11, 11, 122, 128),
        (10, 10, 124, 127),
    ] {
        for y in lo..=hi {
            expected.insert((x, y, z));
        }
    }
    assert_eq!(actual, expected);
}

/// Natural seed-12345 BDS world, roofed forest chunks x 3..=4, z -5..=-2:
/// how many of the 1828 native tree blocks (logs, leaves, vines, huge-mushroom
/// blocks) we reproduce exactly. Every tree of a rule iteration shares one
/// random with its decorations, so draw-order fixes move this count; it only
/// drops for a native-proven change elsewhere, recorded in "Roofed forest draw
/// order" in the codegen README. BDS's borders took 95 of the 789 there were, all
/// in the two chunks they cross: the trees of a rule share a random, so one attempt that goes
/// another way changes those after it. Which attempt it is there is not found; that the biome is
/// asked for at the surface fits BDS best (130 of 180 first trees, 126 at the ground's own block).
#[test]
fn roofed_forest_tree_voxels_ratchet_against_bds() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/bds_1_26_51_seed_12345_roofed_trees.json"
    ))
    .unwrap();
    let registry = unastar::registry::BlockRegistry::vanilla();
    let chunks: Vec<((i32, i32), unastar::world::chunk::Chunk)> = fixture["chunks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let (x, z) = (c[0].as_i64().unwrap() as i32, c[1].as_i64().unwrap() as i32);
            ((x, z), generate_chunk(x, z))
        })
        .collect();
    let voxels = fixture["voxels"].as_array().unwrap();
    let mut exact = 0;
    for v in voxels {
        let (x, y, z) = (
            v[0].as_i64().unwrap() as i32,
            v[1].as_i64().unwrap() as i16,
            v[2].as_i64().unwrap() as i32,
        );
        let (_, chunk) = chunks
            .iter()
            .find(|(pos, _)| *pos == (x >> 4, z >> 4))
            .expect("voxel inside a listed chunk");
        let id = chunk.get_block((x & 15) as u8, y, (z & 15) as u8);
        if registry
            .get_by_runtime_id(id)
            .is_some_and(|e| e.string_id == v[3].as_str().unwrap())
        {
            exact += 1;
        }
    }
    println!(
        "roofed forest tree voxels: {exact} of {} exact",
        voxels.len()
    );
    assert!(exact >= 694, "roofed tree voxels regressed to {exact}");
}

/// Natural seed-12345 BDS world, 13 chunks around x -5..=-2, z 1..=4: how
/// many of the 10221 cells BDS leaves open below y 0 (air, water or lava:
/// noise caves, aquifers and carver tunnels) are open in ours too. Carver
/// tunnels only land there with the native source-chunk seeding and carve
/// height, noise caves with Java-exact terrain arithmetic; it may only rise
/// (see "Carver source seeding", "Carve height" and "Java-exact Bedrock
/// terrain" in the codegen README).
#[test]
fn underground_open_cells_ratchet_against_bds() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/bds_1_26_51_seed_12345_underground_open.json"
    ))
    .unwrap();
    let registry = unastar::registry::BlockRegistry::vanilla();
    let open_name = |id: u32| {
        registry.get_by_runtime_id(id).is_some_and(|e| {
            matches!(
                e.string_id.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:water" | "minecraft:lava"
            )
        })
    };
    let mut shared = 0;
    let mut total = 0;
    for c in fixture["chunks"].as_array().unwrap() {
        let (cx, cz) = (c[0].as_i64().unwrap() as i32, c[1].as_i64().unwrap() as i32);
        let chunk = generate_chunk(cx, cz);
        for run in fixture["runs"].as_array().unwrap() {
            let (x, z) = (
                run[0].as_i64().unwrap() as i32,
                run[1].as_i64().unwrap() as i32,
            );
            if (x >> 4, z >> 4) != (cx, cz) {
                continue;
            }
            for y in run[2].as_i64().unwrap()..=run[3].as_i64().unwrap() {
                total += 1;
                if open_name(chunk.get_block((x & 15) as u8, y as i16, (z & 15) as u8)) {
                    shared += 1;
                }
            }
        }
    }
    println!("underground open cells: {shared} of {total} shared with BDS");
    assert!(
        shared >= 9636,
        "underground open cells regressed to {shared}"
    );
}

fn biome_id(identifier: &str) -> u16 {
    use unastar::world::generator::bedrock::generated;
    let biome = generated::BIOMES
        .iter()
        .find(|b| b.identifier == identifier);
    biome.unwrap_or_else(|| panic!("no biome {identifier}")).id
}

/// The biome of the climate there, as `/locate biome` asks for it.
fn climate_at(generator: &BedrockGenerator, [x, y, z]: [i32; 3]) -> u16 {
    use unastar::world::generator::Generator;
    let finder = generator.finder().unwrap();
    finder.biome_at(x, y, z).try_into().unwrap()
}

/// The biome our generator has at a block of a seed-12345 world.
fn biome_at(generator: &BedrockGenerator, [x, y, z]: [i32; 3]) -> u16 {
    let proto = generator.generate_proto(ChunkPos::new(x >> 4, z >> 4));
    proto.biomes.at_block((x & 15) as u8, y, (z & 15) as u8)
}

/// Seven places `/locate biome` named, and all quarters of 22 saved chunks
/// (dark forest, lush caves, deep dark, ocean, a rim of frozen peaks). What
/// differs lies on borders, which BDS makes ragged.
#[test]
fn biomes_are_where_bds_has_them() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/bds_1_26_51_seed_12345_biomes.json")).unwrap();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let int = |value: &serde_json::Value| value.as_i64().unwrap() as i32;
            let generator = BedrockGenerator::new(12345);
            for (biome, place) in fixture["located"].as_object().unwrap() {
                let place = std::array::from_fn(|axis| int(&place[axis]));
                assert_eq!(climate_at(&generator, place), biome_id(biome), "{biome}");
            }
            // Per biome the quarters BDS has, and those we have as well.
            let mut quarters = std::collections::BTreeMap::<i32, (u32, u32)>::new();
            for chunk in fixture["chunks"].as_array().unwrap() {
                let pos = ChunkPos::new(int(&chunk["x"]), int(&chunk["z"]));
                let ours = generator.generate_proto(pos).biomes;
                for (i, column) in chunk["columns"].as_array().unwrap().iter().enumerate() {
                    let runs = column.as_array().unwrap().iter();
                    let biomes = runs
                        .flat_map(|run| std::iter::repeat_n(int(&run[0]), int(&run[1]) as usize));
                    for (qy, biome) in biomes.enumerate() {
                        let (all, same) = quarters.entry(biome).or_default();
                        *all += 1;
                        *same += u32::from(i32::from(ours.get(i / 4, qy, i % 4)) == biome);
                    }
                }
            }
            println!("quarters per biome, BDS's and ours: {quarters:?}");
            let (all, same) = quarters
                .values()
                .fold((0, 0), |sum, of| (sum.0 + of.0, sum.1 + of.1));
            assert!(same * 1000 >= all * 964, "{same} of {all}");
            for (biome, &(all, same)) in &quarters {
                // The frozen peaks are nothing but border here.
                assert!(
                    all < 1000 || same * 100 >= all * 96,
                    "{biome}: {same} of {all}"
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// The two biomes of BDS that Java 1.21.11 lacks. Where they lie is Java 26.3's
/// climate and not compared with BDS yet.
#[test]
fn the_newest_biomes_generate() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            use std::sync::Arc;
            use unastar::world::generator::ChunkPipeline;
            let generator = Arc::new(BedrockGenerator::new(12345));
            let pipeline = ChunkPipeline::new(generator.clone());
            for (biome, [x, y, z], blocks) in [
                (
                    "minecraft:dappled_forest",
                    [616, 64, -760],
                    ["minecraft:poplar_log", "minecraft:leaf_litter"],
                ),
                (
                    "minecraft:sulfur_caves",
                    [1368, -16, 808],
                    ["minecraft:sulfur", "minecraft:cinnabar"],
                ),
            ] {
                assert_eq!(biome_at(&generator, [x, y, z]), biome_id(biome), "{biome}");
                let chunk = pipeline.generate(ChunkPos::new(x >> 4, z >> 4)).unwrap();
                for block in blocks {
                    let found = blocks_named(&chunk, block, (0, 15), (-64, 319), (0, 15));
                    println!("{biome}: {} {block}", found.len());
                    assert!(!found.is_empty(), "{biome} without {block}");
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Every Overworld biome where `docs/research/bedrock-overworld-places.json`
/// says it is, on its own ground: most columns end in a block the biome's pack
/// file names for the surface or the sea floor, not in the noise's bare stone.
/// (The badlands' bands have tests of their own; caves have no surface.)
#[test]
fn every_biome_has_its_own_ground() {
    use unastar::world::generator::bedrock::generated;
    use unastar::world::generator::bedrock::surface::Builder;
    let places: serde_json::Value = serde_json::from_str(include_str!(
        "../../../docs/research/bedrock-overworld-places.json"
    ))
    .unwrap();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let generator = BedrockGenerator::new(12345);
            let mut wrong = Vec::new();
            for (name, place) in places["12345"]["biomes"].as_object().unwrap() {
                let [x, y, z] = ["x", "y", "z"].map(|axis| place[axis].as_i64().unwrap() as i32);
                let id = biome_id(name);
                let proto = generator.generate_proto(ChunkPos::new(x >> 4, z >> 4));
                if y < 60 {
                    let here = proto.biomes.at_block((x & 15) as u8, y, (z & 15) as u8);
                    assert_eq!(here, id, "{name} at {x} {y} {z}");
                    continue;
                }
                // Of a biome above ground the list only knows the place.
                let own = |i: &u32| {
                    let (x, z) = ((i % 16) as u8, (i / 16) as u8);
                    let ground = (-64..320i16)
                        .rev()
                        .find(|&y| proto.chunk.get_block(x, y, z) != bb::AIR);
                    ground.is_some_and(|y| proto.biomes.at_block(x, y.into(), z) == id)
                };
                let columns = (0..256u32).filter(own).count();
                assert!(columns >= 128, "{name} on {columns} columns at {x} {z}");
                let biome = generated::biome(id).unwrap();
                let (materials, frozen) = match biome.surface {
                    Some(Builder::Overworld(m) | Builder::Swamp { materials: m, .. }) => (m, false),
                    Some(Builder::FrozenOcean(m)) => (m, true),
                    _ => continue,
                };
                // The floor of shallow water, as in rivers, is the middle layer.
                let mut ground = vec![materials.top, materials.mid, materials.sea_floor];
                ground.extend(
                    biome
                        .adjustments
                        .iter()
                        .flat_map(|a| [a.top, a.sea_floor])
                        .flatten(),
                );
                let steep = biome.mountain.and_then(|mountain| mountain.steep_material);
                ground.extend(steep.map(|(block, _)| block));
                let covers = |block: u32| {
                    bb::air(block)
                        || bb::water(block)
                        || bb::ice(block)
                        || (frozen && bb::snow_like(block))
                };
                // Its neighbours' columns have a ground of their own.
                let dressed = (0..256u32)
                    .filter(own)
                    .filter(|i| {
                        let (x, z) = ((i % 16) as u8, (i / 16) as u8);
                        let top = (-64..320i16)
                            .rev()
                            .map(|y| proto.chunk.get_block(x, y, z))
                            .find(|block| ground.contains(block) || !covers(*block));
                        top.is_some_and(|block| ground.contains(&block))
                    })
                    .count();
                println!("{name}: {dressed} of {columns} columns");
                // One of BDS's ravines cuts through the taiga's chunk.
                let least = if name == "minecraft:taiga" { 5 } else { 6 };
                if dressed * 10 < columns * least {
                    wrong.push((name.clone(), dressed, columns));
                }
            }
            assert!(wrong.is_empty(), "{wrong:?}");
        })
        .unwrap()
        .join()
        .unwrap();
}

/// What is measured of [`chunks_of_every_biome_ratchet_against_bds`], per biome: the
/// least share of columns with the same height of ground, one within 2, the same top
/// block and the same biome, and the most the amounts of blocks may differ. Low
/// numbers of top blocks are trees and plants, but for coarse dirt and podzol
/// (savanna_mutated, mega and redwood taiga) and the badlands' bands. BDS's borders, caves
/// and ravines raised most of them. Eight lost blocks or top blocks, mostly a thousandth to five,
/// where other trees, plants and spikes stand than before: birch_forest (0.03), cherry_grove, deep_dark,
/// flower_forest, mesa_bryce, roofed_forest, stony_peaks and sulfur_caves.
const OF_BIOMES: [(&str, [f64; 4], f64); 56] = [
    ("bamboo_jungle", [0.987, 0.999, 0.851, 0.999], 0.047),
    ("beach", [0.999, 0.999, 0.991, 0.999], 0.171),
    ("birch_forest", [0.999, 0.999, 0.351, 0.999], 0.013),
    ("birch_forest_mutated", [0.995, 0.999, 0.534, 0.999], 0.024),
    ("cherry_grove", [0.999, 0.999, 0.335, 0.999], 0.035),
    ("cold_beach", [0.999, 0.999, 0.999, 0.999], 0.143),
    ("cold_ocean", [0.995, 0.999, 0.999, 0.999], 0.016),
    ("cold_taiga", [0.999, 0.999, 0.886, 0.999], 0.027),
    ("dappled_forest", [0.991, 0.999, 0.644, 0.999], 0.038),
    ("deep_cold_ocean", [0.999, 0.999, 0.999, 0.999], 0.007),
    ("deep_dark", [0.983, 0.999, 0.886, 0.956], 0.049),
    ("deep_frozen_ocean", [0.983, 0.999, 0.843, 0.999], 0.022),
    ("deep_lukewarm_ocean", [0.999, 0.999, 0.999, 0.999], 0.011),
    ("deep_ocean", [0.999, 0.999, 0.999, 0.999], 0.008),
    ("desert", [0.999, 0.999, 0.983, 0.999], 0.421),
    ("dripstone_caves", [0.999, 0.999, 0.561, 0.999], 0.023),
    ("extreme_hills", [0.999, 0.999, 0.917, 0.999], 0.022),
    ("extreme_hills_mutated", [0.999, 0.999, 0.886, 0.999], 0.009),
    (
        "extreme_hills_plus_trees",
        [0.999, 0.999, 0.585, 0.999],
        0.019,
    ),
    ("flower_forest", [0.999, 0.999, 0.288, 0.999], 0.025),
    ("forest", [0.999, 0.999, 0.280, 0.999], 0.031),
    ("frozen_ocean", [0.995, 0.995, 0.995, 0.999], 0.014),
    ("frozen_peaks", [0.991, 0.999, 0.921, 0.999], 0.017),
    ("frozen_river", [0.999, 0.999, 0.999, 0.999], 0.007),
    ("grove", [0.995, 0.999, 0.858, 0.999], 0.026),
    ("ice_plains", [0.999, 0.999, 0.976, 0.999], 0.008),
    ("ice_plains_spikes", [0.913, 0.952, 0.991, 0.999], 0.017),
    ("jagged_peaks", [0.991, 0.999, 0.901, 0.999], 0.205),
    ("jungle", [0.972, 0.999, 0.612, 0.999], 0.039),
    ("jungle_edge", [0.999, 0.999, 0.601, 0.999], 0.017),
    ("lukewarm_ocean", [0.999, 0.999, 0.999, 0.999], 0.011),
    ("lush_caves", [0.999, 0.999, 0.999, 0.999], 0.013),
    ("mangrove_swamp", [0.862, 0.897, 0.335, 0.999], 0.047),
    ("meadow", [0.999, 0.999, 0.589, 0.999], 0.268),
    ("mega_taiga", [0.933, 0.991, 0.491, 0.999], 0.025),
    ("mesa", [0.108, 0.917, 0.296, 0.999], 0.125),
    ("mesa_bryce", [0.706, 0.925, 0.776, 0.999], 0.093),
    ("mesa_plateau_stone", [0.999, 0.999, 0.386, 0.999], 0.454),
    ("mushroom_island", [0.999, 0.999, 0.894, 0.999], 0.008),
    ("ocean", [0.999, 0.999, 0.999, 0.999], 0.013),
    ("pale_garden", [0.823, 0.999, 0.714, 0.913], 0.036),
    ("plains", [0.999, 0.999, 0.788, 0.999], 0.018),
    ("redwood_taiga_mutated", [0.937, 0.999, 0.140, 0.999], 0.069),
    ("river", [0.952, 0.987, 0.999, 0.999], 0.054),
    ("roofed_forest", [0.979, 0.999, 0.655, 0.999], 0.037),
    ("savanna", [0.999, 0.999, 0.468, 0.999], 0.052),
    ("savanna_mutated", [0.976, 0.999, 0.000, 0.999], 0.038),
    ("savanna_plateau", [0.999, 0.999, 0.280, 0.999], 0.028),
    ("snowy_slopes", [0.995, 0.999, 0.999, 0.999], 0.028),
    ("stone_beach", [0.972, 0.999, 0.937, 0.999], 0.026),
    ("stony_peaks", [0.944, 0.995, 0.714, 0.999], 0.030),
    ("sulfur_caves", [0.710, 0.827, 0.999, 0.999], 0.131),
    ("sunflower_plains", [0.999, 0.999, 0.651, 0.999], 0.018),
    ("swampland", [0.999, 0.999, 0.304, 0.999], 0.020),
    ("taiga", [0.995, 0.995, 0.589, 0.999], 0.020),
    ("warm_ocean", [0.749, 0.792, 0.999, 0.999], 0.123),
];

/// The middle chunk of nine around one place of each of the 56 Overworld biomes, as
/// BDS saved it at seed 12345: the biome is there, and the ground and its top blocks
/// are BDS's as often as measured.
#[test]
fn chunks_of_every_biome_ratchet_against_bds() {
    use unastar::world::generator::{
        ChunkPipeline,
        parity::{Fixture, measure},
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut places = Vec::new();
    for part in [
        "bds_1_26_51_seed_12345_biomes_1.json",
        "bds_1_26_51_seed_12345_biomes_2.json",
    ] {
        let path = root.join(part);
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let fixture = Fixture::load(&path).unwrap();
        for (i, chunk) in fixture.chunks.iter().enumerate().skip(4).step_by(9) {
            let biome = raw["chunks"][i]["for"].as_str().unwrap().to_owned();
            let one = Fixture {
                chunks: vec![chunk.clone()],
                ..fixture.clone()
            };
            places.push((biome, one));
        }
    }
    assert_eq!(places.len(), 56);
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let pipeline = ChunkPipeline::new(std::sync::Arc::new(BedrockGenerator::new(12345)));
            let mut worse = Vec::new();
            for (biome, place) in &places {
                let report = measure(place, &pipeline);
                let m = report.metrics;
                let of = [
                    m.terrain_exact,
                    m.terrain_within_2,
                    m.surface_block,
                    m.surface_biome,
                    m.histogram_l1,
                ];
                let mut confused: Vec<_> = report
                    .surface_confusion
                    .iter()
                    .filter(|((bds, ours), _)| bds != ours)
                    .map(|((bds, ours), n)| (*n, bds.as_str(), ours.as_str()))
                    .collect();
                confused.sort_unstable_by(|a, b| b.cmp(a));
                confused.truncate(3);
                println!("{biome}: {of:.3?} {confused:?}");
                let limits = OF_BIOMES
                    .iter()
                    .find(|(name, ..)| Some(*name) == biome.strip_prefix("minecraft:"));
                let (_, floors, most) = limits.unwrap();
                if of.iter().zip(floors).any(|(value, floor)| value < floor) || of[4] > *most {
                    worse.push(format!("{biome}: {of:.3?}"));
                }
            }
            assert!(worse.is_empty(), "{worse:#?}");
        })
        .unwrap()
        .join()
        .unwrap();
}

/// The biomes under the ground, in cells of 4 blocks, of the nine chunks around a
/// place of each cave biome: how much of BDS's is ours. The rest is border.
#[test]
fn cave_biomes_are_those_of_bds() {
    use base64::Engine;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (part, places) in [
        (
            "seed_12345_biomes_1",
            &[("deep_dark", 0.98), ("dripstone_caves", 0.96)][..],
        ),
        (
            "seed_12345_biomes_2",
            &[("lush_caves", 0.985), ("sulfur_caves", 0.955)],
        ),
        ("seed_1_biomes_1", &[("sulfur_caves", 0.945)]),
    ] {
        let bytes = std::fs::read(root.join(format!("bds_1_26_51_{part}.json"))).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let generator = BedrockGenerator::new(raw["seed"].as_i64().unwrap());
        let chunks = raw["cave_biomes"].as_array().unwrap();
        assert_eq!(chunks.len(), places.len() * 9);
        for ((biome, least), chunks) in places.iter().zip(chunks.chunks(9)) {
            let id = biome_id(&format!("minecraft:{biome}"));
            let (mut bds, mut ours, mut same, mut alike) = (0, 0, 0, 0);
            for chunk in chunks {
                let axis = |axis: &str| chunk[axis].as_i64().unwrap() as i32;
                let packed = base64::engine::general_purpose::STANDARD
                    .decode(chunk["ids"].as_str().unwrap())
                    .unwrap();
                let mut ids = Vec::new();
                let mut inflate = flate2::read::ZlibDecoder::new(packed.as_slice());
                std::io::Read::read_to_end(&mut inflate, &mut ids).unwrap();
                assert_eq!(ids.len(), 4 * 4 * 96);
                let proto = generator.generate_proto(ChunkPos::new(axis("x"), axis("z")));
                for (i, theirs) in ids.into_iter().enumerate() {
                    // The fixture took the third block of every four, on each axis.
                    let (x, z, y) = (i / 384 * 4 + 2, i / 96 % 4 * 4 + 2, i as i32 % 96 * 4 - 62);
                    let here = proto.biomes.at_block(x as u8, y, z as u8);
                    let theirs = u16::from(theirs);
                    bds += u32::from(theirs == id);
                    ours += u32::from(here == id);
                    same += u32::from(theirs == id && here == id);
                    alike += u32::from(theirs == here);
                }
            }
            println!("{part} {biome}: BDS {bds}, ours {ours}, same {same}; all alike {alike}");
            assert!(bds > 700, "{biome}: {bds}");
            assert!(f64::from(same) >= f64::from(bds) * least, "{biome}: {same}");
            assert!(f64::from(ours) <= f64::from(bds) * 1.1, "{biome}: {ours}");
            assert!(alike >= 13_100, "{biome}: {alike}");
        }
    }
}

/// 54 chunks with many caves and ravines BDS saved at two seeds, chosen among those without
/// structures: where the noise, the aquifers and the carvers leave rock, air, water and lava, before
/// any feature, and the biome of every block up to y 59.
#[test]
fn caves_ravines_and_biomes_are_those_of_bds() {
    use base64::Engine;
    use unastar::registry::BlockRegistry;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let kinds: Vec<u8> = (0..65_536u32)
        .map(|id| {
            let block = BlockRegistry::vanilla().get_by_runtime_id(id);
            match block.map_or("", |block| block.string_id.as_str()) {
                "minecraft:air" => 2,
                "minecraft:water" => 3,
                "minecraft:lava" => 4,
                _ => 1,
            }
        })
        .collect();
    // The most blocks that may be open here and rock in BDS, and the other way round: the latter
    // are what features open.
    for (seed, too_open, too_shut, too_other) in [(12345, 195, 101, 949), (1, 8, 305, 1_160)] {
        let name = format!("bds_1_26_51_seed_{seed}_carved.json");
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(name)).unwrap()).unwrap();
        let unpack = |text: &serde_json::Value| {
            let packed = base64::engine::general_purpose::STANDARD
                .decode(text.as_str().unwrap())
                .unwrap();
            let mut bytes = Vec::new();
            let mut inflate = flate2::read::ZlibDecoder::new(packed.as_slice());
            std::io::Read::read_to_end(&mut inflate, &mut bytes).unwrap();
            bytes
        };
        let generator = BedrockGenerator::new(seed);
        let (mut open, mut shut, mut other, mut biomes) = (0, 0, 0, 0);
        let mut pairs = std::collections::BTreeMap::new();
        let chunks = raw["chunks"].as_array().unwrap();
        assert_eq!(chunks.len(), 27);
        for chunk in chunks {
            let axis = |axis: &str| chunk[axis].as_i64().unwrap() as i32;
            let proto = generator.generate_proto(ChunkPos::new(axis("x"), axis("z")));
            for (i, theirs) in unpack(&chunk["cells"]).into_iter().enumerate() {
                let (x, y, z) = (i / 6144, (i % 384) as i16 - 64, i / 384 % 16);
                let ours = kinds[proto.chunk.get_block(x as u8, y, z as u8) as usize];
                open += u32::from(ours > 1 && theirs == 1);
                shut += u32::from(ours == 1 && theirs > 1);
                // Water flows into caves and springs run out of walls later.
                other += u32::from(ours > 1 && theirs > 1 && ours != theirs);
                if ours != theirs && theirs > 0 && (ours > 1 || theirs > 1) {
                    *pairs
                        .entry((theirs, ours, y.div_euclid(16) * 16))
                        .or_insert(0u32) += 1;
                }
            }
            for (i, theirs) in unpack(&chunk["biomes"]).into_iter().enumerate() {
                let (x, y, z) = (i / 1984, (i % 124) as i32 - 64, i / 124 % 16);
                let ours = proto.biomes.at_block(x as u8, y, z as u8);
                biomes += u32::from(ours != u16::from(theirs));
            }
        }
        println!(
            "seed {seed}: open for rock {open}, rock for open {shut}, other {other}, biomes {biomes}"
        );
        println!("(BDS, ours, from y): {pairs:?}");
        assert!(open <= too_open, "seed {seed}: {open} blocks are open");
        assert!(shut <= too_shut, "seed {seed}: {shut} blocks are rock");
        assert!(
            other <= too_other,
            "seed {seed}: {other} blocks hold others"
        );
        assert_eq!(biomes, 0, "seed {seed}: blocks with another biome");
    }
}

/// Every block of nine chunks BDS saved, by name.
struct Whole {
    seed: i64,
    chunks: Vec<(ChunkPos, Vec<String>)>,
}

impl Whole {
    fn load(name: &str) -> Self {
        use base64::Engine;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let bytes = std::fs::read(root.join(name)).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!((&raw["y0"], &raw["height"]), (&(-64).into(), &384.into()));
        let states = raw["palette"].as_array().unwrap().iter();
        let names: Vec<&str> = states
            .map(|state| state.as_str().unwrap().split('|').next().unwrap())
            .collect();
        let chunks = raw["chunks"].as_array().unwrap().iter().map(|chunk| {
            let axis = |axis: &str| chunk[axis].as_i64().unwrap() as i32;
            let packed = base64::engine::general_purpose::STANDARD
                .decode(chunk["blocks"].as_str().unwrap())
                .unwrap();
            let mut cells = Vec::new();
            let mut inflate = flate2::read::ZlibDecoder::new(packed.as_slice());
            std::io::Read::read_to_end(&mut inflate, &mut cells).unwrap();
            let blocks = cells
                .chunks_exact(2)
                .map(|cell| names[usize::from(u16::from_le_bytes([cell[0], cell[1]]))].to_owned())
                .collect();
            (ChunkPos::new(axis("x"), axis("z")), blocks)
        });
        Self {
            seed: raw["seed"].as_i64().unwrap(),
            chunks: chunks.collect(),
        }
    }

    /// Per block BDS's amount, ours, and how many are at the same places.
    fn compare(&self) -> std::collections::BTreeMap<String, [u32; 3]> {
        let registry = unastar::registry::BlockRegistry::vanilla();
        let pipeline = unastar::world::generator::ChunkPipeline::new(std::sync::Arc::new(
            BedrockGenerator::new(self.seed),
        ));
        let mut amounts = std::collections::BTreeMap::<String, [u32; 3]>::new();
        for (pos, blocks) in &self.chunks {
            let chunk = pipeline.generate(*pos).unwrap();
            for (i, bds) in blocks.iter().enumerate() {
                let (x, z, y) = (
                    (i / 384 / 16) as u8,
                    (i / 384 % 16) as u8,
                    (i % 384) as i16 - 64,
                );
                let ours = registry
                    .get_by_runtime_id(chunk.get_block(x, y, z))
                    .map_or("?", |entry| entry.string_id.as_str());
                amounts.entry(bds.clone()).or_default()[0] += 1;
                amounts.entry(ours.to_owned()).or_default()[1] += 1;
                amounts.entry(bds.clone()).or_default()[2] += u32::from(ours == bds);
            }
        }
        amounts
    }
}

fn compare_whole(name: &'static str) -> std::collections::BTreeMap<String, [u32; 3]> {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let amounts = Whole::load(name).compare();
            println!("{name}: BDS, ours, at the same place");
            for (block, amount) in &amounts {
                println!("  {block} {amount:?}");
            }
            amounts
        })
        .unwrap()
        .join()
        .unwrap()
}

/// Of `blocks` together: BDS's amount, ours, and how many are at the same places.
fn total(amounts: &std::collections::BTreeMap<String, [u32; 3]>, blocks: &[&str]) -> [f64; 3] {
    let of = blocks
        .iter()
        .filter_map(|block| amounts.get(&format!("minecraft:{block}")));
    of.fold([0.0; 3], |sum, amount| {
        std::array::from_fn(|i| sum[i] + f64::from(amount[i]))
    })
}

/// The bands at their places; spikes, which two runs of BDS place differently, by
/// their number.
#[test]
fn sulfur_caves_ratchet_against_bds() {
    for (name, bands) in [
        ("bds_1_26_51_seed_12345_sulfur_caves.json", 0.886),
        ("bds_1_26_51_seed_1_sulfur_caves.json", 0.952),
    ] {
        let amounts = compare_whole(name);
        let [bds, ours, same] = total(&amounts, &["sulfur", "cinnabar"]);
        assert!(same >= bds * bands, "{name}: {same} of {bds}");
        assert!((ours - bds).abs() < bds * 0.05, "{name}: {ours} for {bds}");
        let [bds, ours, _] = total(&amounts, &["sulfur_spike"]);
        assert!(
            (ours - bds).abs() < if bds < 100.0 { 25.0 } else { bds * 0.27 },
            "{ours} for {bds}"
        );
    }
}

/// Poplars by their number: beyond the first of a chunk ours are other trees.
#[test]
fn dappled_forests_ratchet_against_bds() {
    let leaves = [
        "orange_poplar_leaves",
        "red_poplar_leaves",
        "yellow_poplar_leaves",
    ];
    for name in [
        "bds_1_26_51_seed_12345_dappled_forest.json",
        "bds_1_26_51_seed_1_dappled_forest.json",
    ] {
        let amounts = compare_whole(name);
        for (blocks, share) in [
            (&leaves[..], 0.18),
            (&["poplar_log"], 0.25),
            (&["leaf_litter"], 0.18),
        ] {
            let [bds, ours, _] = total(&amounts, blocks);
            assert!(
                (ours - bds).abs() < bds * share,
                "{name}: {ours} for {bds} of {blocks:?}"
            );
        }
        let [bds, _, same] = total(&amounts, &["stone", "deepslate", "tuff", "granite"]);
        assert!(same >= bds * 0.96, "{name}: {same} of {bds}");
    }
}
