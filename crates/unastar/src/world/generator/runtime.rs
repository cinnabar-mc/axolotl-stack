//! Base terrain only. Saved Java and Bedrock worlds retain their original generators.

use super::{
    DecorationRegion, Generator, NativeBiome, ProtoChunk, QuartBiomes, SpawnPoint,
    proto::DenseBlocks,
};
use crate::world::{
    Chunk, ChunkPos, WorldBounds, WorldGenerator,
    chunk::{BlockStateSpace, DEFAULT_BIOME_ID, blocks},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};
use unastar_noise::runtime::{CellWrite, Overworld, TerrainBlock, resolve_inputs};
use unastar_packs::cache::Cache;

// Settlement, chunk generation and spawn search share only identical inputs.
#[derive(PartialEq, Eq, Hash)]
struct Source {
    seed: i64,
    dir: Option<PathBuf>,
    jar: Option<PathBuf>,
}

static ACTIVE: LazyLock<Mutex<HashMap<Source, Weak<RuntimeOverworld>>>> =
    LazyLock::new(Default::default);

/// Seeded terrain tables and the spawn points derived from them.
pub struct RuntimeOverworld {
    seed: i64,
    tables: Overworld,
    biomes: HashMap<String, NativeBiome>,
    spawns: Mutex<HashMap<(WorldGenerator, WorldBounds), SpawnPoint>>,
}

impl RuntimeOverworld {
    /// Keep the returned handle until the chunk pipeline owns the generator.
    pub(crate) fn prepare(
        seed: i64,
        dir: Option<&Path>,
        jar: Option<&Path>,
        cache: Option<&Cache>,
    ) -> Result<Arc<Self>, String> {
        let (dir, jar) = resolve_inputs(dir, jar);
        let source = Source { seed, dir, jar };
        let mut active = ACTIVE.lock().expect("runtime generator lock poisoned");
        active.retain(|_, world| world.strong_count() != 0);
        if let Some(world) = active.get(&source).and_then(Weak::upgrade) {
            return Ok(world);
        }
        let world = Arc::new(Self::load(
            seed,
            source.dir.as_deref(),
            source.jar.as_deref(),
            cache,
        )?);
        active.insert(source, Arc::downgrade(&world));
        Ok(world)
    }

    /// BDS-only worlds need no Java inputs. Invalid configured inputs still fail startup.
    pub(crate) fn optional(
        seed: i64,
        dir: Option<&Path>,
        jar: Option<&Path>,
        cache: Option<&Cache>,
    ) -> Result<Option<Arc<Self>>, String> {
        let (dir, jar) = resolve_inputs(dir, jar);
        if dir.is_none() && jar.is_none() {
            return Ok(None);
        }
        Self::prepare(seed, dir.as_deref(), jar.as_deref(), cache).map(Some)
    }

    /// SHA-256 of the resources the terrain was compiled from.
    pub(crate) fn inputs(&self) -> [u8; 32] {
        self.tables.inputs()
    }

    /// Different pack stacks can change the floor above the same density field.
    pub(crate) fn spawn(
        &self,
        generator: WorldGenerator,
        bounds: WorldBounds,
        find: impl FnOnce() -> SpawnPoint,
    ) -> SpawnPoint {
        let mut spawns = self.spawns.lock().expect("spawn cache lock poisoned");
        *spawns.entry((generator, bounds)).or_insert_with(find)
    }

