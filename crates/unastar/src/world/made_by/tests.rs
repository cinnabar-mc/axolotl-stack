use super::*;
use crate::storage::blazedb::BlazeDBProvider;
use crate::storage::level::dat::NewWorld;
use crate::storage::level::records::BDS_KEY;
use crate::storage::{ChunkColumn, LevelDBWorldProvider};
use crate::world::ChunkPos;

/// Below 0: the versions of the Bedrock-style Overworld differ in it.
const SEED: i64 = -7;
const JAVA: WorldGenerator = WorldGenerator::Java { seed: SEED };
const OTHER: WorldGenerator = WorldGenerator::Java { seed: 12345 };
const BEDROCK: WorldGenerator = WorldGenerator::bedrock(SEED);
const FIRST_BEDROCK: WorldGenerator = WorldGenerator::Bedrock {
    seed: SEED,
    version: 1,
    bds_dir: None,
};
const FLAT: WorldGenerator = WorldGenerator::SuperFlat;
const FIRST_FLAT: WorldGenerator = WorldGenerator::RaisedFlat;
const VOID: WorldGenerator = WorldGenerator::VoidSpawnPlatform {
    platform_radius_chunks: 2,
};

const FULL: Build<'static> = Build {
    java_templates: true,
    bedrock: true,
    ..THIS_BUILD
};
const DEFAULT: Build<'static> = Build {
    java_templates: false,
    bedrock: false,
    ..THIS_BUILD
};

/// A world's folder with its database open.
struct Saved {
    _directory: tempfile::TempDir,
    files: LevelFiles,
    records: LevelDBWorldProvider,
}

impl Saved {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        Self {
            files: LevelFiles::new(directory.path().join("world")),
            records: LevelDBWorldProvider::open(directory.path().join("db")).unwrap(),
            _directory: directory,
        }
    }

    /// As it is after a save: with a `level.dat` of [`SEED`].
    fn with_level(self, generator: i32) -> Self {
        let dat = LevelDat::fresh(&NewWorld {
            level_name: "world".into(),
            seed: SEED,
            generator,
            game_type: 0,
            difficulty: 1,
            commands_enabled: true,
            raised: false,
        });
        self.files.write(&dat, "world").unwrap();
        self
    }

    async fn saved_by_bds(self) -> Self {
        let record = (BDS_KEY.to_vec(), b"any".to_vec());
        let put = self.records.save_level_records(vec![record], Vec::new());
        put.await.unwrap();
        self
    }

    /// With a chunk `generator` made at `at`.
    async fn with_chunk(self, generator: WorldGenerator, at: ChunkPos, dimension: i32) -> Self {
        save(&self.records, generator, at, dimension).await;
        self
    }

    async fn settle(
        &self,
        build: Build<'_>,
        mut world: WorldConfig,
    ) -> Result<WorldConfig, LevelDataError> {
        settle_in(build, &mut world, &self.files, &self.records, &self.records).await?;
        Ok(world)
    }

    /// The generators of the three dimensions when a server with `config` starts.
    async fn start(&self, config: WorldConfig) -> [WorldGenerator; 3] {
        let world = self.settle(FULL, config).await.unwrap();
        Dimension::ALL.map(|dimension| world.beside(dimension).unwrap().generator)
    }

    async fn record(&self) -> Option<Compound> {
        let stored = self.records.load_level_records().await.unwrap();
        let record = stored.iter().find(|(key, _)| key == GENERATORS_KEY)?;
        Some(read_record(&record.1).unwrap())
    }
}

async fn save(chunks: &dyn WorldProvider, generator: WorldGenerator, at: ChunkPos, of: i32) {
    let column = ChunkColumn::new(generator.build().generate_proto(at).chunk);
    chunks.save_column(at, of, &column).await.unwrap();
    chunks.flush().await.unwrap();
}

fn asking(generator: WorldGenerator) -> WorldConfig {
    WorldConfig {
        generator,
        ..WorldConfig::default()
    }
}

/// A server that runs only `dimension`.
fn alone(dimension: i32, generator: WorldGenerator) -> WorldConfig {
    WorldConfig {
        dimension,
        ..asking(generator)
    }
}

