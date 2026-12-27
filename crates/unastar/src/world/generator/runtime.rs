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
    sync::{Arc, LazyLock, OnceLock},
};
use unastar_noise::{block_class, runtime::Overworld};

type Paths = (Option<PathBuf>, Option<PathBuf>);
static PATHS: OnceLock<Paths> = OnceLock::new();
static PREPARED: OnceLock<Arc<RuntimeOverworld>> = OnceLock::new();

/// The server's single Overworld, seeded after the saved world has chosen its generator.
pub struct RuntimeOverworld {
    seed: i64,
    tables: Overworld,
    biomes: HashMap<String, NativeBiome>,
}

impl RuntimeOverworld {
    /// Set optional TOML overrides before resolving the saved generator.
    pub fn configure(dir: Option<PathBuf>, jar: Option<PathBuf>) -> Result<(), String> {
        PATHS
            .set((dir, jar))
            .map_err(|_| "runtime Overworld paths already configured".to_owned())
    }

    /// Validate all required local data before committing a generator record.
    pub(crate) fn prepare(seed: i64) -> Result<(), String> {
        if PREPARED.get().is_none() {
            let (dir, jar) = PATHS.get_or_init(Default::default);
            let world = Self::load(seed, dir.as_deref(), jar.as_deref())?;
            let _ = PREPARED.set(Arc::new(world));
        }
        if PREPARED.get().is_none_or(|w| w.seed != seed) {
            return Err("another runtime Overworld seed is already active".into());
        }
        Ok(())
    }

    /// World startup calls prepare before the infallible chunk-pipeline factory.
    pub(crate) fn prepared(seed: i64) -> Arc<Self> {
        PREPARED
            .get()
            .filter(|w| w.seed == seed)
            .expect("runtime Overworld must be prepared at startup")
            .clone()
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
    async fn runtime_overworld_fills_the_default_pipeline() {
        use crate::storage::{
            LevelDBWorldProvider,
            level::{LevelFiles, LevelRecordStore},
        };
        use crate::world::{WorldConfig, WorldGenerator, made_by};

        let dir = tempfile::tempdir().unwrap();
        RuntimeOverworld::configure(Some(dir.path().to_owned()), None).unwrap();
        let files = LevelFiles::new(dir.path().join("world"));
        let db = LevelDBWorldProvider::open(dir.path().join("db")).unwrap();
        let generator = WorldGenerator::RuntimeOverworld { seed: 7 };
        let mut config = WorldConfig {
            generator,
            ..Default::default()
        };
        assert!(
            made_by::settle(&mut config, &files, &db, &db)
                .await
                .is_err()
        );
        assert!(db.load_level_records().await.unwrap().is_empty());

        let settings = dir.path().join("noise_settings");
        fs::create_dir(&settings).unwrap();
        let gradient = json!({"type":"minecraft:y_clamped_gradient","from_y":0,"to_y":160,"from_value":1,"to_value":-1});
        let data = json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},"sea_level":63,
            "noise_router":{"final_density":{"type":"minecraft:interpolated","argument":gradient},
                "temperature":0,"vegetation":0,"continents":0,"erosion":0,"depth":0,"ridges":0}
        });
        fs::write(settings.join("overworld.json"), data.to_string()).unwrap();
        fs::write(dir.path().join("biome_parameters_overworld.json"),json!({
            "biomes":[{"biome":"minecraft:desert","parameters":{"temperature":0,"humidity":0,"continentalness":0,"erosion":0,"depth":0,"weirdness":0,"offset":0}}]
        }).to_string()).unwrap();
        made_by::settle(&mut config, &files, &db, &db)
            .await
            .unwrap();
        let mut reopened = WorldConfig::default();
        made_by::settle(&mut reopened, &files, &db, &db)
            .await
            .unwrap();
        assert_eq!(reopened.generator, generator);
        let world = reopened.generator.build();
        let pos = ChunkPos::new(-1, 3);
        let proto = world.generate_proto(pos);
        assert_eq!(proto.chunk.get_block(9, 79, 4), *blocks::STONE);
        assert_eq!(proto.chunk.get_block(9, 80, 4), *blocks::AIR);
        assert_eq!(
            proto.biomes.get(3, 7, 0),
            RuntimeOverworld::prepared(7).biomes["minecraft:desert"]
        );
        let pipeline = super::super::ChunkPipeline::new(world);
        assert_eq!(pipeline.find_spawn().y, 80);
    }
}
