//! Comprehensive parity, soundness, laziness, biome tie-breaking, and concurrency tests.

use super::plan::Instr;
use super::{CellWrite, Overworld, TerrainBlock};
use crate::overworld_settings::{HEIGHT, MIN_Y};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

const SEEDS: [i64; 5] = [0, 7, -7, 42, 114_862_964_781_274_189];
const CHUNKS: [(i32, i32); 3] = [(0, 0), (-1, -1), (1000, -1000)];

fn put(root: &Path, key: &str, value: Value) {
    let path = root.join("worldgen_data").join(format!("{key}.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value.to_string()).unwrap();
}

thread_local! {
    pub(super) static GRADIENT_LANES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static NOISE_BATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Only y=64..72 crosses zero. Only its second four-lane batch selects noise.
#[test]
fn proven_layers_and_lazy_range_work_budget() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "noise/base",
        json!({"firstOctave": -4, "amplitudes": [1.0]}),
    );
    put(
        dir.path(),
        "density_function/slope",
        json!({
            "type": "minecraft:y_clamped_gradient", "from_y": 0, "to_y": 136,
            "from_value": 68.0, "to_value": -68.0
        }),
    );
    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": MIN_Y, "height": HEIGHT, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {"final_density": {
                "type": "minecraft:range_choice", "input": "minecraft:slope",
                "min_inclusive": -2.5, "max_exclusive": -0.5,
                "when_in_range": {"type": "minecraft:noise", "noise": "minecraft:base",
                                  "xz_scale": 1.0, "y_scale": 1.0},
                "when_out_of_range": "minecraft:slope"
            }}
        }),
    );
    let world = Overworld::load(7, Some(dir.path()), None).unwrap();
    assert_eq!(world.pre_sky_top_y(), 72);
    let mut blocks = 0;
    let mut volumes = [0; 4];
    GRADIENT_LANES.set(0);
    NOISE_BATCHES.set(0);
    world.fill_cells(0, 0, |write| match write {
        CellWrite::Block { y, .. } => {
            assert!((64..72).contains(&y));
            blocks += 1;
        }
        CellWrite::Box(b, kind) => {
            volumes[kind as usize] +=
                i32::from(b.x1 - b.x0) * i32::from(b.z1 - b.z0) * (b.y1 - b.y0);
        }
    });
    assert_eq!(volumes[TerrainBlock::Bedrock as usize], 256);
    assert_eq!(
        volumes[TerrainBlock::Stone as usize],
        256 * (64 - MIN_Y - 1)
    );
    assert_eq!(
        volumes[TerrainBlock::Air as usize],
        256 * (MIN_Y + HEIGHT - 72)
    );
    assert_eq!(blocks, 256 * 8);
    assert_eq!(GRADIENT_LANES.get(), blocks);
    assert_eq!(NOISE_BATCHES.get(), 256);
}

