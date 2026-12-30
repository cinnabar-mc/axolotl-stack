use super::*;
use crate::config::UnastarConfig;
use crate::world::generator::ChunkPipeline;
use serde_json::json;
use std::fs;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag::Compound};

/// One block with an untouched second layer.
fn template(chest: bool) -> Vec<u8> {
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
        .with_string(
            "name",
            if chest {
                "minecraft:chest"
            } else {
                "minecraft:gold_block"
            },
        )
        .build();
    let mut entries = Compound::builder().with_list("block_palette", vec![NBTTag::Compound(block)]);
    if chest {
        let actor = Compound::builder().with_string("id", "Chest").build();
        let cell = Compound::builder()
            .with_compound("block_entity_data", actor)
            .build();
        let data = Compound::builder().with_compound("0", cell).build();
        entries = entries.with_compound("block_position_data", data);
    }
    let entries = entries.build();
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
        &template(false),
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
    fs::write(
        dir.path()
            .join("behavior_packs/vanilla/structures/demo/unused.mcstructure"),
        template(true),
    )
    .unwrap();
    // Pool templates are indexed first, so pruning this one moves the marker from 1 to 0.
    let pools = dir.path().join("definitions/worldgen/template_pools");
    fs::create_dir_all(&pools).unwrap();
    fs::write(
        pools.join("unused.json"),
        json!({"minecraft:template_pool":{
            "description":{"identifier":"test:unused"},
            "elements":[{"weight":1,"element":{
                "element_type":"minecraft:single_pool_element","location":"demo/unused"
            }}]
        }})
        .to_string(),
    )
    .unwrap();
    config.validate().unwrap();
    let runtime = RuntimeBedrock::load(7, dir.path())
        .unwrap()
        .with_terrain(Arc::new(Shelf));
    assert_eq!(runtime.tables.templates.len(), 1);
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
            t.features.len() - 1
        );
        let chunk = ChunkPipeline::new(Arc::new(runtime))
            .generate(ChunkPos::new(-1, 0))
            .unwrap();
        assert_eq!(chunk.get_block(0, -64, 0), BlockId::BEDROCK.0);
    }
}

/// Compare the full column and both encodings, including unused palette entries.
fn assert_same_chunk(actual: &Chunk, expected: &Chunk) {
    use crate::registry::block::BlockNetworkIds;
    assert_eq!(actual.block_bounds(), expected.block_bounds());
    assert_eq!(actual.block_entities(), expected.block_entities());
    for x in 0..16 {
        for z in 0..16 {
            assert_eq!(actual.height_map().at(x, z), expected.height_map().at(x, z));
            for y in Chunk::STORAGE {
                assert_eq!(
                    actual.get_block(x, y as i16, z),
                    expected.get_block(x, y as i16, z),
                    "at {x} {y} {z}"
                );
            }
        }
    }
    for y in Chunk::STORAGE.start / 16..Chunk::STORAGE.end / 16 {
        let ids = BlockNetworkIds::Sequential;
        assert_eq!(
            actual.encode_subchunk(y, ids),
            expected.encode_subchunk(y, ids),
            "network {y}"
        );
        assert_eq!(
            actual.encode_subchunk_disk(y),
            expected.encode_subchunk_disk(y),
            "disk {y}"
        );
    }
}

/// Run every rule with a fresh scatter and feature stream, regardless of regional biomes.
fn unfiltered(runtime: &RuntimeBedrock, region: &mut DecorationRegion<'_>) {
    let pos = region.origin();
    let population = (pos.x as u32)
        .wrapping_mul(runtime.multipliers[0])
        .wrapping_add((pos.z as u32).wrapping_mul(runtime.multipliers[1]))
        ^ runtime.level;
    runtime.tables.decorate(
        &mut RegionWorld::new(region),
        pos,
        runtime.pack_dimension(),
        runtime.seed,
        population,
        BiomeSet([u64::MAX; 4]),
    );
}

const CASES: [(i64, i32, i32); 5] = [
    (0, 0, 0),
    (7, -1, 3),
    (-7, 5, -8),
    (42, -19, -23),
    (114862964781274189, 31, 1),
];