fn runtime_install() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("definitions/biomes");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("plains.json"),
        r#"{"minecraft:biome":{
        "description":{"identifier":"minecraft:plains"},
        "components":{"minecraft:tags":{"tags":["overworld"]},
            "minecraft:climate":{"temperature":0.5,"downfall":0.5}}
    }}"#,
    )
    .unwrap();
    dir
}

fn runtime(dir: &tempfile::TempDir, seed: i64) -> WorldGenerator {
    WorldGenerator::Bedrock {
        seed,
        version: BEDROCK_VERSION,
        bds_dir: Some(dir.path().to_owned().into()),
    }
}

fn with_env(dir: &tempfile::TempDir) -> Build<'static> {
    Build {
        bds_env: Some(dir.path().to_owned().into()),
        ..DEFAULT
    }
}

#[tokio::test]
async fn imported_bds_rejects_runtime_before_recording() {
    let dir = runtime_install();
    for (build, requested) in [
        (DEFAULT, runtime(&dir, SEED)),
        (FULL, runtime(&dir, SEED)),
        (with_env(&dir), BEDROCK),
        (with_env(&dir), FLAT),
    ] {
        for kind in [1, FLAT_OF_BDS] {
            let imported = Saved::new().with_level(kind).saved_by_bds().await;
            let result = imported.settle(build, asking(requested)).await;
            assert_eq!(imported.record().await, None);
            assert!(result.unwrap_err().to_string().contains("runtime"));
            imported.settle(FULL, asking(BEDROCK)).await.unwrap();
        }
    }
}

#[tokio::test]
async fn legacy_bedrock_rejects_runtime_before_recording() {
    let dir = runtime_install();
    for (build, requested) in [
        (DEFAULT, runtime(&dir, SEED)),
        (FULL, runtime(&dir, SEED)),
        (with_env(&dir), BEDROCK),
    ] {
        for dimension in [0, 1, 2] {
            let old = Saved::new().with_level(1);
            let result = old.settle(build, alone(dimension, requested)).await;
            assert_eq!(old.record().await, None);
            assert!(result.unwrap_err().to_string().contains("runtime"));
            let restored = old.settle(FULL, alone(dimension, BEDROCK)).await.unwrap();
            assert_eq!(restored.generator, FIRST_BEDROCK);
        }
    }
}

#[tokio::test]
async fn runtime_requires_empty_storage_without_level_data() {
    let dir = runtime_install();
    let at = ChunkPos::new(0, 0);
    for world in [
        Saved::new().with_chunk(VOID, at, 0).await,
        Saved::new()
            .with_chunk(VOID, at, 1)
            .await
            .saved_by_bds()
            .await,
        Saved::new().with_chunk(VOID, at, 2).await,
        Saved::new().saved_by_bds().await,
    ] {
        let result = world.settle(with_env(&dir), asking(BEDROCK)).await;
        assert_eq!(world.record().await, None);
        assert!(result.unwrap_err().to_string().contains("runtime"));
    }
}

#[tokio::test]
async fn a_void_or_flat_overworld_cannot_hide_a_runtime_nether() {
    let dir = runtime_install();
    for (world, overworld) in [
        (Saved::new().with_level(1).saved_by_bds().await, VOID),
        (
            Saved::new().with_level(FLAT_OF_BDS).saved_by_bds().await,
            FLAT,
        ),
        (
            Saved::new()
                .with_chunk(FIRST_FLAT, ChunkPos::new(0, 0), 0)
                .await,
            FLAT,
        ),
    ] {
        let mut config = asking(overworld);
        set(&mut config, Dimension::Nether, runtime(&dir, SEED));
        let result = world.settle(FULL, config).await;
        assert_eq!(world.record().await, None);
        assert!(result.unwrap_err().to_string().contains("runtime"));
    }
}

