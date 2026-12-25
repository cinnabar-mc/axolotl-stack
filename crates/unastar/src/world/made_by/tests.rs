use super::*;
use crate::storage::LevelDBWorldProvider;
use crate::storage::level::dat::NewWorld;
use crate::storage::level::records::BDS_KEY;

/// Below 0: the versions of the Bedrock-style Overworld differ in it.
const SEED: i64 = -7;
const JAVA: WorldGenerator = WorldGenerator::Java { seed: SEED };
const OTHER: WorldGenerator = WorldGenerator::Java { seed: 12345 };
const BEDROCK: WorldGenerator = WorldGenerator::bedrock(SEED);
const FIRST_BEDROCK: WorldGenerator = WorldGenerator::Bedrock {
    seed: SEED,
    version: 1,
};
const FLAT: WorldGenerator = WorldGenerator::SuperFlat;
const FIRST_FLAT: WorldGenerator = WorldGenerator::RaisedFlat;

const FULL: Build = Build {
    java_templates: true,
    bedrock: true,
};
const DEFAULT: Build = Build {
    java_templates: false,
    bedrock: false,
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

    async fn settle(
        &self,
        build: Build,
        mut world: WorldConfig,
    ) -> Result<WorldConfig, LevelDataError> {
        settle_in(build, &mut world, &self.files, &self.records).await?;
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
/// it where BDS does, and both stay so, also where only the Nether runs.
#[tokio::test]
async fn an_old_flat_world_keeps_its_height_and_a_new_one_has_that_of_bds() {
    use crate::world::ChunkPos;
    use crate::world::chunk::blocks;
    for dimension in [0, 1] {
        for (what, old, version, made, grass) in [
            ("old", true, 1, FIRST_FLAT, 3),
            ("new", false, 2, FLAT, -61),
        ] {
            let mut world = Saved::new();
            if old {
                world = world.with_level(FLAT_OF_BDS);
            }
            for start in ["first", "second"] {
                let config = world.settle(FULL, alone(dimension, FLAT)).await.unwrap();
                assert_eq!(config.generator, made, "{what} world, {start} start");
                let record = world.record().await.unwrap();
                let field = ["Overworld", "NetherAlone"][dimension as usize];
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
    let void = WorldGenerator::VoidSpawnPlatform {
        platform_radius_chunks: 2,
    };
    let world = Saved::new().with_level(1).saved_by_bds().await;
    assert_eq!(world.start(asking(void)).await, [void; 3]);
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
    // The Java-style Nether and End of a flat world only lack their structures.
    let flat = Saved::new();
    flat.settle(DEFAULT, asking(FLAT)).await.unwrap();
    assert_eq!(flat.start(asking(FLAT)).await[0], FLAT);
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
    let made = world.settle(java_only, asking(OTHER)).await.unwrap();
    assert_eq!(made.generator, OTHER);
    assert_eq!(world.record().await, None);
    assert_eq!(world.start(asking(OTHER)).await, [BEDROCK; 3]);
}

#[tokio::test]
async fn a_generator_from_the_future_stops_the_start() {
    let world = Saved::new();
    let mut entry = entry(JAVA).unwrap();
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