/// Build a realistic Overworld-style worldgen fixture exercising blended noise,
/// shifted/weird samplers, splines, top/bottom gradients, lazy RangeChoices,
/// bounded Min/Max, post-interpolation nonlinear ops, and a 6-axis biome table.
fn overworld_like_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, first, amps) in [
        ("temperature", -8, vec![1.5, 0.0, 1.0, 0.0, 0.0, 0.0]),
        ("vegetation", -7, vec![1.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
        ("continentalness", -9, vec![1.0, 1.0, 2.0, 2.0, 2.0, 1.0]),
        ("erosion", -9, vec![1.0, 1.0, 0.0, 1.0, 1.0]),
        ("ridge", -7, vec![1.0, 2.0, 1.0, 0.0, 0.0, 0.0]),
        ("offset", -3, vec![1.0, 1.0, 1.0, 0.0]),
        ("cave_layer", -8, vec![1.0]),
        ("spaghetti_3d", -6, vec![1.0, 0.5]),
        ("noodle", -8, vec![1.0]),
        ("noodle_ridge", -7, vec![1.0, 0.5]),
        ("surface_detail", -4, vec![1.0, 0.25]),
    ] {
        put(
            dir.path(),
            &format!("noise/{name}"),
            json!({"firstOctave": first, "amplitudes": amps}),
        );
    }

    put(
        dir.path(),
        "density_function/shift_x",
        json!({"type": "minecraft:shift_a", "argument": "minecraft:offset"}),
    );
    put(
        dir.path(),
        "density_function/shift_z",
        json!({"type": "minecraft:shift_b", "argument": "minecraft:offset"}),
    );

    let shifted_2d = |noise: &str| {
        json!({
            "type": "minecraft:shifted_noise",
            "noise": noise,
            "xz_scale": 0.25,
            "y_scale": 0.0,
            "shift_x": "minecraft:shift_x",
            "shift_y": 0.0,
            "shift_z": "minecraft:shift_z"
        })
    };

    put(
        dir.path(),
        "density_function/continents",
        shifted_2d("minecraft:continentalness"),
    );
    put(
        dir.path(),
        "density_function/erosion",
        shifted_2d("minecraft:erosion"),
    );
    put(
        dir.path(),
        "density_function/ridges",
        shifted_2d("minecraft:ridge"),
    );

    put(
        dir.path(),
        "density_function/offset_spline",
        json!({
            "type": "minecraft:spline",
            "spline": {
                "coordinate": "minecraft:continents",
                "points": [
                    {"location": -0.6, "derivative": 0.0, "value": -0.35},
                    {
                        "location": 0.0,
                        "derivative": 0.2,
                        "value": {
                            "coordinate": "minecraft:erosion",
                            "points": [
                                {"location": -0.5, "derivative": 0.0, "value": 0.25},
                                {"location": 0.5, "derivative": 0.0, "value": -0.05}
                            ]
                        }
                    },
                    {"location": 0.7, "derivative": 0.0, "value": 0.3}
                ]
            }
        }),
    );

    put(
        dir.path(),
        "density_function/depth",
        json!({
            "type": "minecraft:add",
            "argument1": {
                "type": "minecraft:y_clamped_gradient",
                "from_y": -64,
                "to_y": 320,
                "from_value": 1.5,
                "to_value": -1.5
            },
            "argument2": "minecraft:offset_spline"
        }),
    );

    put(
        dir.path(),
        "density_function/spaghetti_caves",
        json!({
            "type": "minecraft:add",
            "argument1": -0.08,
            "argument2": {
                "type": "minecraft:weird_scaled_sampler",
                "input": {
                    "type": "minecraft:noise",
                    "noise": "minecraft:cave_layer",
                    "xz_scale": 1.0,
                    "y_scale": 2.0
                },
                "noise": "minecraft:spaghetti_3d",
                "rarity_value_mapper": "type_1"
            }
        }),
    );

    put(
        dir.path(),
        "density_function/noodle_caves",
        json!({
            "type": "minecraft:range_choice",
            "input": {
                "type": "minecraft:y_clamped_gradient",
                "from_y": -64,
                "to_y": 320,
                "from_value": -64.0,
                "to_value": 320.0
            },
            "min_inclusive": -60.0,
            "max_exclusive": 180.0,
            "when_in_range": {
                "type": "minecraft:range_choice",
                "input": {
                    "type": "minecraft:noise",
                    "noise": "minecraft:noodle",
                    "xz_scale": 1.0,
                    "y_scale": 1.0
                },
                "min_inclusive": -1000000.0,
                "max_exclusive": 0.0,
                "when_in_range": 64.0,
                "when_out_of_range": {
                    "type": "minecraft:add",
                    "argument1": -0.075,
                    "argument2": {
                        "type": "minecraft:abs",
                        "argument": {
                            "type": "minecraft:noise",
                            "noise": "minecraft:noodle_ridge",
                            "xz_scale": 2.6666666666666665,
                            "y_scale": 2.6666666666666665
                        }
                    }
                }
            },
            "when_out_of_range": 64.0
        }),
    );

    let blended = json!({
        "type": "minecraft:old_blended_noise",
        "xz_scale": 0.25,
        "y_scale": 0.125,
        "xz_factor": 80.0,
        "y_factor": 160.0,
        "smear_scale_multiplier": 8.0
    });
    let base_terrain = json!({
        "type": "minecraft:add",
        "argument1": {
            "type": "minecraft:mul",
            "argument1": 4.0,
            "argument2": {
                "type": "minecraft:quarter_negative",
                "argument": {
                    "type": "minecraft:mul",
                    "argument1": "minecraft:depth",
                    "argument2": 0.9
                }
            }
        },
        "argument2": {
            "type": "minecraft:mul",
            "argument1": 0.35,
            "argument2": blended
        }
    });

    let with_slides = json!({
        "type": "minecraft:add",
        "argument1": {
            "type": "minecraft:add",
            "argument1": base_terrain,
            "argument2": {
                "type": "minecraft:y_clamped_gradient",
                "from_y": 176,
                "to_y": 248,
                "from_value": 0.0,
                "to_value": -8.0
            }
        },
        "argument2": {
            "type": "minecraft:y_clamped_gradient",
            "from_y": -64,
            "to_y": -48,
            "from_value": 6.0,
            "to_value": 0.0
        }
    });
    put(dir.path(), "density_function/sloped_cheese", with_slides);

    let raw_final = json!({
        "type": "minecraft:min",
        "argument1": {
            "type": "minecraft:range_choice",
            "input": "minecraft:sloped_cheese",
            "min_inclusive": -1000000.0,
            "max_exclusive": 1.5625,
            "when_in_range": "minecraft:sloped_cheese",
            "when_out_of_range": {
                "type": "minecraft:min",
                "argument1": "minecraft:sloped_cheese",
                "argument2": "minecraft:spaghetti_caves"
            }
        },
        "argument2": "minecraft:noodle_caves"
    });

    let final_density = json!({
        "type": "minecraft:clamp",
        "min": -64.0,
        "max": 64.0,
        "input": {
            "type": "minecraft:squeeze",
            "argument": {
                "type": "minecraft:mul",
                "argument1": 0.64,
                "argument2": {
                    "type": "minecraft:interpolated",
                    "argument": raw_final
                }
            }
        }
    });

    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": final_density,
                "temperature": shifted_2d("minecraft:temperature"),
                "vegetation": shifted_2d("minecraft:vegetation"),
                "continents": "minecraft:continents",
                "erosion": "minecraft:erosion",
                "depth": "minecraft:depth",
                "ridges": "minecraft:ridges"
            }
        }),
    );

    let biome_table = json!({
        "biomes": [
            {"biome": "minecraft:ocean", "parameters": {"temperature": [-1.0, 1.0], "humidity": [-1.0, 1.0], "continentalness": [-1.0, -0.2], "erosion": [-1.0, 1.0], "depth": 0.0, "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:plains", "parameters": {"temperature": [-0.2, 0.3], "humidity": [-0.3, 0.3], "continentalness": [-0.2, 0.4], "erosion": [-1.0, 1.0], "depth": 0.0, "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:forest", "parameters": {"temperature": [-0.2, 0.3], "humidity": [0.3, 1.0], "continentalness": [-0.2, 0.4], "erosion": [-1.0, 1.0], "depth": 0.0, "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:desert", "parameters": {"temperature": [0.3, 1.0], "humidity": [-1.0, 0.0], "continentalness": [-0.2, 1.0], "erosion": [-1.0, 1.0], "depth": 0.0, "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:jungle", "parameters": {"temperature": [0.3, 1.0], "humidity": [0.0, 1.0], "continentalness": [-0.2, 1.0], "erosion": [-1.0, 1.0], "depth": 0.0, "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:taiga", "parameters": {"temperature": [-1.0, -0.2], "humidity": [-1.0, 1.0], "continentalness": [-0.2, 1.0], "erosion": [-1.0, 1.0], "depth": 0.0, "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:stony_peaks", "parameters": {"temperature": [-0.2, 1.0], "humidity": [-1.0, 1.0], "continentalness": [0.4, 1.0], "erosion": [-1.0, 0.0], "depth": 0.0, "weirdness": [0.2, 1.0], "offset": 0.0}},
            {"biome": "minecraft:dripstone_caves", "parameters": {"temperature": [-1.0, 1.0], "humidity": [-1.0, 0.0], "continentalness": [-1.0, 1.0], "erosion": [-1.0, 1.0], "depth": [0.2, 0.9], "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:lush_caves", "parameters": {"temperature": [-1.0, 1.0], "humidity": [0.0, 1.0], "continentalness": [-1.0, 1.0], "erosion": [-1.0, 1.0], "depth": [0.2, 0.9], "weirdness": [-1.0, 1.0], "offset": 0.0}},
            {"biome": "minecraft:deep_dark", "parameters": {"temperature": [-1.0, 1.0], "humidity": [-1.0, 1.0], "continentalness": [-1.0, 1.0], "erosion": [-1.0, 1.0], "depth": 1.1, "weirdness": [-1.0, 1.0], "offset": 0.0}}
        ]
    });
    fs::write(
        dir.path().join("biome_parameters_overworld.json"),
        biome_table.to_string(),
    )
    .unwrap();
    dir
}

fn naive_blocks(world: &Overworld, x: i32, z: i32) -> Vec<TerrainBlock> {
    let h = HEIGHT as usize;
    let mut out = vec![TerrainBlock::Air; 16 * 16 * h];
    let sea = world.sea_level();
    world.fill_density_naive(x, z, |dx, y, dz, vals| {
        for (lane, d) in vals.into_iter().enumerate() {
            let by = y + lane as i32;
            let block = if by == MIN_Y {
                TerrainBlock::Bedrock
            } else if d > 0.0 {
                TerrainBlock::Stone
            } else if by < sea {
                TerrainBlock::Water
            } else {
                TerrainBlock::Air
            };
            out[(usize::from(dx) * 16 + usize::from(dz)) * h + (by - MIN_Y) as usize] = block;
        }
    });
    out
}

#[test]
fn full_chunk_bit_exact_density_block_and_biome_parity_across_seeds_and_coords() {
    let dir = overworld_like_fixture();
    let h = HEIGHT as usize;

    for seed in SEEDS {
        let world = Overworld::load(seed, Some(dir.path()), None).unwrap();

        assert!(
            world.pre_sky_top_y() < MIN_Y + HEIGHT,
            "seed={seed}: expected pre_sky_top_y < 320, got {}",
            world.pre_sky_top_y()
        );
        assert!(
            world.corners.batch.instrs.iter().any(|i| matches!(
                i,
                Instr::Range { yes_len, no_len, .. } if *yes_len > 0 || *no_len > 0
            )),
            "expected lazy Instr::Range with deferred branch ops"
        );
        assert!(
            world
                .corners
                .batch
                .instrs
                .iter()
                .any(|i| matches!(i, Instr::BoundGuard { body_len, .. } if *body_len > 0)),
            "expected Instr::BoundGuard on bounded Min/Max"
        );

        for (cx, cz) in CHUNKS {
            let (ox, oz) = (cx * 16, cz * 16);

            // 1. Bit-exact f64 density parity (lazy + corner cache vs brute-force naive).
            let mut naive_dens = vec![0u64; 16 * 16 * h];
            world.fill_density_naive(ox, oz, |dx, y, dz, vals| {
                let base = (usize::from(dx) * 16 + usize::from(dz)) * h + (y - MIN_Y) as usize;
                for (lane, v) in vals.into_iter().enumerate() {
                    naive_dens[base + lane] = v.to_bits();
                }
            });
            let mut opt_dens = vec![0u64; 16 * 16 * h];
            world.fill_density(ox, oz, |dx, y, dz, vals| {
                let base = (usize::from(dx) * 16 + usize::from(dz)) * h + (y - MIN_Y) as usize;
                for (lane, v) in vals.into_iter().enumerate() {
                    opt_dens[base + lane] = v.to_bits();
                }
            });
            assert_eq!(
                opt_dens, naive_dens,
                "density mismatch at seed={seed}, chunk=({cx},{cz})"
            );

            // 2. Exact block-by-block parity + exact once-per-block coverage in fill_cells.
            let expected_blocks = naive_blocks(&world, ox, oz);
            let mut visited = vec![0u8; 16 * 16 * h];
            let mut actual_blocks = vec![TerrainBlock::Air; 16 * 16 * h];
            let mut box_blocks = 0usize;
            let mut single_blocks = 0usize;
            world.fill_cells(ox, oz, |write| match write {
                CellWrite::Box(b, block) => {
                    for dx in b.x0..b.x1 {
                        for dz in b.z0..b.z1 {
                            let base = (usize::from(dx) * 16 + usize::from(dz)) * h;
                            for y in b.y0..b.y1 {
                                let idx = base + (y - MIN_Y) as usize;
                                visited[idx] += 1;
                                actual_blocks[idx] = block;
                                box_blocks += 1;
                            }
                        }
                    }
                }
                CellWrite::Block {
                    x: dx,
                    y,
                    z: dz,
                    block,
                } => {
                    let idx = (usize::from(dx) * 16 + usize::from(dz)) * h + (y - MIN_Y) as usize;
                    visited[idx] += 1;
                    actual_blocks[idx] = block;
                    single_blocks += 1;
                }
            });
            assert!(
                visited.iter().all(|&c| c == 1),
                "every block must be covered exactly once at seed={seed}, chunk=({cx},{cz})"
            );
            assert!(
                box_blocks > single_blocks,
                "expected cell interval proving to skip majority of blocks (box={box_blocks}, single={single_blocks})"
            );
            assert_eq!(
                actual_blocks, expected_blocks,
                "block mismatch at seed={seed}, chunk=({cx},{cz})"
            );

            let mut flat_blocks = vec![TerrainBlock::Air; 16 * 16 * h];
            world.fill_blocks(ox, oz, &mut flat_blocks);
            assert_eq!(flat_blocks, expected_blocks);

            // 3. Exact sequence + biome parity vs base stateful `fill_biomes_naive`.
            let mut opt_biomes = Vec::with_capacity(1536);
            world.fill_biomes(ox, oz, |qx, qy, qz, name| {
                opt_biomes.push((qx, qy, qz, name.to_owned()));
            });
            let mut naive_biomes = Vec::with_capacity(1536);
            world.fill_biomes_naive(ox, oz, |qx, qy, qz, name| {
                naive_biomes.push((qx, qy, qz, name.to_owned()));
            });
            assert_eq!(
                opt_biomes, naive_biomes,
                "biome mismatch at seed={seed} chunk=({cx},{cz})"
            );
        }
    }
}

#[test]
fn nested_shared_range_choices_respect_instruction_budget_and_stay_bit_exact() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "noise/base",
        json!({"firstOctave": -4, "amplitudes": [1.0]}),
    );
    let y_grad = json!({
        "type": "minecraft:y_clamped_gradient",
        "from_y": -64,
        "to_y": 320,
        "from_value": -1.0,
        "to_value": 1.0
    });
    put(
        dir.path(),
        "density_function/r_0",
        json!({
            "type": "minecraft:noise",
            "noise": "minecraft:base",
            "xz_scale": 0.25,
            "y_scale": 0.25
        }),
    );
    // 30 nested shared-branch RangeChoice nodes (would emit >2^30 instructions without a shared budget).
    for i in 1..=30 {
        let prev = format!("minecraft:r_{}", i - 1);
        let threshold = -0.9 + (i as f64) * 0.06;
        put(
            dir.path(),
            &format!("density_function/r_{i}"),
            json!({
                "type": "minecraft:range_choice",
                "input": y_grad,
                "min_inclusive": threshold,
                "max_exclusive": threshold + 0.5,
                "when_in_range": {"type": "minecraft:add", "argument1": prev, "argument2": 0.01},
                "when_out_of_range": {"type": "minecraft:add", "argument1": prev, "argument2": -0.01}
            }),
        );
    }
    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": "minecraft:r_30"
            }
        }),
    );

    let started = Instant::now();
    let world = Overworld::load(7, Some(dir.path()), None).unwrap();
    let plan = &world.router.roots["final_density"].plan;
    assert!(
        plan.batch.instrs.len() < 32_768,
        "expected bounded instruction count, got {} (in {:?})",
        plan.batch.instrs.len(),
        started.elapsed()
    );

    let graph = &world.router.graph;
    for ys in [[-64, -16, 40, 200], [-32, 0, 64, 319], [10, 11, 12, 13]] {
        let opt = world.density4(17, ys, -29);
        let mut r = vec![super::eval::V::splat(0.); graph.ops.len()];
        graph.run_naive(&plan.naive_column, &mut r, 17, [0; 4], -29);
        graph.run_naive(&plan.naive_batch, &mut r, 17, ys, -29);
        let naive = r[world.density].to_array();
        assert_eq!(opt.map(f64::to_bits), naive.map(f64::to_bits), "ys={ys:?}");
    }
}