#[tokio::test]
async fn a_recorded_runtime_overworld_can_add_a_flat_nether() {
    let dir = runtime_install();
    let world = Saved::new();
    let mut config = asking(runtime(&dir, SEED));
    set(&mut config, Dimension::Nether, VOID);
    world.settle(DEFAULT, config).await.unwrap();
    let original = world.record().await.unwrap();
    assert!(!original.contains_key("Nether"));

    let world = world.with_level(1);
    set(&mut config, Dimension::Nether, FLAT);
    let restored = world.settle(DEFAULT, config).await.unwrap();
    assert_eq!(restored.generator, config.generator);
    assert_eq!(of_config(&restored, Dimension::Nether), FLAT);
    let record = world.record().await.unwrap();
    assert_eq!(record["Overworld"], original["Overworld"]);
    assert_eq!(
        record
            .compound("Nether")
            .unwrap()
            .string("Generator")
            .unwrap(),
        "flat"
    );
}

#[tokio::test]
async fn runtime_bedrock_keeps_its_seed_and_requires_runtime_data_on_reopen() {
    let dir = runtime_install();
    let saved = Saved::new();
    let selected = runtime(&dir, SEED);
    let world = saved.settle(DEFAULT, asking(selected)).await.unwrap();
    assert_eq!(world.generator, selected);
    let reopened = saved
        .settle(DEFAULT, asking(runtime(&dir, 44)))
        .await
        .unwrap();
    assert_eq!(reopened.generator, selected);
    let error = saved.settle(FULL, asking(BEDROCK)).await.unwrap_err();
    assert!(error.to_string().contains("bds_dir"));
    let baked = Saved::new();
    baked.settle(FULL, asking(BEDROCK)).await.unwrap();
    assert!(baked.settle(DEFAULT, asking(selected)).await.is_err());
    assert!(baked.settle(with_env(&dir), asking(FLAT)).await.is_err());
}

#[tokio::test]
async fn runtime_bedrock_reopens_only_with_the_original_terrain_provider() {
    let dir = runtime_install();
    let settings = dir.path().join("noise_settings");
    std::fs::create_dir(&settings).unwrap();
    std::fs::write(
        settings.join("overworld.json"),
        serde_json::json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
            "sea_level":63,"noise_router":{"final_density":1}
        })
        .to_string(),
    )
    .unwrap();
    let java = Build {
        java_data_dir: Some(dir.path()),
        ..DEFAULT
    };
    let selected = asking(runtime(&dir, SEED));
    for (first, other) in [(java, DEFAULT), (DEFAULT, java)] {
        let saved = Saved::new();
        saved.settle(first, selected).await.unwrap();
        let original = saved.record().await;
        assert!(saved.settle(other, selected).await.is_err());
        assert_eq!(saved.record().await, original);
        saved.settle(first, selected).await.unwrap();
    }
}

#[tokio::test]
async fn environment_fallback_only_selects_runtime_on_an_unbaked_build() {
    let dir = runtime_install();
    for (build, name) in [
        (with_env(&dir), "bedrock_runtime"),
        (
            Build {
                bds_env: with_env(&dir).bds_env,
                ..FULL
            },
            "bedrock",
        ),
    ] {
        let saved = Saved::new();
        saved.settle(build, asking(BEDROCK)).await.unwrap();
        let record = saved.record().await.unwrap();
        for (field, _) in fields(&asking(BEDROCK)) {
            assert_eq!(
                record.compound(field).unwrap().string("Generator").unwrap(),
                name
            );
        }
        let reopened = saved.settle(build, asking(FLAT)).await.unwrap();
        assert_eq!(
            reopened.generator,
            if build.bedrock {
                BEDROCK
            } else {
                runtime(&dir, SEED)
            }
        );
    }
}

#[tokio::test]
async fn a_new_world_keeps_what_its_first_start_chose() {
    let world = Saved::new();
    assert_eq!(world.start(asking(JAVA)).await, [JAVA; 3]);
    let world = world.with_level(1);
    // Neither another seed nor another generator in the config changes it.
    for asked in [JAVA, OTHER, FLAT, BEDROCK] {
        assert_eq!(world.start(asking(asked)).await, [JAVA; 3]);
    }
}

