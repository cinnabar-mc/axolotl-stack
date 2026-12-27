//! Synthetic inputs exercise the default binary without a local game installation.

use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::time::Instant;
use unastar_noise::runtime::Overworld;
use unastar_noise::{BlendedNoise, NativeDoublePerlinNoise, PositionalRandomFactory};

/// Write a single local worldgen registry entry.
fn put(root: &Path, key: &str, value: Value) {
    let path = root.join("worldgen_data").join(format!("{key}.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value.to_string()).unwrap();
}

/// An Overworld with one variable climate axis.
fn settings(density: Value) -> Value {
    json!({
        "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
        "sea_level":63,
        "noise_router":{
            "final_density":density,
            "temperature":{"type":"minecraft:y_clamped_gradient","from_y":-16,"to_y":16,"from_value":-1,"to_value":1},
            "vegetation":0,"continents":0,"erosion":0,"depth":0,"ridges":0
        }
    })
}

/// Prepare the same input layout the import tool writes.
fn fixture(density: Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "noise_settings/overworld", settings(density));
    put(
        dir.path(),
        "noise/test",
        json!({"firstOctave":-3,"amplitudes":[1.0,0.0,0.5]}),
    );
    dir
}

/// Use scalar native samples as the independent reference for each SIMD lane.
#[test]
fn shared_noise_clamp_and_spline_are_bit_exact() {
    let dir = fixture(
        json!({"type":"minecraft:clamp","min":-0.46,"max":0.37,"input":{
            "type":"minecraft:add","argument1":"minecraft:test","argument2":{
                "type":"minecraft:spline","spline":{"coordinate":"minecraft:test","points":[
                    {"location":-0.3,"derivative":0.75,"value":-0.14},
                    {"location":0.2,"derivative":-0.5,"value":{
                        "coordinate":"minecraft:test","points":[{"location":0.0,"derivative":0.25,"value":0.125}]
                    }}
                ]}
            }
        }}),
    );
    put(
        dir.path(),
        "density_function/test",
        json!({"type":"minecraft:noise","noise":"minecraft:test","xz_scale":0.25,"y_scale":0.5}),
    );
    let world = Overworld::load(72, Some(dir.path()), None).unwrap();
    let mut rng = PositionalRandomFactory::new(72).from_hash(hash("minecraft:test"));
    let noise = NativeDoublePerlinNoise::new_java(&mut rng, &[1., 0., 0.5], -3);
    for x in -10..10 {
        let ys = [-57, -2, 41, 203];
        let expected = ys.map(|y| {
            let n = noise.sample_java(x as f64 * 0.25, y as f64 * 0.5, -2.25);
            let f = n as f32;
            let hi = 0.125 + 0.25 * f;
            let value = if f < -0.3 {
                -0.14 + 0.75 * (f + 0.3)
            } else if f < 0.2 {
                unastar_noise::native_density::spline_segment(f, -0.3, 0.2, -0.14, hi, 0.75, -0.5)
            } else {
                hi - 0.5 * (f - 0.2)
            };
            (n + f64::from(value)).clamp(-0.46, 0.37).to_bits()
        });
        assert_eq!(world.density4(x, ys, -9).map(f64::to_bits), expected);
    }
}

/// Reproduce the positional stream key independently of the loader.
fn hash(name: &str) -> (u64, u64) {
    use md5::{Digest, Md5};
    let digest = Md5::digest(name);
    (
        u64::from_be_bytes(digest[..8].try_into().unwrap()),
        u64::from_be_bytes(digest[8..].try_into().unwrap()),
    )
}

#[test]
fn blended_columns_match_scalar_and_measure_throughput() {
    let dir = fixture(
        json!({"type":"minecraft:old_blended_noise","xz_scale":0.25,"y_scale":0.125,"xz_factor":80,"y_factor":160,"smear_scale_multiplier":8}),
    );
    let world = Overworld::load(8, Some(dir.path()), None).unwrap();
    let mut rng = PositionalRandomFactory::new(8).from_hash(hash("minecraft:terrain"));
    let noise = BlendedNoise::new(&mut rng, 0.25, 0.125, 80., 160., 8.);
    let mut column = [0.; 49];
    let started = Instant::now();
    for x in -12..13 {
        world.density_column(x, -64, 8, 14, &mut column);
        std::hint::black_box(&column);
    }
    eprintln!("25 × 49 blended samples in {:?}", started.elapsed());
    for (i, n) in column.iter().enumerate() {
        assert_eq!(
            n.to_bits(),
            noise.sample_java(12., (i as f64) * 8. - 64., 14.).to_bits()
        );
    }
}

#[test]
fn references_reject_cycles_missing_files_and_traversal() {
    for key in [
        "minecraft:cycle",
        "minecraft:missing",
        "minecraft:../outside",
        "minecraft:/abs",
        "other:noise",
    ] {
        let dir = fixture(json!(key));
        put(
            dir.path(),
            "density_function/cycle",
            json!({"type":"minecraft:add","argument1":"minecraft:cycle","argument2":1}),
        );
        assert!(Overworld::load(0, Some(dir.path()), None).is_err(), "{key}");
    }
}

#[test]
fn tree_matches_exhaustive_search_for_both_report_formats() {
    let dir = fixture(json!(1));
    let names: Vec<_> = (0..9).map(|i| format!("minecraft:biome_{i}")).collect();
    let values: Vec<_> = (-4..=4).map(|i| i as f32 / 4.).collect();
    let raw: Vec<_> = names
        .iter()
        .zip(&values)
        .map(|(name, &t)| {
            json!({
                "biome":name,"parameters":{"temperature":t,"humidity":[-1,1],"continentalness":0,
                "erosion":0,"depth":0,"weirdness":0,"offset":0}
            })
        })
        .collect();
    let compact: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, t)| {
            json!([
                i,
                t.to_string(),
                t.to_string(),
                "-1",
                "1",
                "0",
                "0",
                "0",
                "0",
                "0",
                "0",
                "0",
                "0",
                "0"
            ])
        })
        .collect();
    for (path, table) in [
        (
            "reports/biome_parameters/minecraft/overworld.json",
            json!({"biomes":raw}),
        ),
        (
            "java_data/biome_parameters_overworld.json",
            json!({"biomes":names,"points":compact}),
        ),
    ] {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, table.to_string()).unwrap();
        let world = Overworld::load(7, Some(dir.path()), None).unwrap();
        for y in -16i32..=16 {
            if y.rem_euclid(4) == 2 {
                continue;
            }
            let q = y * 625;
            let (nearest, _) = values
                .iter()
                .enumerate()
                .min_by_key(|(_, v)| (q - (**v * 10000.) as i32).pow(2))
                .unwrap();
            assert_eq!(world.biome(3, y, -7), Some(names[nearest].as_str()));
        }
        let mut count = 0;
        world.fill_biomes(-16, 32, |_, qy, _, name| {
            let y = qy as i32 * 4 - 64;
            assert_eq!(name, names[((y / 4 + 4).clamp(0, 8)) as usize]);
            count += 1;
        });
        assert_eq!(count, 1536);
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn fill_uses_bulk_interpolation_order() {
    use unastar_noise::native_density::interpolate_bulk;

    let dir = fixture(json!({"type":"minecraft:interpolated","argument":{
        "type":"minecraft:noise","noise":"minecraft:test","xz_scale":0.25,"y_scale":0.5
    }}));
    let world = Overworld::load(72, Some(dir.path()), None).unwrap();
    let corners = std::array::from_fn(|i| {
        let (x, y, z) = ((i & 4) as i32, (i & 2) as i32 * 4, (i & 1) as i32 * 4);
        world.density4(x, [y; 4], z)[0]
    });
    let mut count = 0;
    world.fill_density(0, 0, |x, y, z, values| {
        if x < 4 && z < 4 && (0..8).contains(&y) {
            for (lane, value) in values.into_iter().enumerate() {
                let ty = f64::from(y + lane as i32) / 8.;
                let expected = interpolate_bulk(&corners, f64::from(x) / 4., ty, f64::from(z) / 4.);
                assert_eq!(value.to_bits(), expected.to_bits());
                count += 1;
            }
        }
    });
    assert_eq!(count, 4 * 8 * 4);
}