#[test]
fn lazy_range_shared_dag_memo_and_static_folds_match_naive_bit_for_bit() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "noise/a",
        json!({"firstOctave": -4, "amplitudes": [1.0, 0.5]}),
    );
    put(
        dir.path(),
        "noise/b",
        json!({"firstOctave": -3, "amplitudes": [1.0]}),
    );

    put(
        dir.path(),
        "density_function/shared_branch",
        json!({
            "type": "minecraft:add",
            "argument1": {"type": "minecraft:noise", "noise": "minecraft:a", "xz_scale": 0.5, "y_scale": 0.5},
            "argument2": {"type": "minecraft:noise", "noise": "minecraft:b", "xz_scale": 0.25, "y_scale": 0.25}
        }),
    );
    let y_grad = json!({"type": "minecraft:y_clamped_gradient", "from_y": 0, "to_y": 16, "from_value": 0.0, "to_value": 16.0});
    let r1 = json!({
        "type": "minecraft:range_choice",
        "input": y_grad,
        "min_inclusive": 2.0,
        "max_exclusive": 10.0,
        "when_in_range": "minecraft:shared_branch",
        "when_out_of_range": -1.25
    });
    let r2 = json!({
        "type": "minecraft:range_choice",
        "input": y_grad,
        "min_inclusive": 6.0,
        "max_exclusive": 14.0,
        "when_in_range": "minecraft:shared_branch",
        "when_out_of_range": 2.5
    });
    let folded_range = json!({
        "type": "minecraft:range_choice",
        "input": {"type": "minecraft:clamp", "input": "minecraft:shared_branch", "min": 0.0, "max": 1.0},
        "min_inclusive": -2.0,
        "max_exclusive": 2.0,
        "when_in_range": 0.25,
        "when_out_of_range": {"type": "minecraft:invert", "argument": 0.0}
    });
    let folded_min = json!({
        "type": "minecraft:min",
        "argument1": {"type": "minecraft:clamp", "input": y_grad, "min": -5.0, "max": -1.0},
        "argument2": {"type": "minecraft:clamp", "input": "minecraft:shared_branch", "min": 1.0, "max": 5.0}
    });

    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": {
                    "type": "minecraft:add",
                    "argument1": {"type": "minecraft:add", "argument1": r1, "argument2": r2},
                    "argument2": {"type": "minecraft:add", "argument1": folded_range, "argument2": folded_min}
                }
            }
        }),
    );

    let world = Overworld::load(99, Some(dir.path()), None).unwrap();
    let plan = &world.router.roots["final_density"].plan;
    assert!(
        plan.batch.uses_memo,
        "shared subgraph across two RangeChoices should enable MemoOp"
    );
    assert!(
        plan.column
            .instrs
            .iter()
            .chain(&plan.batch.instrs)
            .any(|i| matches!(i, Instr::Copy { .. })),
        "statically dominated Range/Min should emit Instr::Copy"
    );

    let graph = &world.router.graph;
    for ys in [
        [-4, -2, 0, 1],
        [0, 1, 2, 3],
        [2, 3, 4, 5],
        [5, 6, 7, 8],
        [8, 9, 10, 11],
        [12, 13, 14, 15],
        [14, 15, 16, 20],
    ] {
        let opt = world.density4(13, ys, -27);
        let mut r = vec![super::eval::V::splat(0.); graph.ops.len()];
        graph.run_naive(&plan.naive_column, &mut r, 13, [0; 4], -27);
        graph.run_naive(&plan.naive_batch, &mut r, 13, ys, -27);
        let naive = r[world.density].to_array();
        assert_eq!(opt.map(f64::to_bits), naive.map(f64::to_bits), "ys={ys:?}");
    }
}