#[tokio::test]
async fn an_old_a_new_and_a_world_of_bds_get_their_generators_also_after_a_restart() {
    let of_bds = Saved::new().with_level(1).saved_by_bds();
    let flat_of_bds = || Saved::new().with_level(FLAT_OF_BDS).saved_by_bds();
    let flat = [FLAT, BEDROCK, BEDROCK];
    for (what, world, config, expected) in [
        ("new", Saved::new(), BEDROCK, [BEDROCK; 3]),
        (
            "old",
            Saved::new().with_level(1),
            BEDROCK,
            [FIRST_BEDROCK, JAVA, JAVA],
        ),
        ("BDS's", of_bds.await, OTHER, [BEDROCK; 3]),
        ("BDS's flat", flat_of_bds().await, OTHER, flat),
        ("BDS's flat, asked flat", flat_of_bds().await, FLAT, flat),
    ] {
        for start in ["first", "second"] {
            let made = world.start(asking(config)).await;
            assert_eq!(made, expected, "{what} world, {start} start");
        }
    }
}

/// A flat world from before the record goes on with its grass at y 3, a new one has
/// it where BDS does, and both stay so. Where only the Nether or the End runs, a new
/// one has it at y 3 too: they have no blocks below 0.
#[tokio::test]
async fn an_old_flat_world_keeps_its_height_and_a_new_one_has_that_of_bds() {
    for dimension in [0, 1, 2] {
        let new = match dimension {
            0 => (2, FLAT, -61),
            _ => (1, FIRST_FLAT, 3),
        };
        for (what, old, (version, made, grass)) in
            [("old", true, (1, FIRST_FLAT, 3)), ("new", false, new)]
        {
            let mut world = Saved::new();
            if old {
                world = world.with_level(FLAT_OF_BDS);
            }
            for start in ["first", "second"] {
                let config = world.settle(FULL, alone(dimension, FLAT)).await.unwrap();
                assert_eq!(config.generator, made, "{what} world, {start} start");
                let record = world.record().await.unwrap();
                let field = ["Overworld", "NetherAlone", "TheEndAlone"][dimension as usize];
                let entry = record.compound(field).unwrap();
                assert_eq!(entry.int("Version").unwrap(), version);
                let generator = config.generator.build();
                let chunk = generator.generate_proto(ChunkPos::new(7, -7)).chunk;
                assert_eq!(chunk.get_block(0, grass, 0), *blocks::GRASS_BLOCK);
                assert_eq!(chunk.get_block(0, grass + 1, 0), *blocks::AIR);
                // Saved by a running server.
                world = world.with_level(FLAT_OF_BDS);
            }
        }
    }
}

/// A platform in the void is no world to go on with, whoever saved it.
#[tokio::test]
async fn a_void_stays_as_the_config_says() {
    let world = Saved::new().with_level(1).saved_by_bds().await;
    assert_eq!(world.start(asking(VOID)).await, [VOID; 3]);
    assert_eq!(world.record().await, None);
}

/// The Nether or the End alone: an old one keeps the first version, and the record
/// has it apart from the one beside an Overworld.
#[tokio::test]
async fn a_dimension_that_runs_alone_keeps_its_generator_too() {
    for (dimension, field) in [(1, "NetherAlone"), (2, "TheEndAlone")] {
        let old = Saved::new().with_level(1);
        for start in ["first", "second"] {
            let world = old.settle(FULL, alone(dimension, BEDROCK)).await.unwrap();
            assert_eq!(world.generator, FIRST_BEDROCK, "{field}, {start} start");
            assert_eq!((world.nether, world.the_end), (None, None));
        }
        let record = old.record().await.unwrap();
        assert_eq!(record.keys().collect::<Vec<_>>(), [field]);
        // Beside an Overworld afterwards: still an old world.
        assert_eq!(
            old.start(asking(BEDROCK)).await,
            [FIRST_BEDROCK, JAVA, JAVA]
        );
        assert_eq!(old.record().await.unwrap().len(), 4);

        let new = Saved::new();
        let world = new.settle(FULL, alone(dimension, BEDROCK)).await.unwrap();
        assert_eq!(world.generator, BEDROCK);
    }
}