/// A buried biome, dry and flooded columns, an absent rule and a chest with weighted neighbors.
fn parity_pack() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    terrain(dir.path(), 63);
    install_biome(dir.path(), "desert");
    let write = |path: &str, value| {
        fs::write(dir.path().join(path), serde_json::to_vec(&value).unwrap()).unwrap()
    };
    let read = |path: &str| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(dir.path().join(path)).unwrap())
            .unwrap()
    };
    let mut settings = read("noise_settings/overworld.json");
    settings["noise_router"]["depth"] = json!({"type":"minecraft:y_clamped_gradient","from_y":0,"to_y":40,"from_value":1,"to_value":0});
    write("noise_settings/overworld.json", settings);
    let mut params = read("biome_parameters_overworld.json");
    let mut caves = params["biomes"][0].clone();
    caves["biome"] = json!("minecraft:plains");
    caves["parameters"]["depth"] = json!(1);
    params["biomes"].as_array_mut().unwrap().push(caves);
    write("biome_parameters_overworld.json", params);
    let mut forest = read("definitions/biomes/desert.json");
    forest["minecraft:biome"]["description"]["identifier"] = json!("minecraft:forest");
    forest["minecraft:biome"]["components"]["minecraft:tags"]["tags"] =
        json!(["overworld", "absent"]);
    write("definitions/biomes/forest.json", forest);
    let mut missing = read("definitions/feature_rules/block.json");
    missing["minecraft:feature_rules"]["description"]["identifier"] = json!("test:absent");
    missing["minecraft:feature_rules"]["conditions"]["minecraft:biome_filter"]["value"] =
        json!("absent");
    write("definitions/feature_rules/absent.json", missing);
    fs::write(
        dir.path()
            .join("behavior_packs/vanilla/structures/demo/marker.mcstructure"),
        template(true),
    )
    .unwrap();
    write(
        "definitions/features/block.json",
        json!({"minecraft:single_block_feature":{
            "description":{"identifier":"test:block"},"may_replace":["minecraft:air"],"places_block":[
                {"block":"minecraft:diamond_block","weight":3},{"block":"minecraft:gold_block","weight":2}]
        }}),
    );
    write(
        "definitions/feature_rules/block.json",
        json!({"minecraft:feature_rules":{
            "description":{"identifier":"test:block_rule","places_feature":"test:block"},
            "conditions":{"placement_pass":"surface_pass"},
            "distribution":{"iterations":24,"x":{"distribution":"uniform","extent":[-16,31]},"z":3,"y":101}
        }}),
    );
    dir
}

/// Pin the original byte stream independently of shared packing and placement helpers.
#[test]
fn runtime_generation_golden() {
    use crate::{
        registry::block::BlockNetworkIds,
        world::generator::{RuntimeOverworld, region::SLOT_OFFSETS},
    };
    use sha2::{Digest, Sha256};
    let dir = parity_pack();
    let mut digest = Sha256::new();
    for (seed, x, z) in CASES {
        let terrain = Arc::new(RuntimeOverworld::load(seed, Some(dir.path()), None, None).unwrap());
        let runtime = RuntimeBedrock::load(seed, dir.path())
            .unwrap()
            .with_terrain(terrain);
        let origin = ChunkPos::new(x, z);
        let chunks =
            SLOT_OFFSETS.map(|(dx, dz)| runtime.generate_proto(ChunkPos::new(x + dx, z + dz)));
        let mut region = DecorationRegion::new(seed, origin, chunks.each_ref(), &[]);
        runtime.decorate(&mut region);
        let writes = region.into_writes();
        let mut add = |mut proto: ProtoChunk| {
            proto.chunk.set_biomes_from_quarts(&proto.biomes, u32::from);
            digest.update(proto.chunk.encode_biomes_disk());
            for y in crate::world::Chunk::STORAGE.start / 16..crate::world::Chunk::STORAGE.end / 16
            {
                for bytes in [
                    proto.chunk.encode_subchunk(y, BlockNetworkIds::Sequential),
                    proto.chunk.encode_subchunk_disk(y),
                ] {
                    let bytes = bytes.unwrap_or_default();
                    digest.update((bytes.len() as u32).to_le_bytes());
                    digest.update(bytes);
                }
            }
        };
        for ((dx, dz), mut proto) in SLOT_OFFSETS.into_iter().zip(chunks) {
            writes.apply_to(dx, dz, &mut proto.chunk);
            add(proto);
        }
        for dimension in [
            JavaDimension::Overworld,
            JavaDimension::Nether,
            JavaDimension::End,
        ] {
            let standalone = RuntimeBedrock::new(
                dir.path().to_owned().into(),
                seed,
                dimension,
                crate::world::made_by::BEDROCK_VERSION,
            )
            .unwrap();
            add(standalone.generate_proto(origin));
        }
    }
    let expected = "c99e17d911cd65334eef1af33c267bda30e4c08adf50246ce30933b5dff8b36e";
    assert_eq!(format!("{:x}", digest.finalize()), expected);
}

