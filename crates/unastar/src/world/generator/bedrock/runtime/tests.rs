use super::*;
use crate::config::UnastarConfig;
use crate::world::generator::ChunkPipeline;
use serde_json::json;
use std::fs;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag::Compound};

/// One block with an untouched second layer.
fn template() -> Vec<u8> {
    let ints = |values: &[i32]| {
        NBTTag::List(
            values
                .iter()
                .copied()
                .map(|v| NBTTag::Int(v.into()))
                .collect::<Vec<_>>()
                .into(),
        )
    };
    let block = Compound::builder()
        .with_string("name", "minecraft:gold_block")
        .build();
    let entries = Compound::builder()
        .with_list("block_palette", vec![NBTTag::Compound(block)])
        .build();
    let palette = Compound::builder()
        .with_compound("default", entries)
        .build();
    let structure = Compound::builder()
        .with_list("block_indices", vec![ints(&[0]), ints(&[-1])])
        .with_compound("palette", palette)
        .build();
    let root = Compound::builder()
        .with_int("format_version", 1)
        .with("size", ints(&[1, 1, 1]))
        .with_compound("structure", structure)
        .build();
    let mut bytes = Vec::new();
    NBTTag::Compound(root)
        .write(&mut bytes, LittleEndian)
        .unwrap();
    bytes
}

/// A custom surface and two markers above the water line.
fn install(root: &Path) {
    install_biome(root, "plains");
}

/// Only the supplied biome can trigger the pack's two features.
fn install_biome(root: &Path, biome: &str) {
    let write = |name: &str, bytes: &[u8]| {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    };
    let doc = |name: &str, value| write(name, &serde_json::to_vec(&value).unwrap());
    write(
        "behavior_packs/vanilla/structures/demo/marker.mcstructure",
        &template(),
    );
    doc(
        &format!("definitions/biomes/{biome}.json"),
        json!({"minecraft:biome":{
            "description":{"identifier":format!("minecraft:{biome}")},
            "components":{
                "minecraft:tags":{"tags":["overworld","test"]},
                "minecraft:climate":{"temperature":0.25,"downfall":0.4},
                "minecraft:surface_builder":{"builder":{
                    "type":"minecraft:overworld","top_material":"minecraft:sand","mid_material":"minecraft:dirt",
                    "foundation_material":"minecraft:stone","sea_material":"minecraft:water",
                    "sea_floor_material":"minecraft:gravel","sea_floor_depth":2
                }}
            }
        }}),
    );
    doc(
        "definitions/features/marker.json",
        json!({"minecraft:structure_template_feature":{
            "description":{"identifier":"test:marker"},"structure_name":"demo:marker","facing_direction":"north","constraints":{"future":{}}
        }}),
    );
    doc(
        "definitions/features/block.json",
        json!({"minecraft:single_block_feature":{
            "description":{"identifier":"test:block"},"places_block":"minecraft:diamond_block"
        }}),
    );
    for (key, name) in [
        ("vertical_search_range", "snap"),
        ("search_range", "snap_new"),
    ] {
        doc(
            &format!("definitions/features/{name}.json"),
            json!({"minecraft:snap_to_surface_feature":{
                "description":{"identifier":format!("test:{name}")},"feature_to_snap":"test:block",
                (key):32,"surface":"floor"
            }}),
        );
    }
    for (name, x) in [("marker", 2), ("block", 5)] {
        doc(
            &format!("definitions/feature_rules/{name}.json"),
            json!({"minecraft:feature_rules":{
                "description":{"identifier":format!("test:{name}_rule"),"places_feature":format!("test:{name}")},
                "conditions":{"placement_pass":"surface_pass","minecraft:biome_filter":{"test":"has_biome_tag","value":"test"}},
                "distribution":{"iterations":1,"x":x,"z":3,"y":100}
            }}),
        );
    }
}

