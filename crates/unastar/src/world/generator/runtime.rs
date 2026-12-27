//! Base terrain only. Saved Java and Bedrock worlds retain their original generators.

use super::{
    DecorationRegion, Generator, NativeBiome, ProtoChunk, QuartBiomes, SpawnPoint,
    proto::DenseBlocks,
};
use crate::world::{
    Chunk, ChunkPos, WorldBounds,
    chunk::{BlockStateSpace, DEFAULT_BIOME_ID, MIN_Y, blocks},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};
use unastar_noise::{block_class, runtime::Overworld};

// The copyable WorldGenerator stores only the seed. Pipelines own the tables.
static ACTIVE: LazyLock<Mutex<HashMap<i64, Weak<RuntimeOverworld>>>> =
    LazyLock::new(Default::default);

/// Seeded terrain tables and the spawn points derived from them.
pub struct RuntimeOverworld {
    seed: i64,
    tables: Overworld,
    biomes: HashMap<String, NativeBiome>,
    dir: Option<PathBuf>,
    jar: Option<PathBuf>,
    spawns: Mutex<HashMap<WorldBounds, SpawnPoint>>,
}

impl RuntimeOverworld {
    /// Keep the returned handle until the chunk pipeline owns the generator.
    pub(crate) fn prepare(
        seed: i64,
        dir: Option<&Path>,
        jar: Option<&Path>,
    ) -> Result<Arc<Self>, String> {
        let mut active = ACTIVE.lock().expect("runtime generator lock poisoned");
        active.retain(|_, world| world.strong_count() != 0);
        if let Some(world) = active.get(&seed).and_then(Weak::upgrade) {
            if (world.dir.as_deref(), world.jar.as_deref()) != (dir, jar) {
                return Err(format!(
                    "runtime Overworld seed {seed} is active with different Java data paths"
                ));
            }
            return Ok(world);
        }
        let world = Arc::new(Self::load(seed, dir, jar)?);
        active.insert(seed, Arc::downgrade(&world));
        Ok(world)
    }

    /// Standalone callers without a server use the environment.
    pub(crate) fn prepared(seed: i64) -> Arc<Self> {
        let active = ACTIVE.lock().expect("runtime generator lock poisoned");
        if let Some(world) = active.get(&seed).and_then(Weak::upgrade) {
            return world;
        }
        drop(active);
        Self::prepare(seed, None, None).expect("runtime Overworld must be prepared at startup")
    }

    /// A later server can use different tables with the same seed.
    pub(crate) fn spawn(self: &Arc<Self>, bounds: WorldBounds) -> SpawnPoint {
        let mut spawns = self.spawns.lock().expect("spawn cache lock poisoned");
        *spawns
            .entry(bounds)
            .or_insert_with(|| super::ChunkPipeline::new(self.clone()).find_spawn_within(bounds))
    }

    /// Load one independent generator for tools or the server.
    pub fn load(
        seed: i64,
        java_data_dir: Option<&Path>,
        java_server_jar: Option<&Path>,
    ) -> Result<Self, String> {
        let tables = Overworld::load(seed, java_data_dir, java_server_jar)?;
        // Geyser's MIT mapping is independent of the operator's Java tables.
        let biomes: HashMap<String, NativeBiome> = serde_json::from_slice(include_bytes!(
            "../../../../unastar_noise/java_data/bedrock_biomes.json"
        ))
        .map_err(|e| e.to_string())?;
        for name in tables.biome_names() {
            if !biomes.contains_key(name) {
                return Err(format!("no Bedrock biome mapping for {name}"));
            }
        }
        if !tables.has_biomes() {
            tracing::warn!(
                "No Overworld climate report supplied. Base terrain will use the plains biome."
            );
        }
        Ok(Self {
            seed,
            tables,
            biomes,
            dir: java_data_dir.map(Path::to_owned),
            jar: java_server_jar.map(Path::to_owned),
            spawns: Mutex::default(),
        })
    }
}

impl Generator for RuntimeOverworld {
    fn seed(&self) -> i64 {
        self.seed
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let (x, z) = (pos.x * 16, pos.z * 16);
        let mut dense = DenseBlocks::filled(*blocks::AIR, BlockStateSpace::Bedrock);
        let (stone, water, bedrock) = (*blocks::STONE, *blocks::WATER, *blocks::BEDROCK);
        self.tables.fill_density(x, z, |dx, y, dz, values| {
            for (lane, density) in values.into_iter().enumerate() {
                let y = y + lane as i32;
                let block = if y == MIN_Y {
                    bedrock
                } else if density > 0. {
                    stone
                } else if y < self.tables.sea_level() {
                    water
                } else {
                    continue;
                };
                dense.set_block(dx, y as i16, dz, block);
            }
        });
        let mut biomes = QuartBiomes::filled(DEFAULT_BIOME_ID as NativeBiome);
        self.tables.fill_biomes(x, z, |qx, qy, qz, name| {
            biomes.set(qx, qy, qz, self.biomes[name])
        });
        ProtoChunk {
            pos,
            chunk: dense.to_chunk(pos),
            biomes,
        }
    }