#[test]
fn negative_smear_extreme_spline_and_extreme_noise_scales_fall_back_soundly() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "noise/detail",
        json!({"firstOctave": -3, "amplitudes": [1.0]}),
    );

    // 1. Negative smear_scale_multiplier (-100) can exceed 2.0 in smeared Perlin noise;
    // interval analysis must fall back to ANY so pruning never misclassifies blocks.
    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": {
                    "type": "minecraft:add",
                    "argument1": -2.1,
                    "argument2": {
                        "type": "minecraft:old_blended_noise",
                        "xz_scale": 0.25,
                        "y_scale": 0.125,
                        "xz_factor": 80.0,
                        "y_factor": 160.0,
                        "smear_scale_multiplier": -100.0
                    }
                }
            }
        }),
    );
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    assert!(
        world.router.graph.all_intervals(None)[world.density].may_be_nan,
        "negative smear_scale_multiplier must widen BlendedNoise to Interval::ANY"
    );
    let expected = naive_blocks(&world, 0, 0);
    let mut actual = vec![TerrainBlock::Air; expected.len()];
    world.fill_blocks(0, 0, &mut actual);
    assert_eq!(actual, expected);

    // 2. Spline whose f32 width (`b.at - a.at`) or `slope * width` overflows f32 must widen to ANY.
    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": {
                    "type": "minecraft:spline",
                    "spline": {
                        "coordinate": {"type": "minecraft:y_clamped_gradient", "from_y": -64, "to_y": 320, "from_value": -1.0, "to_value": 1.0},
                        "points": [
                            {"location": -2.0e38, "derivative": 1.0e30, "value": 1.0},
                            {"location": 2.0e38, "derivative": -1.0e30, "value": 1.0}
                        ]
                    }
                }
            }
        }),
    );
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    assert!(
        world.router.graph.all_intervals(None)[world.density].may_be_nan,
        "f32-overflowing spline segment must widen to Interval::ANY"
    );
    let expected = naive_blocks(&world, 0, 0);
    let mut actual = vec![TerrainBlock::Air; expected.len()];
    world.fill_blocks(0, 0, &mut actual);
    assert_eq!(actual, expected);

    // 3. Extreme finite Noise scale (`1e308`) overflows coord * scale -> wrap(inf) = NaN;
    // must widen to ANY so cell proving never assumes finite bounds.
    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": {
                    "type": "minecraft:add",
                    "argument1": 100.0,
                    "argument2": {
                        "type": "minecraft:noise",
                        "noise": "minecraft:detail",
                        "xz_scale": 1.0e308,
                        "y_scale": 1.0
                    }
                }
            }
        }),
    );
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    assert!(
        world.router.graph.all_intervals(None)[world.density].may_be_nan,
        "extreme noise scale must widen to Interval::ANY"
    );
    let expected = naive_blocks(&world, 16, 16);
    let mut actual = vec![TerrainBlock::Air; expected.len()];
    world.fill_blocks(16, 16, &mut actual);
    assert_eq!(actual, expected);
}