#[test]
fn unknown_conditional_scheme_fails_during_binding() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    fs::write(
        dir.path().join("definitions/features/bad.json"),
        serde_json::to_vec(&json!({
            "minecraft:conditional_list":{
                "description":{"identifier":"test:bad"},"early_out_scheme":"unknown",
                "conditional_features":[{"places_feature":"test:block"}]
            }
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(RuntimeBedrock::load(7,dir.path()),Err(e) if e.contains("early_out_scheme")));
}

#[test]
fn conditional_lists_distinguish_condition_and_placement_success() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    install(root);
    let write = |path: &str, value| {
        fs::write(root.join(path), serde_json::to_vec(&value).unwrap()).unwrap()
    };
    write(
        "definitions/features/blocked.json",
        json!({"minecraft:single_block_feature":{
            "description":{"identifier":"test:blocked"},"places_block":"minecraft:stone",
            "may_replace":["minecraft:stone"]
        }}),
    );
    for (x, scheme) in [
        (7, "condition_success"),
        (8, "placement_success"),
        (9, "none"),
    ] {
        let id = format!("test:{scheme}");
        write(
            &format!("definitions/features/{scheme}.json"),
            json!({"minecraft:conditional_list":{
                "description":{"identifier":id},"early_out_scheme":scheme,
                "conditional_features":[
                    {"condition":false,"places_feature":"test:marker"},
                    {"condition":true,"places_feature":"test:blocked"},
                    {"condition":true,"places_feature":"test:block"},
                    {"condition":true,"places_feature":"test:marker"}
                ]
            }}),
        );
        write(
            &format!("definitions/feature_rules/{scheme}.json"),
            json!({"minecraft:feature_rules":{
                "description":{"identifier":id,"places_feature":id},
                "conditions":{"placement_pass":"surface_pass"},
                "distribution":{"iterations":1,"x":x,"y":100,"z":3}
            }}),
        );
    }
    let generator = RuntimeBedrock::load(7, root).unwrap();
    let chunk = ChunkPipeline::new(Arc::new(generator))
        .generate(ChunkPos::new(0, 0))
        .unwrap();
    assert_eq!(chunk.get_block(7, 100, 3), BlockId::AIR.0);
    assert_eq!(chunk.get_block(8, 100, 3), BlockId::DIAMOND_BLOCK.0);
    assert_eq!(chunk.get_block(9, 100, 3), BlockId::GOLD_BLOCK.0);
}

/// A shallow stone shelf with exposed bedrock, an existing block and finer biome columns.
struct Shelf;

impl Generator for Shelf {
    fn seed(&self) -> i64 {
        7
    }
    fn world_bounds(&self) -> std::ops::Range<i32> {
        0..128
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let mut proto = ProtoChunk::empty(pos, 0);
        proto.chunk.set_block_bounds(self.world_bounds());
        proto.biomes.set_block_bounds(self.world_bounds());
        proto.chunk.fill_layers(0..1, BlockId::BEDROCK.0);
        proto.chunk.fill_layers(1..4, BlockId::STONE.0);
        for y in 1..4 {
            proto.chunk.set_block(1, y, 0, BlockId::AIR.0);
        }
        proto.chunk.set_block(2, 3, 0, BlockId::GRASS_BLOCK.0);
        proto.chunk.set_block(0, 4, 0, BlockId::SEAGRASS.0);
        proto.chunk.set_block(1, 2, 0, BlockId::LAVA.0);
        proto
    }

    fn column_biomes(&self, _: ChunkPos) -> Option<[u32; 256]> {
        let mut ids = [1; 256];
        ids[3] = 0;
        Some(ids)
    }

    fn decorates(&self) -> bool {
        false
    }
    fn decorate(&self, _: &mut DecorationRegion<'_>) {}
    fn block_classes(&self) -> &'static [u8] {
        &[]
    }
    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        biome.into()
    }
    fn find_spawn(
        &self,
        _: &dyn Fn(ChunkPos) -> crate::world::Chunk,
        _: WorldBounds,
    ) -> SpawnPoint {
        SpawnPoint { x: 4, y: 63, z: 2 }
    }
}