#[test]
fn cells_and_dense_surfaces_match_density_and_packed_edits() {
    use crate::world::generator::{RuntimeOverworld, region::SLOT_OFFSETS};
    let dir = parity_pack();
    for (seed, x, z) in CASES {
        let base = Arc::new(RuntimeOverworld::load(seed, Some(dir.path()), None, None).unwrap());
        let runtime = RuntimeBedrock::load(seed, dir.path())
            .unwrap()
            .with_terrain(base.clone());
        let origin = ChunkPos::new(x, z);
        let refs = SLOT_OFFSETS.map(|(dx, dz)| {
            let pos = ChunkPos::new(x + dx, z + dz);
            let mut reference = base.density_reference(pos);
            let raw = base.generate_proto(pos);
            assert_eq!(raw.biomes, reference.biomes);
            assert_same_chunk(&raw.chunk, &reference.chunk);
            runtime.surface(pos, &reference.biomes, &mut reference.chunk);
            reference
        });
        let actual = std::thread::scope(|scope| {
            let runtime = &runtime;
            refs.each_ref()
                .map(|proto| scope.spawn(move || runtime.generate_proto(proto.pos)))
                .map(|worker| worker.join().unwrap())
        });
        let make_region = |protos| DecorationRegion::new(seed, origin, protos, &[]);
        let mut old = make_region(refs.each_ref());
        let mut new = make_region(actual.each_ref());
        unfiltered(&runtime, &mut old);
        runtime.decorate(&mut new);
        let (old, new) = (old.into_writes(), new.into_writes());
        assert!(!new.is_empty());
        for ((dx, dz), (mut a, mut b)) in SLOT_OFFSETS.into_iter().zip(actual.into_iter().zip(refs))
        {
            assert_eq!(a.biomes, b.biomes);
            assert_eq!(new.for_offset(dx, dz), old.for_offset(dx, dz));
            assert_same_chunk(&a.chunk, &b.chunk);
            new.apply_to(dx, dz, &mut a.chunk);
            old.apply_to(dx, dz, &mut b.chunk);
            if (dx, dz) == (0, 0) {
                assert_eq!(a.chunk.block_entities().len(), 1);
            }
            a.chunk.set_biomes_from_quarts(&a.biomes, u32::from);
            b.chunk.set_biomes_from_quarts(&b.biomes, u32::from);
            assert_eq!(a.chunk.encode_biomes(), b.chunk.encode_biomes());
            assert_eq!(a.chunk.encode_biomes_disk(), b.chunk.encode_biomes_disk());
            assert_same_chunk(&a.chunk, &b.chunk);
        }
    }
}

#[test]
fn proven_layers_and_absent_biomes_skip_scalar_work() {
    use crate::world::generator::{RuntimeOverworld, proto::SINGLE_WRITES, region::SLOT_OFFSETS};
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    terrain(dir.path(), 63);
    let settings = dir.path().join("noise_settings/overworld.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    let pos = ChunkPos::new(0, 0);
    for density in [-1, 1] {
        data["noise_router"]["final_density"] = json!(density);
        fs::write(&settings, data.to_string()).unwrap();
        let generator = RuntimeOverworld::load(7, Some(dir.path()), None, None).unwrap();
        SINGLE_WRITES.set(0);
        let proto = generator.generate_proto(pos);
        assert_eq!(SINGLE_WRITES.get(), 0);
        assert_same_chunk(&proto.chunk, &generator.density_reference(pos).chunk);
    }
    let runtime = RuntimeBedrock::load(7, dir.path()).unwrap();
    let mut protos = SLOT_OFFSETS.map(|(x, z)| ProtoChunk::empty(ChunkPos::new(x, z), u16::MAX));
    let run = |protos: &[ProtoChunk; 9]| {
        let mut region = DecorationRegion::new(7, pos, protos.each_ref(), &[]);
        placement::RULES_STARTED.set(0);
        runtime.decorate(&mut region);
        (placement::RULES_STARTED.get(), region.into_writes().len())
    };
    assert_eq!(run(&protos), (0, 0));
    let plains = unastar_data::biomes::get("minecraft:plains").unwrap().id as u16;
    let mut columns = [u16::MAX; 256];
    columns[255] = plains;
    let region = DecorationRegion::new(7, pos, protos.each_ref(), &[]);
    assert!(present_biomes(&region, Some(&columns)).contains(plains));
    assert!(present_biomes(&region, None).is_empty());
    drop(region);
    protos[0].biomes.set(0, 0, 0, plains);
    assert_eq!(run(&protos), (2, 0));
    protos[4].biomes = QuartBiomes::filled(plains);
    assert_eq!(run(&protos), (2, 2));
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