#[test]
fn non_interpolated_material_noise_and_nan_corners_stay_sound() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "noise/detail",
        json!({"firstOctave": -3, "amplitudes": [1.0]}),
    );
    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": {
                    "type": "minecraft:add",
                    "argument1": {
                        "type": "minecraft:interpolated",
                        "argument": {
                            "type": "minecraft:y_clamped_gradient",
                            "from_y": 0,
                            "to_y": 128,
                            "from_value": 4.0,
                            "to_value": -4.0
                        }
                    },
                    "argument2": {
                        "type": "minecraft:noise",
                        "noise": "minecraft:detail",
                        "xz_scale": 0.5,
                        "y_scale": 0.5
                    }
                }
            }
        }),
    );
    let world = Overworld::load(-7, Some(dir.path()), None).unwrap();
    let expected = naive_blocks(&world, -16, 32);
    let mut actual = vec![TerrainBlock::Air; expected.len()];
    world.fill_blocks(-16, 32, &mut actual);
    assert_eq!(actual, expected);

    put(
        dir.path(),
        "noise_settings/overworld",
        json!({
            "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
            "sea_level": 63,
            "noise_router": {
                "final_density": {
                    "type": "minecraft:interpolated",
                    "argument": {
                        "type": "minecraft:invert",
                        "argument": {
                            "type": "minecraft:y_clamped_gradient",
                            "from_y": 0,
                            "to_y": 64,
                            "from_value": -1.0,
                            "to_value": 1.0
                        }
                    }
                }
            }
        }),
    );
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    let expected = naive_blocks(&world, 0, 0);
    let mut actual = vec![TerrainBlock::Air; expected.len()];
    world.fill_blocks(0, 0, &mut actual);
    assert_eq!(actual, expected);
}