/// A world whose generator the build lacks stops the start; nothing is written.
#[tokio::test]
async fn a_build_without_the_worlds_generator_says_what_it_needs() {
    for (generator, dimension, needs) in [
        (JAVA, 0, "java-worldgen"),
        (JAVA, 1, "java-worldgen"),
        (BEDROCK, 0, "bedrock-worldgen"),
        (BEDROCK, 2, "bedrock-worldgen"),
    ] {
        let config = alone(dimension, generator);
        let world = Saved::new();
        for recorded in [false, true] {
            if recorded {
                world.settle(FULL, config).await.unwrap();
            }
            // Whatever the config asks for now, the record counts.
            let asked = if recorded {
                alone(dimension, FLAT)
            } else {
                config
            };
            let error = world.settle(DEFAULT, asked).await.unwrap_err().to_string();
            assert!(error.contains(needs), "{generator:?}: {error}");
            assert_eq!(world.record().await.is_some(), recorded);
        }
    }
    // The implicit secondary dimensions of a new flat world must be available.
    let flat = Saved::new();
    flat.settle(DEFAULT, asking(FLAT)).await.unwrap();
    assert_eq!(flat.start(asking(FLAT)).await[0], FLAT);
}

/// Never replace an existing Java side dimension with new flat terrain.
#[cfg(not(feature = "java-data"))]
#[tokio::test]
async fn a_saved_java_nether_requires_terrain_data() {
    let world = Saved::new();
    let mut original = asking(FLAT);
    original.nether = Some(OtherDimensionConfig {
        generator: Some(JAVA),
        ..Default::default()
    });
    world.settle(FULL, original).await.unwrap();
    let saved = world.record().await;
    let error = world.settle(DEFAULT, asking(FLAT)).await.unwrap_err();
    assert!(error.to_string().contains("UNASTAR_JAVA_DATA_DIR"));
    assert_eq!(world.record().await, saved);
}

/// A failed upgrade must leave the Java Nether and End available on retry.
#[tokio::test]
async fn a_legacy_flat_world_keeps_its_java_dimensions() {
    let at = ChunkPos::new(-3, 700);
    let java = WorldGenerator::Java { seed: 0 };
    let raised = Saved::new().with_chunk(FIRST_FLAT, at, 0).await;
    let reopened = Saved::new()
        .with_chunk(FIRST_FLAT, at, 0)
        .await
        .with_level(FLAT_OF_BDS)
        .saved_by_bds()
        .await;
    let flat = Saved::new()
        .with_chunk(FLAT, at, 0)
        .await
        .with_level(FLAT_OF_BDS);
    for (world, overworld) in [
        (Saved::new().with_level(FLAT_OF_BDS), FIRST_FLAT),
        (raised, FIRST_FLAT),
        (reopened, FIRST_FLAT),
        (flat, FLAT),
        (Saved::new().with_chunk(FLAT, at, 0).await, FLAT),
    ] {
        let start = world.settle(THIS_BUILD, WorldConfig::default()).await;
        if cfg!(feature = "java-data") {
            start.unwrap();
        } else {
            let message = start.unwrap_err().to_string();
            assert!(message.contains("--features java-data"), "{message}");
            assert!(message.contains("UNASTAR_JAVA_DATA_DIR"), "{message}");
            assert_eq!(world.record().await, None);
        }
        let expected = [overworld, java, java];
        assert_eq!(world.start(WorldConfig::default()).await, expected);
        assert_eq!(world.start(asking(OTHER)).await, expected);
    }
}

/// A legacy terrain world keeps its seed even when the server now defaults to flat.
#[tokio::test]
async fn legacy_java_terrain_keeps_the_saved_seed_in_every_dimension() {
    for dimension in [0, 1, 2] {
        let world = Saved::new().with_level(1);
        let config = WorldConfig {
            dimension,
            ..WorldConfig::default()
        };
        if !cfg!(feature = "java-worldgen") {
            let error = world.settle(THIS_BUILD, config).await.unwrap_err();
            assert!(error.to_string().contains("java-worldgen"), "{error}");
            assert_eq!(world.record().await, None);
        }
        let restored = world.settle(FULL, config).await.unwrap();
        assert_eq!(restored.generator, JAVA);
        if dimension == 0 {
            assert_eq!(world.start(asking(OTHER)).await, [JAVA; 3]);
        }
        let restarted = world.settle(FULL, alone(dimension, OTHER)).await.unwrap();
        assert_eq!(restarted.generator, JAVA);
    }
}