/// A seeded noise spline moves the floor up to four blocks from the gradient crossing.
fn terrain(root: &Path, height: i32) {
    let settings = root.join("noise_settings");
    fs::create_dir_all(&settings).unwrap();
    fs::create_dir(root.join("noise")).unwrap();
    fs::write(
        root.join("noise/hills.json"),
        json!({"firstOctave":-3,"amplitudes":[1.0,0.0,0.5]}).to_string(),
    )
    .unwrap();
    let hills = json!({"type":"minecraft:spline","spline":{
        "coordinate":{"type":"minecraft:noise","noise":"minecraft:hills","xz_scale":1,"y_scale":0},
        "points":[{"location":-0.3,"derivative":0,"value":-0.04},
                  {"location":0.3,"derivative":0,"value":0.04}]
    }});
    fs::write(
        settings.join("overworld.json"),
        json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
            "sea_level":63,
            "noise_router":{"final_density":{"type":"minecraft:interpolated","argument":{
                "type":"minecraft:add","argument1":hills,"argument2":{
                    "type":"minecraft:y_clamped_gradient","from_y":0,"to_y":height * 2,
                    "from_value":1,"to_value":-1}}},
                "temperature":0,"vegetation":0,"continents":0,"erosion":0,"depth":0,"ridges":0}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("biome_parameters_overworld.json"),
        json!({
            "biomes":[{"biome":"minecraft:desert","parameters":{"temperature":0,"humidity":0,
                "continentalness":0,"erosion":0,"depth":0,"weirdness":0,"offset":0}}]
        })
        .to_string(),
    )
    .unwrap();
}

#[tokio::test]
async fn runtime_bedrock_combines_overworld_terrain_and_pack_features() {
    use crate::storage::{
        LevelDBWorldProvider,
        level::{LevelFiles, LevelRecordStore},
    };
    use crate::world::{ChunkManager, WorldGenerator, made_by};

    let bds = tempfile::tempdir().unwrap();
    install_biome(bds.path(), "desert");
    let mut config = UnastarConfig::default();
    config.world.generator = WorldGenerator::Bedrock {
        seed: 7,
        version: made_by::BEDROCK_VERSION,
        bds_dir: Some(bds.path().to_owned().into()),
    };
    config.world.generation_threads = 1;
    config.spawn_rules.clear();
    for height in [80, 92] {
        let java = tempfile::tempdir().unwrap();
        let db = LevelDBWorldProvider::open(java.path().join("db")).unwrap();
        let files = LevelFiles::new(java.path().join("world"));
        config.players.data_dir = java.path().join("players");
        config.java_data_dir = Some(java.path().to_owned());
        assert!(
            made_by::settle_server(&mut config, &files, &db, &db, None)
                .await
                .is_err()
        );
        assert!(db.load_level_records().await.unwrap().is_empty());
        terrain(java.path(), height);
        let prepared = made_by::settle_server(&mut config, &files, &db, &db, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prepared.seed(), 7);
        let mut reopened = config.clone();
        let same = made_by::settle_server(&mut reopened, &files, &db, &db, None)
            .await
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&prepared, &same));
        drop(same);
        fs::remove_dir_all(java.path().join("noise_settings")).unwrap();
        let server = crate::GameServer::try_with_config(config.server_config()).unwrap();
        let raw = prepared.generate_proto(ChunkPos::new(0, 0)).chunk;
        drop(prepared);
        let chunks = server.ecs.world().resource::<ChunkManager>();
        let chunk = chunks.generate_chunk(0, 0);
        let spawn_y = raw.height_map().at(0, 0);
        let mut varies = false;
        for x in 0..16 {
            for z in 0..16 {
                let y = raw.height_map().at(x, z);
                varies |= y != spawn_y;
                assert!((height - 4..=height + 4).contains(&i32::from(y)));
                assert_eq!(chunk.get_block(x, -64, z), BlockId::BEDROCK.0);
                assert_eq!(chunk.get_block(x, y - 5, z), BlockId::STONE.0);
                assert_eq!(chunk.get_block(x, y - 2, z), BlockId::DIRT.0);
                assert_eq!(chunk.get_block(x, y - 1, z), BlockId::SAND.0);
                assert_eq!(chunk.get_block(x, y, z), BlockId::AIR.0);
            }
        }
        assert!(varies);
        assert_eq!(chunk.get_block(2, 100, 3), BlockId::GOLD_BLOCK.0);
        assert_eq!(chunk.get_block(5, 100, 3), BlockId::DIAMOND_BLOCK.0);
        let store = crate::config::PlayerDataStore::new(config.players.data_dir.clone());
        let spawn = crate::server::resolve_spawn_location(
            &config,
            None,
            &jolyne::WorldTemplate::default(),
            &store,
            None,
        )
        .await;
        assert_eq!((spawn.x, spawn.y, spawn.z), (0.5, f32::from(spawn_y), 0.5));
    }
}