    /// Load one independent generator for tools or the server.
    pub fn load(
        seed: i64,
        java_data_dir: Option<&Path>,
        java_server_jar: Option<&Path>,
        cache: Option<&Cache>,
    ) -> Result<Self, String> {
        let (dir, jar) = resolve_inputs(java_data_dir, java_server_jar);
        let resources = jar.map(|jar| super::ahead::resources(&jar, cache));
        let resources = resources.transpose()?;
        let tables = Overworld::load_from(seed, dir.as_deref(), resources.as_ref(), cache)?;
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
            spawns: Mutex::default(),
        })
    }

    /// All workers use the corner cache owned by the same seeded tables.
    fn terrain(&self, pos: ChunkPos) -> (DenseBlocks, QuartBiomes) {
        let (x, z) = (pos.x * 16, pos.z * 16);
        let mut dense = DenseBlocks::filled(*blocks::AIR, BlockStateSpace::Bedrock);
        let (stone, water, bedrock) = (*blocks::STONE, *blocks::WATER, *blocks::BEDROCK);
        let material = |block| match block {
            TerrainBlock::Air => *blocks::AIR,
            TerrainBlock::Stone => stone,
            TerrainBlock::Water => water,
            TerrainBlock::Bedrock => bedrock,
        };
        self.tables.fill_cells(x, z, |write| match write {
            CellWrite::Box(_, TerrainBlock::Air)
            | CellWrite::Block {
                block: TerrainBlock::Air,
                ..
            } => {}
            CellWrite::Box(b, block) => {
                dense.fill_box(b.x0..b.x1, b.y0..b.y1, b.z0..b.z1, material(block))
            }
            CellWrite::Block { x, y, z, block } => dense.set_block(x, y as i16, z, material(block)),
        });
        let mut biomes = QuartBiomes::filled(DEFAULT_BIOME_ID as NativeBiome);
        self.tables.fill_biomes(x, z, |qx, qy, qz, name| {
            biomes.set(qx, qy, qz, self.biomes[name])
        });
        (dense, biomes)
    }

    /// Scalar material selection before the runtime started accepting uniform boxes.
    #[cfg(test)]
    pub(super) fn density_reference(&self, pos: ChunkPos) -> ProtoChunk {
        use crate::world::chunk::MIN_Y;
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
}

impl Generator for RuntimeOverworld {
    fn seed(&self) -> i64 {
        self.seed
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let (dense, biomes) = self.terrain(pos);
        ProtoChunk {
            pos,
            chunk: dense.to_chunk(pos),
            biomes,
        }
    }

    fn dense_terrain(&self, pos: ChunkPos) -> Option<(DenseBlocks, QuartBiomes)> {
        Some(self.terrain(pos))
    }

    fn decorates(&self) -> bool {
        false
    }
    fn decorate(&self, _: &mut DecorationRegion<'_>) {}
    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    fn block_classes(&self) -> &'static [u8] {
        // The search may see finished Bedrock surfaces and features.
        super::bedrock::runtime::block_classes()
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

    #[test]
    fn runtime_overworld_uses_server_config_paths() {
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
            let Err(error) = crate::GameServer::try_with_config(config.server_config()) else {
                panic!("game server accepted a missing data source");
            };
            assert!(error.contains(&missing.display().to_string()), "{error}");
        }
    }