/// The default cannot guess a missing generator or seed.
#[tokio::test]
async fn incomplete_legacy_terrain_stays_unrecorded() {
    for field in ["Generator", "RandomSeed"] {
        let world = Saved::new().with_level(1);
        let mut dat = world.files.read().unwrap().unwrap();
        dat.root.remove(field);
        world.files.write(&dat, "world").unwrap();
        let error = world
            .settle(FULL, WorldConfig::default())
            .await
            .unwrap_err();
        assert!(error.to_string().contains(field), "{error}");
        assert_eq!(world.record().await, None);
    }
}

#[tokio::test]
async fn runtime_overworld_cannot_replace_unrecorded_java_terrain() {
    let world = Saved::new().with_level(1);
    let config = asking(WorldGenerator::RuntimeOverworld { seed: 77 });
    let error = world.settle(DEFAULT, config).await.unwrap_err();
    assert!(error.to_string().contains("java-worldgen"), "{error}");
    assert_eq!(world.record().await, None);
    assert_eq!(world.start(config).await, [JAVA; 3]);
    assert_eq!(world.start(config).await, [JAVA; 3]);
}

/// A missing level.dat cannot turn saved terrain into a new flat world.
#[tokio::test]
async fn terrain_without_level_data_refuses_the_flat_default() {
    for dimension in [0, 1, 2] {
        let world = Saved::new();
        let at = ChunkPos::new(9, -4);
        let mut chunk = Chunk::new(at.x, at.z);
        chunk.fill_layers(0..1, *blocks::BEDROCK);
        chunk.fill_layers(1..32, *blocks::STONE);
        world
            .records
            .save_column(at, dimension, &ChunkColumn::new(chunk))
            .await
            .unwrap();
        world.records.flush().await.unwrap();
        for config in [
            alone(dimension, FLAT),
            asking(WorldGenerator::RuntimeOverworld { seed: 77 }),
            WorldConfig::default(),
            WorldConfig {
                dimension,
                bounds: WorldBounds::Radius { radius_chunks: 1 },
                ..WorldConfig::default()
            },
        ] {
            for build in [THIS_BUILD, FULL] {
                let error = world.settle(build, config).await.unwrap_err();
                assert!(error.to_string().contains("level.dat"), "{error}");
                assert_eq!(world.record().await, None);
            }
        }
        if dimension != 0 {
            let mut config = WorldConfig::default();
            let side = if dimension == 1 {
                Dimension::Nether
            } else {
                Dimension::TheEnd
            };
            set(&mut config, side, JAVA);
            let restored = world.settle(FULL, config).await.unwrap();
            assert_eq!(of_config(&restored, side), JAVA);
        }
        assert_eq!(
            world
                .settle(FULL, alone(dimension, JAVA))
                .await
                .unwrap()
                .generator,
            JAVA
        );
    }
}

/// BDS terrain must never pick up flat chunks from a new server's default config.
#[tokio::test]
async fn a_non_flat_bds_world_requires_the_bedrock_generator() {
    let world = Saved::new().with_level(1).saved_by_bds().await;
    let error = world
        .settle(DEFAULT, WorldConfig::default())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("bedrock-worldgen"));
    assert_eq!(world.record().await, None);
    assert_eq!(world.start(WorldConfig::default()).await, [BEDROCK; 3]);
}

/// A build without the Bedrock-style generators leaves the choice in a world of BDS
/// to one that has them.
#[tokio::test]
async fn a_world_of_bds_waits_for_the_build_that_can_go_on_with_it() {
    let world = Saved::new().with_level(1).saved_by_bds().await;
    let java_only = Build {
        bedrock: false,
        ..FULL
    };
    let error = world.settle(java_only, asking(OTHER)).await.unwrap_err();
    assert!(error.to_string().contains("bedrock-worldgen"));
    assert_eq!(world.record().await, None);
    assert_eq!(world.start(asking(OTHER)).await, [BEDROCK; 3]);
}