#[test]
fn supplied_columns_and_spawn_survive_an_empty_rule_set() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    fs::remove_dir_all(dir.path().join("definitions/feature_rules")).unwrap();
    let runtime = RuntimeBedrock::load(7, dir.path())
        .unwrap()
        .with_terrain(Arc::new(Shelf));
    assert!(!runtime.decorates());
    let pipeline = ChunkPipeline::new(Arc::new(runtime));
    let chunk = pipeline.generate(ChunkPos::new(0, 0)).unwrap();
    assert_eq!(chunk.biome_at(2, 3, 0), Some(1));
    assert_eq!(chunk.biome_at(3, 3, 0), Some(0));
    assert_eq!(pipeline.find_spawn(), SpawnPoint { x: 4, y: 63, z: 2 });
}

#[test]
fn validated_assets_survive_removal_and_decorate_supplied_terrain() {
    let dir = tempfile::tempdir().unwrap();
    let source = format!(
        "[world.generator]\nkind = 'bedrock'\nseed = 7\nbds_dir = '{}'",
        dir.path().display()
    );
    let config: UnastarConfig = toml_edit::de::from_str(&source).unwrap();
    assert!(config.validate().unwrap_err().contains("bds_dir"));
    install(dir.path());
    config.validate().unwrap();
    let runtime = RuntimeBedrock::load(7, dir.path())
        .unwrap()
        .with_terrain(Arc::new(Shelf));
    assert_eq!(
        runtime
            .tables
            .features
            .iter()
            .filter(|op| matches!(op, tables::Placement::Snap { range: 32, .. }))
            .count(),
        2
    );
    let path = dir.path().to_owned();
    dir.close().unwrap();
    let standalone = RuntimeBedrock::load(7, &path).unwrap();
    let pos = ChunkPos::new(0, 0);
    assert_eq!(runtime.world_bounds(), Shelf.world_bounds());
    assert_eq!(runtime.column_biomes(pos), Shelf.column_biomes(pos));
    for (supplied, generator) in [
        (false, Arc::new(standalone) as Arc<dyn Generator>),
        (true, Arc::new(runtime)),
    ] {
        let chunk = ChunkPipeline::new(generator).generate(pos).unwrap();
        assert_eq!(chunk.get_block(2, 100, 3), BlockId::GOLD_BLOCK.0);
        assert_eq!(chunk.get_block(5, 100, 3), BlockId::DIAMOND_BLOCK.0);
        if supplied {
            assert_eq!(chunk.get_block(1, 0, 0), BlockId::BEDROCK.0);
            assert_eq!(chunk.get_block(1, 1, 0), BlockId::WATER.0);
            assert_eq!(chunk.get_block(1, 2, 0), BlockId::LAVA.0);
            assert_eq!(chunk.get_block(1, 62, 0), BlockId::WATER.0);
            assert_eq!(chunk.get_block(2, 3, 0), BlockId::GRASS_BLOCK.0);
            assert_eq!(chunk.get_block(2, 4, 0), BlockId::WATER.0);
            assert_eq!(chunk.get_block(0, 4, 0), BlockId::SEAGRASS.0);
            assert_eq!(chunk.get_block(3, 3, 0), BlockId::STONE.0);
            assert_eq!(chunk.get_block(0, 3, 0), BlockId::GRAVEL.0);
            assert_eq!(chunk.get_block(0, 62, 0), BlockId::WATER.0);
        } else {
            assert_eq!(chunk.get_block(0, 63, 0), BlockId::SAND.0);
            assert_eq!(chunk.get_block(0, 62, 0), BlockId::DIRT.0);
        }
    }
}