    #[tokio::test]
    async fn runtime_overworld_game_servers_keep_their_own_tables() {
        use crate::world::{ChunkManager, WorldGenerator};
        let make = |top: i32| {
            let dir = tempfile::tempdir().unwrap();
            let mut config = crate::config::UnastarConfig {
                java_data_dir: Some(dir.path().to_owned()),
                ..Default::default()
            };
            config.world.generator = WorldGenerator::RuntimeOverworld { seed: 118 };
            config.world.generation_threads = 1;
            config.spawn_rules.clear();
            config.players.data_dir = dir.path().join("players");
            let settings = dir.path().join("noise_settings");
            fs::create_dir(&settings).unwrap();
            let data = json!({
                "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},"sea_level":63,
                "noise_router":{"final_density":{"type":"minecraft:y_clamped_gradient",
                    "from_y":0,"to_y":top,"from_value":1,"to_value":-1}}
            });
            fs::write(settings.join("overworld.json"), data.to_string()).unwrap();
            let server = crate::GameServer::with_config(config.server_config());
            (dir, config, server)
        };
        let (_low, low_config, low) = make(160);
        let (_high, high_config, high) = make(224);
        for (config, server, y) in [(low_config, low, 80), (high_config, high, 112)] {
            let chunks = server.ecs.world().resource::<ChunkManager>();
            let chunk = chunks.generate_chunk(0, 0);
            assert_eq!(chunk.get_block(0, y - 1, 0), *blocks::STONE);
            assert_eq!(chunk.get_block(0, y, 0), *blocks::AIR);
            let store = crate::config::PlayerDataStore::new(config.players.data_dir.clone());
            let spawn = crate::server::resolve_spawn_location(
                &config,
                None,
                &jolyne::WorldTemplate::default(),
                &store,
                None,
            )
            .await;
            assert_eq!(spawn.y, f32::from(y));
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
            made_by::settle_server(&mut config, &files, &db, &db, None)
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
        let prepared = made_by::settle_server(&mut config, &files, &db, &db, None)
            .await
            .unwrap()
            .unwrap();
        let mut reopened = crate::config::UnastarConfig {
            java_data_dir: config.java_data_dir.clone(),
            ..Default::default()
        };
        let again = made_by::settle_server(&mut reopened, &files, &db, &db, None)
            .await
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&prepared, &again));
        assert_eq!(reopened.world.generator, generator);
        let world = reopened
            .world
            .generator
            .build_with_data(reopened.java_data_dir.as_deref(), None)
            .unwrap();
        let other = RuntimeOverworld::prepare(8, Some(dir.path()), None, None).unwrap();
        assert_eq!(other.seed(), 8);
        let next = tempfile::tempdir().unwrap();
        let pos = ChunkPos::new(-1, 3);
        let proto = world.generate_proto(pos);
        assert_eq!(proto.chunk.get_block(9, 79, 4), *blocks::STONE);
        assert_eq!(proto.chunk.get_block(9, 80, 4), *blocks::AIR);
        assert_eq!(
            proto.biomes.get(3, 7, 0),
            prepared.biomes["minecraft:desert"]
        );
        drop((prepared, again));
        let pipeline = super::super::ChunkPipeline::new(world);
        assert_eq!(pipeline.find_spawn().y, 80);
        assert_eq!(
            generator
                .spawn_with_data(WorldBounds::Infinite, Some(dir.path()), None, None)
                .y,
            80
        );
        drop(pipeline);

        // A replacement server must not inherit the previous terrain's spawn.
        data["noise_router"]["final_density"]["argument"]["to_y"] = json!(224);
        let settings = next.path().join("noise_settings");
        fs::create_dir(&settings).unwrap();
        fs::write(settings.join("overworld.json"), data.to_string()).unwrap();
        let _replacement = RuntimeOverworld::prepare(7, Some(next.path()), None, None).unwrap();
        assert_eq!(
            generator
                .spawn_with_data(WorldBounds::Infinite, Some(next.path()), None, None)
                .y,
            112
        );
    }
    #[test]
    fn a_kept_spawn_follows_the_terrain_the_seed_and_the_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let terrain = |top: i32| {
            let settings = json!({
                "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},"sea_level":63,
                "noise_router":{"final_density":{"type":"minecraft:y_clamped_gradient",
                    "from_y":0,"to_y":top,"from_value":1,"to_value":-1}}
            });
            fs::create_dir_all(root.join("noise_settings")).unwrap();
            fs::write(
                root.join("noise_settings/overworld.json"),
                settings.to_string(),
            )
            .unwrap();
        };
        let folder = root.join("cache");
        // What a server start does: a cache of its own, written once it is ready.
        let start = |seed, bounds| {
            let cache = Cache::new(&folder);
            let spawn = WorldGenerator::RuntimeOverworld { seed }.spawn_with_data(
                bounds,
                Some(root),
                None,
                Some(&cache),
            );
            cache.write().unwrap();
            (spawn, fs::read(folder.join("spawn")).unwrap())
        };
        let far = WorldBounds::Rect {
            min_x: 4,
            max_x: 6,
            min_z: 4,
            max_z: 6,
        };
        terrain(160);
        let (first, kept) = start(5, WorldBounds::Infinite);
        assert_eq!(first.y, 80);
        assert_eq!(start(5, WorldBounds::Infinite), (first, kept.clone()));
        assert_ne!(start(6, WorldBounds::Infinite).1, kept, "another seed");
        assert_eq!(start(5, far).0.x, 64, "other bounds");
        assert_eq!(start(5, WorldBounds::Infinite), (first, kept));
        terrain(224);
        assert_eq!(start(5, WorldBounds::Infinite).0.y, 112, "other terrain");
        fs::write(folder.join("spawn"), "damaged").unwrap();
        assert_eq!(start(5, WorldBounds::Infinite).0.y, 112);
    }
}