#[test]
fn invert_is_a_reciprocal_in_each_lane() {
    let dir = fixture(json!({"type":"minecraft:invert","argument":{
        "type":"minecraft:y_clamped_gradient","from_y":0,"to_y":8,"from_value":-1.0,"to_value":1.0
    }}));
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    assert_eq!(
        world.density4(0, [2, 4, 6, 8], 0),
        [-2., f64::INFINITY, 2., 1.]
    );

    let dir = fixture(json!({"type":"minecraft:invert","argument":-0.0}));
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    assert_eq!(world.density4(0, [0; 4], 0), [f64::NEG_INFINITY; 4]);

    let gradient = |a: f64, b: f64| {
        json!({"type":"minecraft:invert","argument":{
            "type":"minecraft:y_clamped_gradient","from_y":0,"to_y":8,"from_value":a,"to_value":b
        }})
    };
    let mut data = settings(gradient(-0.0, 0.0));
    data["noise_router"]["barrier"] = gradient(0.0, 0.0);
    data["noise_router"]["erosion"] = gradient(0.0, -0.0);
    put(dir.path(), "noise_settings/overworld", data);
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    let (pos, neg) = (f64::INFINITY, f64::NEG_INFINITY);
    let ys = [-1, 0, 8, 9];
    assert_eq!(world.density4(0, ys, 0), [neg, neg, pos, pos]);
    assert_eq!(
        world.sample4("erosion", 0, ys, 0),
        Some([pos, pos, neg, neg])
    );
}