#[cfg(not(feature = "bedrock-worldgen"))]
#[test]
fn environment_selects_the_zip_for_every_dimension() {
    use crate::dimension::Dimension;
    use crate::world::WorldGenerator;
    use unastar_packs::zip::{Builder, Limits};

    // Change the environment only in a child process, never in parallel tests.
    if std::env::var_os("UNASTAR_TEST_BDS_CHILD").is_some() {
        let mut config = UnastarConfig::default();
        config.world.generator = WorldGenerator::bedrock(77);
        config.validate().unwrap();
        let java = std::env::var_os("UNASTAR_JAVA_DATA_DIR").is_some();
        for dimension in Dimension::ALL {
            let generator = config.world.generator.build_in(dimension);
            assert_eq!(generator.seed(), 77);
            let pos = ChunkPos::new(0, 0);
            let chunk = generator.generate_proto(pos);
            if dimension == Dimension::Overworld {
                let height = chunk.chunk.height_map().at(0, 0);
                if java {
                    assert!((76..=84).contains(&height));
                } else {
                    assert_eq!(height, 64);
                }
                assert_eq!(chunk.chunk.get_block(0, height - 1, 0), BlockId::SAND.0);
            }
            assert_eq!(
                chunk.chunk.block_bounds(),
                JavaDimension::from(dimension).block_bounds()
            );
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    terrain(dir.path(), 80);
    let mut zip = Builder::new(Limits::default());
    fs::remove_file(dir.path().join("biome_parameters_overworld.json")).unwrap();
    let name = "definitions/biomes/plains.json";
    zip.add(name, &fs::read(dir.path().join(name)).unwrap())
        .unwrap();
    let path = dir.path().join("bedrock-server-1.26.70.3.zip");
    fs::write(&path, zip.finish()).unwrap();
    let test = format!(
        "{}::environment_selects_the_zip_for_every_dimension",
        module_path!().split_once("::").unwrap().1
    );
    for java in [false, true] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", &test])
            .env("UNASTAR_BDS_DIR", &path)
            .env_remove("UNASTAR_JAVA_DATA_DIR")
            .env_remove("UNASTAR_JAVA_SERVER_JAR")
            .env("UNASTAR_TEST_BDS_CHILD", "1");
        if java {
            command.env("UNASTAR_JAVA_DATA_DIR", dir.path());
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
    }
}

#[test]
fn local_distributions_generate_chunks() {
    let Some(paths) = std::env::var_os("UNASTAR_TEST_BDS") else {
        eprintln!("skipping: UNASTAR_TEST_BDS not set");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let runtime = RuntimeBedrock::load(12345, &path).unwrap();
        let t = &runtime.tables;
        if let Some(version) = runtime.version() {
            assert_eq!(version.release[0], 1);
        }
        assert!(!t.rules.is_empty());
        eprintln!(
            "{}: {} bound rules, {} of {} features",
            path.display(),
            t.rules.len(),
            t.features
                .iter()
                .filter(|op| !matches!(op, tables::Placement::Unavailable))
                .count(),
            t.data.model.features.len()
        );
        let chunk = ChunkPipeline::new(Arc::new(runtime))
            .generate(ChunkPos::new(-1, 0))
            .unwrap();
        assert_eq!(chunk.get_block(0, -64, 0), BlockId::BEDROCK.0);
    }
}

/// The config never names the version a world was made with, so nothing written from it does.
#[test]
fn each_version_of_a_seed_keeps_its_own_spawn() {
    use crate::world::WorldGenerator;
    use unastar_packs::cache::Cache;

    // Seeds whose low half differs from what the first version mixed of them.
    for seed in [-7, 1 << 32] {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path());
        let folder = dir.path().join("cache");
        let start = |version| {
            let generator = WorldGenerator::Bedrock {
                seed,
                bds_dir: Some(dir.path().to_owned().into()),
                version,
            };
            let cache = Cache::new(&folder);
            let spawn = generator.spawn_with_data(WorldBounds::Infinite, None, None, Some(&cache));
            cache.write().unwrap();
            let file = fs::read(folder.join("spawn")).unwrap();
            let searched = ChunkPipeline::new(generator.build()).find_spawn();
            assert_eq!(spawn, searched, "seed {seed}, version {version}");
            file[8..40].to_vec()
        };
        assert_ne!(start(1), start(2), "one key for both versions of {seed}");
    }
}