#[test]
fn fill_biomes_preserves_native_stateful_section_tie_breaking_in_all_modes() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "noise/t",
        json!({"firstOctave": -5, "amplitudes": [1.0]}),
    );

    // Biome table designed so stateful section->X->Y->Z tie-breaking differs from cold search:
    // adjacent qz quarts move from `high_a` (depth=1.0) onto the exact tie midpoint (depth=0.5)
    // between `low_a` (depth=0.0) and `high_a` (depth=1.0), where stateful search retains `high_a`.
    let tie_table = json!({
        "biomes": [
            {"biome": "minecraft:low_a", "parameters": {"temperature": [-1.0, 1.0], "humidity": 0.0, "continentalness": 0.0, "erosion": 0.0, "depth": 0.0, "weirdness": 0.0, "offset": 0.0}},
            {"biome": "minecraft:low_overlap", "parameters": {"temperature": [-1.0, 1.0], "humidity": 0.0, "continentalness": 0.0, "erosion": 0.0, "depth": 0.0, "weirdness": 0.0, "offset": 0.0}},
            {"biome": "minecraft:high_a", "parameters": {"temperature": [-1.0, 1.0], "humidity": 0.0, "continentalness": 0.0, "erosion": 0.0, "depth": 1.0, "weirdness": 0.0, "offset": 0.0}},
            {"biome": "minecraft:high_overlap", "parameters": {"temperature": [-1.0, 1.0], "humidity": 0.0, "continentalness": 0.0, "erosion": 0.0, "depth": 1.0, "weirdness": 0.0, "offset": 0.0}}
        ]
    });
    fs::write(
        dir.path().join("biome_parameters_overworld.json"),
        tie_table.to_string(),
    )
    .unwrap();

    let modes: [(&str, Value, Value); 3] = [
        (
            "single_varying_depth",
            json!({"type": "minecraft:noise", "noise": "minecraft:t", "xz_scale": 0.25, "y_scale": 0.0}),
            // Moves from depth=1.0 (bottom) through exact midpoint depth=0.5 to depth=0.0 (top).
            json!({"type": "minecraft:y_clamped_gradient", "from_y": -64, "to_y": 320, "from_value": 1.0, "to_value": 0.0}),
        ),
        (
            "all_constant",
            json!({"type": "minecraft:noise", "noise": "minecraft:t", "xz_scale": 0.25, "y_scale": 0.0}),
            json!(0.5),
        ),
        (
            "multi_varying",
            json!({"type": "minecraft:y_clamped_gradient", "from_y": -64, "to_y": 320, "from_value": -1.0, "to_value": 1.0}),
            json!({"type": "minecraft:y_clamped_gradient", "from_y": -64, "to_y": 320, "from_value": 1.0, "to_value": 0.0}),
        ),
    ];

    for (label, temp, depth) in modes {
        put(
            dir.path(),
            "noise_settings/overworld",
            json!({
                "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
                "sea_level": 63,
                "noise_router": {
                    "final_density": 0.0,
                    "temperature": temp,
                    "vegetation": 0.0,
                    "continents": 0.0,
                    "erosion": 0.0,
                    "depth": depth,
                    "ridges": 0.0
                }
            }),
        );
        let world = Overworld::load(42, Some(dir.path()), None).unwrap();
        let mut opt = Vec::with_capacity(1536);
        world.fill_biomes(-16, 32, |qx, qy, qz, name| {
            opt.push((qx, qy, qz, name.to_owned()));
        });
        let mut naive = Vec::with_capacity(1536);
        world.fill_biomes_naive(-16, 32, |qx, qy, qz, name| {
            naive.push((qx, qy, qz, name.to_owned()));
        });
        assert_eq!(opt, naive, "stateful tie-break mismatch in mode={label}");

        // Confirm the single-varying fixture actually exercises a stateful tie that differs from cold search!
        if label == "single_varying_depth" {
            let mut saw_stateful_diff = false;
            for &(qx, qy, qz, ref name) in &opt {
                let cold = world
                    .biome(
                        -16 + qx as i32 * 4,
                        MIN_Y + qy as i32 * 4,
                        32 + qz as i32 * 4,
                    )
                    .unwrap();
                if name != cold {
                    saw_stateful_diff = true;
                    break;
                }
            }
            assert!(
                saw_stateful_diff,
                "expected fixture to exercise a stateful tie differing from cold search"
            );
        }
    }
}