#[test]
fn invert_preserves_the_sign_of_interned_clamp_bounds() {
    let inverse = |min: f64, max: f64, input: f64| {
        json!({"type":"minecraft:invert","argument":{
            "type":"minecraft:clamp","input":input,"min":min,"max":max
        }})
    };
    for input in [-1., 1.] {
        let clamp = |zero| {
            if input < 0. {
                inverse(zero, 1., input)
            } else {
                inverse(-1., zero, input)
            }
        };
        let dir = fixture(clamp(-0.0));
        let mut data = settings(clamp(-0.0));
        data["noise_router"]["erosion"] = clamp(0.0);
        put(dir.path(), "noise_settings/overworld", data);
        let world = Overworld::load(0, Some(dir.path()), None).unwrap();
        assert_eq!(world.density4(0, [0; 4], 0), [f64::NEG_INFINITY; 4]);
        assert_eq!(
            world.sample4("erosion", 0, [0; 4], 0),
            Some([f64::INFINITY; 4])
        );
    }
}

#[test]
fn nonlinear_material_follows_interpolation_and_ranges_are_half_open() {
    let gradient = json!({"type":"minecraft:y_clamped_gradient","from_y":0,"to_y":8,"from_value":-1.0,"to_value":1.0});
    let density = json!({"type":"minecraft:square","argument":{"type":"minecraft:interpolated","argument":gradient}});
    let dir = fixture(density.clone());
    let mut data = settings(density);
    data["noise_router"]["barrier"] = json!({"type":"minecraft:range_choice","input":gradient,
        "min_inclusive":-0.5,"max_exclusive":0.5,"when_in_range":3.0,"when_out_of_range":-4.0});
    data["noise_router"]["preliminary_surface_level"] = json!({"type":"minecraft:find_top_surface",
        "density":gradient,"upper_bound":{"type":"minecraft:invert","argument":0.125},"lower_bound":-64,"cell_height":2});
    put(dir.path(), "noise_settings/overworld", data);
    let world = Overworld::load(0, Some(dir.path()), None).unwrap();
    assert_eq!(
        world.sample4("barrier", 0, [1, 2, 5, 6], 0),
        Some([-4., 3., 3., -4.])
    );
    assert_eq!(
        world.sample4("preliminary_surface_level", 0, [0; 4], 0),
        Some([8.; 4])
    );
    let mut count = 0;
    world.fill_density(-16, 32, |_, y, _, batch| {
        for (lane, v) in batch.into_iter().enumerate() {
            let t = ((y + lane as i32) as f64 / 8.).clamp(0., 1.);
            assert_eq!(v.to_bits(), (2. * t - 1.).powi(2).to_bits());
            count += 1;
        }
    });
    assert_eq!(count, 16 * 16 * 384);
}