#[tokio::test]
async fn a_generator_from_the_future_stops_the_start() {
    let world = Saved::new();
    let mut entry = entry(FULL, "Overworld", JAVA).unwrap();
    let Tag::Compound(fields) = &mut entry else {
        unreachable!()
    };
    fields.insert("Version".into(), Tag::Int(JAVA_VERSION as i32 + 1));
    let record = write_record(&[("Nether".to_owned(), entry)].into());
    let put = world
        .records
        .save_level_records(vec![(GENERATORS_KEY.to_vec(), record)], Vec::new());
    put.await.unwrap();
    let result = world.settle(FULL, asking(JAVA)).await;
    assert!(matches!(result, Err(LevelDataError::Record { .. })));
}

/// The record stays when the level data around it is saved.
#[tokio::test]
async fn a_save_of_the_level_data_leaves_the_record() {
    use crate::world::level_data;
    let world = Saved::new();
    world.start(asking(JAVA)).await;
    let mut h = crate::command::exec::test_support::Harness::new();
    let records = std::sync::Arc::new(world.records);
    level_data::open(
        world.files.clone(),
        records.clone(),
        &level_data::new_world(&Default::default()),
    )
    .await
    .unwrap()
    .apply(h.world())
    .unwrap();
    level_data::capture(h.world())
        .unwrap()
        .write()
        .await
        .unwrap();
    let stored = records.load_level_records().await.unwrap();
    assert!(stored.iter().any(|(key, _)| key == GENERATORS_KEY));
}

/// A flat world of ours without a record whose chunks have their floor at y 0 goes on
/// there: saved before there was a level.dat, opened by BDS since, or with a config that
/// asks for something else by now. It is recorded, so nobody looks again.
#[tokio::test]
async fn an_old_flat_world_is_known_by_its_chunks() {
    async fn ours() -> Saved {
        let at = ChunkPos::new(-3, 700);
        Saved::new().with_chunk(FIRST_FLAT, at, 0).await
    }
    async fn by_bds() -> Saved {
        let ours = ours().await.with_level(FLAT_OF_BDS);
        ours.saved_by_bds().await
    }
    for (what, world) in [
        ("no level.dat", ours().await),
        ("ours", ours().await.with_level(FLAT_OF_BDS)),
        ("opened by BDS", by_bds().await),
    ] {
        for asked in [FLAT, JAVA] {
            let settled = world.settle(FULL, asking(asked)).await.unwrap();
            assert_eq!(settled.generator, FIRST_FLAT, "{what}, asked {asked:?}");
        }
        let record = world.record().await.unwrap();
        let entry = record.compound("Overworld").unwrap();
        assert_eq!(entry.int("Version").unwrap(), 1, "{what}");
    }
    // Asked for something else at once.
    for world in [ours().await, by_bds().await] {
        assert_eq!(world.start(asking(OTHER)).await[0], FIRST_FLAT);
    }
}

/// Chunks of other worlds, of BDS's flat ones, of the void and of other dimensions make
/// no old flat world.
#[tokio::test]
async fn other_chunks_make_no_old_flat_world() {
    let at = ChunkPos::new(0, 0);
    let void = WorldGenerator::VoidSpawnPlatform {
        platform_radius_chunks: 0,
    };
    for (what, generator, dimension) in [
        ("the height of BDS", FLAT, 0),
        ("the Nether", FIRST_FLAT, 1),
    ] {
        let world = Saved::new().with_chunk(generator, at, dimension).await;
        assert_eq!(world.start(asking(FLAT)).await[0], FLAT, "{what}");
    }
    let platform = Saved::new().with_chunk(void, at, 0).await;
    assert!(platform.settle(FULL, asking(FLAT)).await.is_err());
    assert_eq!(platform.record().await, None);
    assert_eq!(platform.start(asking(void)).await, [void; 3]);

    let bds = Saved::new().with_chunk(FLAT, at, 0).await;
    let bds = bds.with_level(FLAT_OF_BDS).saved_by_bds().await;
    assert_eq!(bds.start(asking(OTHER)).await, [FLAT, BEDROCK, BEDROCK]);

    // Terrain with bedrock at the floors but no dirt on it, and bedrock somebody placed.
    let mut chunk = Chunk::new(0, 0);
    chunk.fill_layers(-64..-63, *blocks::BEDROCK);
    chunk.fill_layers(-63..60, *blocks::STONE);
    assert_eq!(flat_floor(&chunk), None);
    chunk.fill_layers(0..1, *blocks::BEDROCK);
    assert_eq!(flat_floor(&chunk), None);
    let mut chunk = FLAT.build().generate_proto(at).chunk;
    chunk.fill_layers(0..1, *blocks::BEDROCK);
    chunk.fill_layers(1..3, *blocks::DIRT);
    assert_eq!(flat_floor(&chunk), Some(FLAT));
}

