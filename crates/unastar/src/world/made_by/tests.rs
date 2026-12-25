use super::*;
use crate::storage::LevelDBWorldProvider;
use crate::storage::level::dat::NewWorld;
use crate::storage::level::records::BIOMES_OF_BDS_KEY;

const SEED: i64 = -7;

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

    /// As it is after a save: with a `level.dat` of `seed`.
    fn with_level(self, seed: i64, generator: i32) -> Self {
        let dat = LevelDat::fresh(&NewWorld {
            level_name: "world".into(),
            seed,
            generator,
            game_type: 0,
            difficulty: 1,
        });
        self.files.write(&dat, "world").unwrap();
        self
    }

    #[cfg(feature = "bedrock-worldgen")]
    async fn saved_by_bds(self) -> Self {
        let record = (BIOMES_OF_BDS_KEY.to_vec(), b"any".to_vec());
        let put = self.records.save_level_records(vec![record], Vec::new());
        put.await.unwrap();
        self
    }

    /// The generators of the three dimensions when a server with `config` starts.
    async fn start(&self, config: WorldConfig) -> [WorldGenerator; 3] {
        let mut world = config;
        settle(&mut world, &self.files, &self.records)
            .await
            .unwrap();
        Dimension::ALL.map(|dimension| world.beside(dimension).unwrap().generator)
    }
}

fn asking(generator: WorldGenerator) -> WorldConfig {
    WorldConfig {
        generator,
        ..WorldConfig::default()
    }
}

const JAVA: WorldGenerator = WorldGenerator::Java { seed: SEED };

#[tokio::test]
async fn a_new_world_keeps_what_its_first_start_chose() {
    let world = Saved::new();
    assert_eq!(world.start(asking(JAVA)).await, [JAVA; 3]);
    let world = world.with_level(SEED, 1);
    assert_eq!(world.start(asking(JAVA)).await, [JAVA; 3]);
    // Neither another seed nor another generator in the config changes it.
    for other in [WorldGenerator::Java { seed: 5 }, WorldGenerator::SuperFlat] {
        assert_eq!(world.start(asking(other)).await, [JAVA; 3]);
    }
}

#[cfg(feature = "bedrock-worldgen")]
#[tokio::test]
async fn an_old_a_new_and_a_world_of_bds_get_their_generators_also_after_a_restart() {
    let bedrock = WorldGenerator::bedrock(SEED);
    let first = WorldGenerator::Bedrock {
        seed: SEED,
        version: 1,
    };
    let other = WorldGenerator::Java { seed: 12345 };
    let flat = [WorldGenerator::SuperFlat, bedrock, bedrock];
    let new = Saved::new();
    let old = Saved::new().with_level(SEED, 1);
    let bds = Saved::new().with_level(SEED, 1).saved_by_bds().await;
    let flat_bds = Saved::new().with_level(SEED, 2).saved_by_bds().await;
    for (what, world, config, expected) in [
        ("new", new, bedrock, [bedrock; 3]),
        ("old", old, bedrock, [first, JAVA, JAVA]),
        ("BDS's", bds, other, [bedrock; 3]),
        ("BDS's flat", flat_bds, other, flat),
    ] {
        for start in ["first", "second"] {
            let made = world.start(asking(config)).await;
            assert_eq!(made, expected, "{what} world, {start} start");
        }
        // The dimensions' generators are really these.
        let mut settled = asking(config);
        settle(&mut settled, &world.files, &world.records)
            .await
            .unwrap();
        let nether = settled.beside(Dimension::Nether).unwrap().generator;
        assert_eq!(nether.build_in(Dimension::Nether).seed(), SEED, "{what}");
    }
}

/// A flat world from before the record goes on with its grass at y 3, a new one has
/// it where BDS does, and both stay so.
#[tokio::test]
async fn an_old_flat_world_keeps_its_height_and_a_new_one_has_that_of_bds() {
    use crate::world::ChunkPos;
    use crate::world::chunk::blocks;
    let old = Saved::new().with_level(0, 2);
    let new = Saved::new();
    for (what, world, made, grass) in [
        ("old", old, WorldGenerator::RaisedFlat, 3),
        ("new", new, WorldGenerator::SuperFlat, -61),
    ] {
        for start in ["first", "second"] {
            let [overworld, ..] = world.start(asking(WorldGenerator::SuperFlat)).await;
            assert_eq!(overworld, made, "{what} world, {start} start");
            let chunk = overworld.build().generate_proto(ChunkPos::new(7, -7)).chunk;
            assert_eq!(chunk.get_block(0, grass, 0), *blocks::GRASS_BLOCK);
            assert_eq!(chunk.get_block(0, grass + 1, 0), *blocks::AIR);
        }
        // The new one has a level.dat at its second start in a running server.
        let world = world.with_level(0, 2);
        let [overworld, ..] = world.start(asking(WorldGenerator::SuperFlat)).await;
        assert_eq!(overworld, made, "{what} world, once saved");
    }
}

/// The only dimension of a server has its flat floor where it always was.
#[tokio::test]
async fn a_flat_nether_of_its_own_stays_at_0() {
    let world = Saved::new();
    let mut config = asking(WorldGenerator::SuperFlat);
    config.dimension = 1;
    settle(&mut config, &world.files, &world.records)
        .await
        .unwrap();
    assert_eq!(config.generator, WorldGenerator::RaisedFlat);
}

#[tokio::test]
async fn a_generator_from_the_future_stops_the_start() {
    let world = Saved::new();
    world.start(asking(JAVA)).await;
    let mut record = Compound::new();
    let mut entry = entry(JAVA).unwrap();
    let Tag::Compound(fields) = &mut entry else {
        unreachable!()
    };
    fields.insert("Version".into(), Tag::Int(JAVA_VERSION as i32 + 1));
    record.insert("Nether".into(), entry);
    let record = (GENERATORS_KEY.to_vec(), write_record(&record));
    let put = world.records.save_level_records(vec![record], Vec::new());
    put.await.unwrap();
    let mut config = asking(JAVA);
    let result = settle(&mut config, &world.files, &world.records).await;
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