#[test]
fn invalid_resources_are_not_silently_ignored() {
    for bad in [
        json!({"type":"minecraft:clamp","input":0,"min":1,"max":-1}),
        json!({"type":"minecraft:spline","spline":{"coordinate":0,"points":[]}}),
        json!({"type":"minecraft:spline","spline":{"coordinate":0,"points":[{"location":0,"derivative":0,"value":1},{"location":0,"derivative":1,"value":2}]}}),
        json!({"type":"minecraft:unknown"}),
    ] {
        let dir = fixture(bad);
        assert!(Overworld::load(0, Some(dir.path()), None).is_err());
    }
    let dir = fixture(
        json!({"type":"minecraft:noise","noise":"minecraft:test","xz_scale":1,"y_scale":1}),
    );
    let path = dir.path().join("worldgen_data/noise/test.json");
    for bad in [
        b"{".to_vec(),
        vec![b' '; 2 * 1024 * 1024 + 1],
        br#"{"firstOctave":2147483647,"amplitudes":[1]}"#.to_vec(),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(Overworld::load(0, Some(dir.path()), None).is_err());
    }
}

#[cfg(unix)]
#[test]
fn referenced_symlink_must_stay_inside_the_root() {
    let dir = fixture(json!("minecraft:escape"));
    let outside = tempfile::NamedTempFile::new().unwrap();
    fs::write(outside.path(), "1.0").unwrap();
    let functions = dir.path().join("worldgen_data/density_function");
    fs::create_dir(&functions).unwrap();
    std::os::unix::fs::symlink(outside.path(), functions.join("escape.json")).unwrap();
    assert!(Overworld::load(0, Some(dir.path()), None).is_err());
}

/// Time the entire synthetic density fill, excluding loading and server block packing.
#[test]
fn interpolated_chunk_throughput() {
    let blended = json!({"type":"minecraft:old_blended_noise","xz_scale":0.25,"y_scale":0.125,"xz_factor":80,"y_factor":160,"smear_scale_multiplier":8});
    let dir = fixture(
        json!({"type":"minecraft:squeeze","argument":{"type":"minecraft:interpolated","argument":{
            "type":"minecraft:add","argument1":blended,"argument2":{"type":"minecraft:noise","noise":"minecraft:test","xz_scale":1.0,"y_scale":0.5}
        }}}),
    );
    let world = Overworld::load(123, Some(dir.path()), None).unwrap();
    let fill = |x, z| {
        let mut sum = 0.;
        let mut count = 0;
        world.fill_density(x, z, |_, _, _, values| {
            sum += values.into_iter().sum::<f64>();
            count += 4;
        });
        assert_eq!(count, 16 * 16 * 384);
        assert!(sum.is_finite());
        std::hint::black_box(sum)
    };
    let start = Instant::now();
    let first = fill(0, 0);
    eprintln!("one synthetic density fill in {:?}", start.elapsed());
    assert_eq!(first.to_bits(), fill(0, 0).to_bits());
    if !cfg!(debug_assertions) {
        let start = Instant::now();
        std::thread::scope(|scope| {
            for worker in 0..8 {
                let fill = &fill;
                scope.spawn(move || {
                    for chunk in 0..32 {
                        fill(chunk * 16, worker * 16);
                    }
                });
            }
        });
        eprintln!(
            "synthetic density fills on eight workers: {:.1} chunks/s",
            256. / start.elapsed().as_secs_f64()
        );
    }
}

#[test]
fn deep_graphs_and_malformed_climate_reports_stop_loading() {
    let dir = fixture(json!("minecraft:node_0"));
    for i in 0..100 {
        put(
            dir.path(),
            &format!("density_function/node_{i}"),
            json!(format!("minecraft:node_{}", i + 1)),
        );
    }
    assert!(
        Overworld::load(0, Some(dir.path()), None)
            .err()
            .unwrap()
            .contains("depth")
    );
    let mut deep = json!(0.);
    for _ in 0..160 {
        deep = json!({"type":"minecraft:abs","argument":deep});
    }
    put(dir.path(), "noise_settings/overworld", settings(deep));
    assert!(Overworld::load(0, Some(dir.path()), None).is_err());
    let dir = fixture(json!(0.));
    for bad in [
        json!({"biomes":[]}),
        json!({"biomes":["x"],"points":[[1]]}),
        json!({"biomes":["x"],"points":[[0,"NaN","0","0","0","0","0","0","0","0","0","0","0","0"]]}),
    ] {
        fs::write(
            dir.path().join("biome_parameters_overworld.json"),
            bad.to_string(),
        )
        .unwrap();
        assert!(Overworld::load(0, Some(dir.path()), None).is_err());
    }
}