#[tokio::test]
async fn an_old_flat_world_in_blazedb_is_known_by_its_chunks_too() {
    let directory = tempfile::tempdir().unwrap();
    let chunks = BlazeDBProvider::open(directory.path().join("db"), None).unwrap();
    let files = LevelFiles::new(directory.path().join("world"));
    save(&*chunks, FIRST_FLAT, ChunkPos::new(5, -6), 0).await;
    let mut world = asking(FLAT);
    settle_in(FULL, &mut world, &files, &*chunks, &*chunks)
        .await
        .unwrap();
    assert_eq!(world.generator, FIRST_FLAT);
    chunks.close().await.unwrap();
}

/// The level.dat of an old flat world has air below the layers, so that BDS may go on
/// where the world lies; a new one has BDS's own text.
#[tokio::test]
async fn the_level_dat_says_where_a_flat_world_lies() {
    use crate::server::ServerConfig;
    use crate::world::level_data;
    for (generator, below) in [(FIRST_FLAT, Some(64)), (FLAT, None)] {
        for saved_before in [false, true] {
            let mut world = Saved::new();
            if saved_before {
                world = world.with_level(FLAT_OF_BDS);
            }
            let config = ServerConfig {
                world: asking(generator),
                ..ServerConfig::default()
            };
            let mut h = crate::command::exec::test_support::Harness::new();
            let new_world = level_data::new_world(&config);
            level_data::open(
                world.files.clone(),
                std::sync::Arc::new(world.records),
                &new_world,
            )
            .await
            .unwrap()
            .apply(h.world())
            .unwrap();
            let save = level_data::capture(h.world()).unwrap();
            save.write().await.unwrap();
            let layers = world.files.read().unwrap().unwrap().flat_layers().unwrap();
            let air = layers.iter().find(|(block, _)| block == "minecraft:air");
            assert_eq!(air.map(|(_, count)| *count), below);
            assert_eq!(layers.len(), if below.is_some() { 4 } else { 3 });
        }
    }
}

#[tokio::test]
async fn standalone_bedrock_never_switches_legacy_overworld_terrain() {
    let dir = runtime_install();
    for (dimension, field) in [(1, "NetherAlone"), (2, "TheEndAlone")] {
        let saved = Saved::new();
        let config = alone(dimension, runtime(&dir, SEED));
        saved.settle(DEFAULT, config).await.unwrap();
        let mut record = saved.record().await.unwrap();
        let reopened = saved.settle(DEFAULT, config).await.unwrap();
        assert_eq!(reopened.generator, config.generator);
        let mut legacy = record.compound(field).unwrap().clone();
        legacy.insert("Generator".into(), Tag::String("bedrock_runtime".into()));
        for version in 1..=BEDROCK_VERSION {
            legacy.insert("Version".into(), Tag::Int(version as i32));
            record.insert(field.into(), Tag::Compound(legacy.clone()));
            let entry = (GENERATORS_KEY.to_vec(), write_record(&record));
            saved
                .records
                .save_level_records(vec![entry], Vec::new())
                .await
                .unwrap();
            let error = saved.settle(DEFAULT, config).await.unwrap_err();
            assert!(error.to_string().contains("Overworld terrain"));
            assert_eq!(saved.record().await.as_ref(), Some(&record));
        }
    }
}