#[test]
fn shared_corner_cache_matches_naive_across_adjacent_and_concurrent_chunks() {
    let dir = overworld_like_fixture();
    let world = Arc::new(Overworld::load(42, Some(dir.path()), None).unwrap());
    let h = HEIGHT as usize;

    for cx in -1..=1 {
        for cz in -1..=1 {
            let (ox, oz) = (cx * 16, cz * 16);
            let mut blocks = vec![TerrainBlock::Air; 16 * 16 * h];
            world.fill_blocks(ox, oz, &mut blocks);
            assert_eq!(blocks, naive_blocks(&world, ox, oz));

            let mut opt_dens = vec![0u64; 16 * 16 * h];
            world.fill_density(ox, oz, |dx, y, dz, vals| {
                let base = (usize::from(dx) * 16 + usize::from(dz)) * h + (y - MIN_Y) as usize;
                for (lane, v) in vals.into_iter().enumerate() {
                    opt_dens[base + lane] = v.to_bits();
                }
            });
            let mut naive_dens = vec![0u64; 16 * 16 * h];
            world.fill_density_naive(ox, oz, |dx, y, dz, vals| {
                let base = (usize::from(dx) * 16 + usize::from(dz)) * h + (y - MIN_Y) as usize;
                for (lane, v) in vals.into_iter().enumerate() {
                    naive_dens[base + lane] = v.to_bits();
                }
            });
            assert_eq!(opt_dens, naive_dens);
        }
    }

    let expected_origin = naive_blocks(&world, 0, 0);
    let expected_east = naive_blocks(&world, 16, 0);
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let world = Arc::clone(&world);
            let exp0 = &expected_origin;
            let exp1 = &expected_east;
            scope.spawn(move || {
                let mut buf = vec![TerrainBlock::Air; 16 * 16 * h];
                for iter in 0..4 {
                    let cx = (worker + iter) % 2;
                    world.fill_blocks(cx * 16, 0, &mut buf);
                    assert_eq!(&buf, if cx == 0 { exp0 } else { exp1 });
                }
            });
        }
    });
}