    fn decorates(&self) -> bool {
        false
    }
    fn decorate(&self, _: &mut DecorationRegion<'_>) {}
    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    fn block_classes(&self) -> &'static [u8] {
        static CLASSES: LazyLock<Vec<u8>> = LazyLock::new(|| {
            let solid = block_class::BLOCKS_MOTION | block_class::FULL_TOP_FACE;
            let mut classes = Vec::new();
            for (id, class) in [
                (*blocks::AIR, block_class::AIR),
                (*blocks::STONE, solid),
                (*blocks::BEDROCK, solid),
                (*blocks::WATER, block_class::FLUID | block_class::WATER),
            ] {
                let i = id as usize;
                if i >= classes.len() {
                    classes.resize(i + 1, block_class::UNMAPPED);
                }
                classes[i] = class;
            }
            classes
        });
        &CLASSES
    }

    fn find_spawn(&self, chunk_at: &dyn Fn(ChunkPos) -> Chunk, bounds: WorldBounds) -> SpawnPoint {
        super::spawn::java_spawn((0, 0), bounds, chunk_at, self.block_classes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[tokio::test]
    async fn runtime_overworld_uses_server_config_paths() {
        let dir = tempfile::tempdir().unwrap();
        for jar in [false, true] {
            let mut config = crate::config::UnastarConfig::default();
            let missing = dir
                .path()
                .join(if jar { "missing.jar" } else { "missing-data" });
            config.server.level_name = dir.path().join("world").display().to_string();
            config.players.data_dir = dir.path().join("players");
            config.world.generator = crate::world::WorldGenerator::RuntimeOverworld { seed: 19 };
            if jar {
                config.java_server_jar = Some(missing.clone());
            } else {
                config.java_data_dir = Some(missing.clone());
            }
            let Err(error) = crate::UnastarServer::new(Arc::new(config)).await else {
                panic!("accepted a missing data source");
            };
            assert!(
                error.to_string().contains(&missing.display().to_string()),
                "{error}"
            );
        }
    }

    #[tokio::test]
    async fn runtime_overworld_fills_the_default_pipeline() {
        use crate::storage::{
            LevelDBWorldProvider,
            level::{LevelFiles, LevelRecordStore},
        };
        use crate::world::{WorldConfig, WorldGenerator, made_by};

        let dir = tempfile::tempdir().unwrap();
        let files = LevelFiles::new(dir.path().join("world"));
        let db = LevelDBWorldProvider::open(dir.path().join("db")).unwrap();
        let generator = WorldGenerator::RuntimeOverworld { seed: 7 };
        let mut config = crate::config::UnastarConfig {
            java_data_dir: Some(dir.path().to_owned()),
            world: WorldConfig {
                generator,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            made_by::settle_server(&mut config, &files, &db, &db)
                .await
                .is_err()
        );
        assert!(db.load_level_records().await.unwrap().is_empty());

        let settings = dir.path().join("noise_settings");
        fs::create_dir(&settings).unwrap();
        let gradient = json!({"type":"minecraft:y_clamped_gradient","from_y":0,"to_y":160,"from_value":1,"to_value":-1});
        let mut data = json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},"sea_level":63,
            "noise_router":{"final_density":{"type":"minecraft:interpolated","argument":gradient},
                "temperature":0,"vegetation":0,"continents":0,"erosion":0,"depth":0,"ridges":0}
        });
        fs::write(settings.join("overworld.json"), data.to_string()).unwrap();
        fs::write(dir.path().join("biome_parameters_overworld.json"),json!({
            "biomes":[{"biome":"minecraft:desert","parameters":{"temperature":0,"humidity":0,"continentalness":0,"erosion":0,"depth":0,"weirdness":0,"offset":0}}]
        }).to_string()).unwrap();
        let prepared = made_by::settle_server(&mut config, &files, &db, &db)
            .await
            .unwrap()
            .unwrap();
        let mut reopened = crate::config::UnastarConfig {
            java_data_dir: config.java_data_dir.clone(),
            ..Default::default()
        };
        let again = made_by::settle_server(&mut reopened, &files, &db, &db)
            .await
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&prepared, &again));
        assert_eq!(reopened.world.generator, generator);
        let world = reopened.world.generator.build();
        let other = RuntimeOverworld::prepare(8, Some(dir.path()), None).unwrap();
        assert_eq!(RuntimeOverworld::prepared(8).seed(), other.seed());
        let next = tempfile::tempdir().unwrap();
        let different = RuntimeOverworld::prepare(7, Some(next.path()), None);
        assert!(matches!(different, Err(e) if e.contains("different Java data paths")));
        let pos = ChunkPos::new(-1, 3);
        let proto = world.generate_proto(pos);
        assert_eq!(proto.chunk.get_block(9, 79, 4), *blocks::STONE);
        assert_eq!(proto.chunk.get_block(9, 80, 4), *blocks::AIR);
        assert_eq!(
            proto.biomes.get(3, 7, 0),
            RuntimeOverworld::prepared(7).biomes["minecraft:desert"]
        );
        drop((prepared, again));
        let pipeline = super::super::ChunkPipeline::new(world);
        assert_eq!(pipeline.find_spawn().y, 80);
        assert_eq!(generator.spawn(WorldBounds::Infinite).y, 80);
        drop(pipeline);

        // A replacement server must not inherit the previous terrain's spawn.
        data["noise_router"]["final_density"]["argument"]["to_y"] = json!(224);
        let settings = next.path().join("noise_settings");
        fs::create_dir(&settings).unwrap();
        fs::write(settings.join("overworld.json"), data.to_string()).unwrap();
        let _replacement = RuntimeOverworld::prepare(7, Some(next.path()), None).unwrap();
        assert_eq!(generator.spawn(WorldBounds::Infinite).y, 112);
    }
}