#[test]
fn measure_overworld_like_chunk_speedup() {
    let dir = overworld_like_fixture();
    let world = Overworld::load(42, Some(dir.path()), None).unwrap();
    let h = HEIGHT as usize;
    let chunks = if cfg!(debug_assertions) { 4 } else { 64 };

    let t0 = Instant::now();
    let mut naive_sum = 0usize;
    for i in 0..chunks {
        let (ox, oz) = ((i % 8) * 16, (i / 8) * 16);
        let sea = world.sea_level();
        world.fill_density_naive(ox, oz, |_, y, _, vals| {
            for (lane, d) in vals.into_iter().enumerate() {
                let by = y + lane as i32;
                if by != MIN_Y && (d > 0.0 || by < sea) {
                    naive_sum += 1;
                }
            }
        });
    }
    let naive_elapsed = t0.elapsed();

    let t1 = Instant::now();
    let mut blocks = vec![TerrainBlock::Air; 16 * 16 * h];
    let mut opt_sum = 0usize;
    for i in 0..chunks {
        let (ox, oz) = ((i % 8) * 16, (i / 8) * 16);
        world.fill_blocks(ox, oz, &mut blocks);
        opt_sum += blocks
            .iter()
            .filter(|&&b| b == TerrainBlock::Stone || b == TerrainBlock::Water)
            .count();
    }
    let opt_elapsed = t1.elapsed();

    // Measure biome fill speedup directly against base stateful `fill_biomes_naive`.
    let t2 = Instant::now();
    let mut base_biomes = 0usize;
    for i in 0..chunks {
        let (ox, oz) = ((i % 8) * 16, (i / 8) * 16);
        world.fill_biomes_naive(ox, oz, |_, _, _, name| {
            base_biomes += name.len();
        });
    }
    let base_biome_elapsed = t2.elapsed();

    let t3 = Instant::now();
    let mut fast_biomes = 0usize;
    for i in 0..chunks {
        let (ox, oz) = ((i % 8) * 16, (i / 8) * 16);
        world.fill_biomes(ox, oz, |_, _, _, name| {
            fast_biomes += name.len();
        });
    }
    let fast_biome_elapsed = t3.elapsed();

    assert_eq!(base_biomes, fast_biomes);
    assert_eq!(naive_sum, opt_sum);
    eprintln!(
        "{chunks} chunks terrain: base={naive_elapsed:?}, fill_blocks={opt_elapsed:?} ({:.2}x); biomes ({chunks} chunks): base={base_biome_elapsed:?}, fill_biomes={fast_biome_elapsed:?} ({:.2}x)",
        naive_elapsed.as_secs_f64() / opt_elapsed.as_secs_f64().max(1e-9),
        base_biome_elapsed.as_secs_f64() / fast_biome_elapsed.as_secs_f64().max(1e-9),
    );
}
