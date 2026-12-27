//! World module - chunk storage, generation, and ECS integration.

pub mod bedrock_random;
pub mod block_entity;
pub mod chunk;
pub mod clock;
pub mod ecs;
pub mod generator;
pub mod inhabitants;
#[cfg(feature = "java-data")]
pub(crate) mod java_states;
pub mod known_structures;
pub mod level_data;
pub mod light;
pub mod made_by;
pub(crate) mod poplar;
pub mod regional_difficulty;
pub mod rules;
pub mod scoreboard;
pub mod search;
pub mod weather;

pub use chunk::{Chunk, HeightMapType, request_mode};
pub use ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkState};
#[cfg(feature = "java-data")]
pub use generator::JavaGenerator;

use crate::dimension::{Dimension, NETHER_SCALE};
use serde::{Deserialize, Serialize};
#[cfg(feature = "java-data")]
use unastar_noise::structures::template_data::TEMPLATES_EMBEDDED;

/// Chunk coordinate key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }
}

/// World boundary policy in chunk coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorldBounds {
    /// Infinite world (no bounds checks).
    #[serde(deserialize_with = "crate::config::deserialize_empty_variant")]
    Infinite,
    /// A finite square around (0, 0), inclusive.
    Radius { radius_chunks: u32 },
    /// A finite rectangle, inclusive.
    Rect {
        min_x: i32,
        max_x: i32,
        min_z: i32,
        max_z: i32,
    },
}

impl WorldBounds {
    /// Returns `true` if the chunk position is inside the configured bounds.
    ///
    /// Bounds are applied to *terrain generation* (non-air). Chunks outside bounds still exist,
    /// but are generated as all-air so the client can mesh neighbouring chunks correctly.
    pub fn contains(&self, pos: ChunkPos) -> bool {
        match *self {
            Self::Infinite => true,
            Self::Radius { radius_chunks } => {
                pos.x.unsigned_abs() <= radius_chunks && pos.z.unsigned_abs() <= radius_chunks
            }
            Self::Rect {
                min_x,
                max_x,
                min_z,
                max_z,
            } => (min_x..=max_x).contains(&pos.x) && (min_z..=max_z).contains(&pos.z),
        }
    }

    /// The chunk inside the bounds nearest to `pos` (`pos` itself when inside).
    /// Needs non-empty bounds, which config validation guarantees.
    pub fn clamp(&self, pos: ChunkPos) -> ChunkPos {
        match *self {
            Self::Infinite => pos,
            Self::Radius { radius_chunks } => {
                let r = i32::try_from(radius_chunks).unwrap_or(i32::MAX);
                ChunkPos::new(pos.x.clamp(-r, r), pos.z.clamp(-r, r))
            }
            Self::Rect {
                min_x,
                max_x,
                min_z,
                max_z,
            } => ChunkPos::new(pos.x.clamp(min_x, max_x), pos.z.clamp(min_z, max_z)),
        }
    }

    /// The bounds of a dimension where a block is `scale` blocks of this one,
    /// rounded outwards: every place inside has its counterpart inside.
    pub fn shrunk(&self, scale: i32) -> Self {
        // Rounded down, and up.
        let floor = |chunk: i32| chunk.div_euclid(scale);
        let ceil = |chunk: i32| chunk.div_euclid(scale) + i32::from(chunk.rem_euclid(scale) != 0);
        match *self {
            Self::Infinite => Self::Infinite,
            Self::Radius { radius_chunks } => Self::Radius {
                radius_chunks: radius_chunks.div_ceil(scale.unsigned_abs()),
            },
            Self::Rect {
                min_x,
                max_x,
                min_z,
                max_z,
            } => Self::Rect {
                min_x: floor(min_x),
                max_x: ceil(max_x),
                min_z: floor(min_z),
                max_z: ceil(max_z),
            },
        }
    }

    /// Whether a rectangle has no chunk at all.
    pub fn is_empty(&self) -> bool {
        matches!(*self, Self::Rect { min_x, max_x, min_z, max_z }
            if min_x > max_x || min_z > max_z)
    }

    /// Whether a position in block coordinates lies in a chunk inside the bounds.
    pub fn contains_block(&self, x: f32, z: f32) -> bool {
        self.contains(ChunkPos::new(
            (x.floor() as i32) >> 4,
            (z.floor() as i32) >> 4,
        ))
    }
}

/// World generator for chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorldGenerator {
    /// The flat world of BDS: 1 bedrock, 2 dirt, 1 grass from Y=-64, so one stands
    /// at -60.
    #[serde(deserialize_with = "crate::config::deserialize_empty_variant")]
    SuperFlat,
    /// The first version of it, from Y=0. No config names it: a world made with it
    /// keeps it ([`made_by`]).
    #[serde(skip)]
    RaisedFlat,
    /// A 3x3 (or larger) stone platform in an otherwise-void world.
    VoidSpawnPlatform { platform_radius_chunks: u32 },
    /// Java-style terrain (Java Edition 1.21.11 parity target).
    Java {
        #[serde(default = "default_seed")]
        seed: i64,
    },
    /// Base terrain from a local Java registry, independent of the AOT world format.
    RuntimeOverworld {
        #[serde(default = "default_seed")]
        seed: i64,
    },
    /// Bedrock-style worldgen from an installation directory or server ZIP.
    Bedrock {
        #[serde(default = "default_seed")]
        seed: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bds_dir: Option<generator::bedrock::BdsSource>,
        /// Not in the config: the world says which version it began with
        /// ([`made_by`]).
        #[serde(skip, default = "made_by::newest_bedrock")]
        version: u32,
    },
}

/// The seed of a world whose config names none: that of the Java reference
/// fixtures.
const fn default_seed() -> i64 {
    12345
}

impl WorldGenerator {
    /// The Bedrock-style generator as it is now.
    pub const fn bedrock(seed: i64) -> Self {
        Self::Bedrock {
            seed,
            version: made_by::BEDROCK_VERSION,
            bds_dir: None,
        }
    }

    /// A baked build uses runtime data only when TOML explicitly selects it.
    fn bds_source(
        self,
        baked: bool,
        env: Option<generator::bedrock::BdsSource>,
    ) -> Option<generator::bedrock::BdsSource> {
        let Self::Bedrock { bds_dir, .. } = self else {
            return None;
        };
        bds_dir.or(if baked { None } else { env })
    }

    /// Check assets while configuration errors can still be reported at startup.
    pub(crate) fn validate_bedrock(
        self,
        env: Option<generator::bedrock::BdsSource>,
    ) -> Result<(), String> {
        match self.bds_source(cfg!(feature = "bedrock-worldgen"), env) {
            Some(source) => source.check_path(),
            None if matches!(self, Self::Bedrock { .. }) && !cfg!(feature = "bedrock-worldgen") => {
                Err(BEDROCK_BUILD_REQUIREMENT.to_owned())
            }
            None => Ok(()),
        }
    }

    /// Select the pack source consistently for generation and spawn caching.
    fn runtime_source(self) -> Option<generator::bedrock::BdsSource> {
        self.bds_source(
            cfg!(feature = "bedrock-worldgen"),
            generator::bedrock::BdsSource::environment(),
        )
    }

    /// Only the Overworld can use a runtime Java density field.
    fn runtime_in(
        self,
        dimension: generator::JavaDimension,
        dir: Option<&std::path::Path>,
        jar: Option<&std::path::Path>,
    ) -> Result<Option<std::sync::Arc<dyn generator::Generator>>, String> {
        let Self::Bedrock { seed, version, .. } = self else {
            return Ok(None);
        };
        let Some(source) = self.runtime_source() else {
            return Ok(None);
        };
        let mut generator =
            generator::bedrock::RuntimeBedrock::new(source, seed, dimension, version)?;
        if dimension == generator::JavaDimension::Overworld {
            if let Some(terrain) = generator::RuntimeOverworld::optional(seed, dir, jar, None)? {
                generator = generator.with_terrain(terrain);
            } else {
                tracing::info!("No Java worldgen inputs configured. Using standalone BDS terrain.");
            }
        }
        Ok(Some(std::sync::Arc::new(generator)))
    }

    /// Build with environment inputs for runtime terrain.
    pub fn build(&self) -> std::sync::Arc<dyn generator::Generator> {
        self.build_with_data(None, None)
            .expect("cannot build world generator")
    }

    /// Build with the configured Java input paths, validating runtime tables first.
    pub fn build_with_data(
        &self,
        dir: Option<&std::path::Path>,
        jar: Option<&std::path::Path>,
    ) -> Result<std::sync::Arc<dyn generator::Generator>, String> {
        Ok(match *self {
            Self::SuperFlat => std::sync::Arc::new(generator::FlatGenerator::BDS),
            Self::RaisedFlat => std::sync::Arc::new(generator::FlatGenerator::RAISED),
            Self::VoidSpawnPlatform {
                platform_radius_chunks,
            } => std::sync::Arc::new(generator::VoidGenerator {
                platform_radius_chunks,
            }),
            #[cfg(feature = "java-data")]
            Self::Java { seed } => std::sync::Arc::new(generator::JavaGenerator::new(seed)),
            #[cfg(not(feature = "java-data"))]
            Self::Java { .. } => {
                return Err(crate::config::java_build_requirement("world.generator"));
            }
            Self::RuntimeOverworld { seed } => {
                generator::RuntimeOverworld::prepare(seed, dir, jar, None)?
            }
            Self::Bedrock { seed, version, .. } => {
                if let Some(runtime) =
                    self.runtime_in(generator::JavaDimension::Overworld, dir, jar)?
                {
                    return Ok(runtime);
                }
                #[cfg(feature = "bedrock-worldgen")]
                {
                    std::sync::Arc::new(generator::bedrock::BedrockGenerator::of_version(
                        seed, version,
                    ))
                }
                #[cfg(not(feature = "bedrock-worldgen"))]
                {
                    let _ = (seed, version);
                    return Err(BEDROCK_BUILD_REQUIREMENT.to_owned());
                }
            }
        })
    }

    const FLAT_SECONDARY: Self = Self::Java { seed: 0 };

    /// A new flat world uses Java seed 0 for secondary dimensions when available.
    /// Saved worlds keep their recorded generators.
    pub fn of_the_others(self) -> Self {
        match self {
            Self::SuperFlat | Self::RaisedFlat if cfg!(feature = "java-data") => {
                Self::FLAT_SECONDARY
            }
            Self::SuperFlat | Self::RaisedFlat | Self::RuntimeOverworld { .. } => Self::RaisedFlat,
            Self::VoidSpawnPlatform { .. } | Self::Java { .. } | Self::Bedrock { .. } => self,
        }
    }

    /// Instantiate the generator for the Nether or the End beside an
    /// Overworld. Without the structure templates, which come from the Java
    /// server jar, their terrain has no structures. A flat one lies on the
    /// lowest blocks of these two, at 0.
    pub fn build_in(&self, _dimension: Dimension) -> std::sync::Arc<dyn generator::Generator> {
        if let Some(runtime) = self
            .runtime_in(_dimension.into(), None, None)
            .expect("BDS assets validated at startup")
        {
            return runtime;
        }
        #[cfg(feature = "bedrock-worldgen")]
        if let Self::Bedrock { seed, .. } = *self {
            return generator::bedrock::for_dimension(seed, _dimension.into());
        }
        if *self == Self::SuperFlat {
            return Self::RaisedFlat.build();
        }
        #[cfg(feature = "java-data")]
        if let Self::Java { seed } = *self {
            let options = generator::JavaGenerationOptions {
                dimension: _dimension.into(),
                generate_structures: TEMPLATES_EMBEDDED,
                ..Default::default()
            };
            return std::sync::Arc::new(generator::JavaGenerator::with_options(seed, options));
        }
        self.build()
    }

    /// Whether generation is expensive enough to run on the generation pool instead of
    /// inline on the ECS thread.
    pub fn uses_generation_pool(&self) -> bool {
        match self {
            Self::SuperFlat | Self::RaisedFlat | Self::VoidSpawnPlatform { .. } => false,
            Self::Java { .. } | Self::Bedrock { .. } | Self::RuntimeOverworld { .. } => true,
        }
    }

    /// Where one stands in a flat world, in every column; `None` in the others.
    pub fn flat_surface(&self) -> Option<i32> {
        match self {
            Self::SuperFlat => Some(generator::FlatGenerator::BDS.surface_y()),
            Self::RaisedFlat => Some(generator::FlatGenerator::RAISED.surface_y()),
            Self::VoidSpawnPlatform { .. }
            | Self::Java { .. }
            | Self::Bedrock { .. }
            | Self::RuntimeOverworld { .. } => None,
        }
    }

    /// Everything the spawn follows from: this program, which holds the generators and the
    /// registries, its configuration and the contents of the local inputs.
    fn spawn_key(
        &self,
        bounds: WorldBounds,
        terrain: &Option<std::sync::Arc<generator::RuntimeOverworld>>,
    ) -> Option<unastar_packs::cache::Key> {
        let mut key = unastar_packs::cache::Key::new("spawn 2")
            .with_program()
            .ok()?
            .with(serde_json::to_vec(&(self, bounds)).ok()?);
        if let Some(terrain) = terrain {
            key = key.with(terrain.inputs());
        }
        // Every field by name: what the config leaves out of its text has to be added here.
        if let Self::Bedrock {
            seed: _,
            bds_dir,
            version,
        } = self
        {
            key = key.with(version.to_le_bytes());
            if let Some(packs) = bds_dir {
                key = key.with(packs.digest()?);
            }
        }
        Some(key)
    }

    /// Spawn within `bounds`, treating outside chunks as air.
    /// Runtime terrain caches the point only for the lifetime of its tables.
    pub fn spawn(&self, bounds: WorldBounds) -> generator::SpawnPoint {
        self.spawn_with_data(bounds, None, None, None)
    }

    /// Search the same terrain that the server validated at startup, unless `cache` has the spawn
    /// this program found in it before.
    pub(crate) fn spawn_with_data(
        &self,
        bounds: WorldBounds,
        dir: Option<&std::path::Path>,
        jar: Option<&std::path::Path>,
        cache: Option<&unastar_packs::cache::Cache>,
    ) -> generator::SpawnPoint {
        use std::collections::HashMap;
        use std::sync::{Arc, LazyLock, Mutex, OnceLock};
        type Key = (WorldGenerator, WorldBounds);
        type Spawns = Mutex<HashMap<Key, Arc<OnceLock<generator::SpawnPoint>>>>;
        static SPAWNS: LazyLock<Spawns> = LazyLock::new(Default::default);
        let mut key = *self;
        let terrain = match &mut key {
            Self::RuntimeOverworld { seed } => {
                generator::RuntimeOverworld::prepare(*seed, dir, jar, cache).map(Some)
            }
            Self::Bedrock { seed, bds_dir, .. } => {
                *bds_dir = self.runtime_source();
                if bds_dir.is_some() {
                    generator::RuntimeOverworld::optional(*seed, dir, jar, cache)
                } else {
                    Ok(None)
                }
            }
            _ => Ok(None),
        }
        .expect("runtime Overworld validated at startup");
        let find = || {
            let generator = key
                .build_with_data(dir, jar)
                .expect("generator validated at startup");
            let search =
                || generator::ChunkPipeline::new(generator.clone()).find_spawn_within(bounds);
            let kept = cache.and_then(|cache| Some((cache, key.spawn_key(bounds, &terrain)?)));
            match kept {
                Some((cache, key)) => generator::SpawnPoint::kept(cache, &key, search),
                None => search(),
            }
        };
        if let Some(terrain) = &terrain {
            return terrain.spawn(key, bounds, find);
        }
        let cell = SPAWNS
            .lock()
            .expect("spawn cache lock poisoned")
            .entry((key, bounds))
            .or_default()
            .clone();
        *cell.get_or_init(find)
    }
}

pub(crate) const BEDROCK_BUILD_REQUIREMENT: &str = "set world.generator.bds_dir or UNASTAR_BDS_DIR to a local BDS directory or ZIP, or build with --features bedrock-worldgen";

/// Storage provider for world persistence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StorageProvider {
    /// LevelDB - standard Bedrock-compatible storage (default).
    #[default]
    LevelDb,
    /// BlazeDB - high-performance with spatial indexing.
    BlazeDb,
}

/// The settings of the Nether or the End beside an Overworld.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OtherDimensionConfig {
    /// Without it nothing leads there.
    pub enabled: bool,
    /// Default: the one that belongs to `world.generator`
    /// ([`WorldGenerator::of_the_others`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator: Option<WorldGenerator>,
    /// Default: `world.bounds` for the End, and an eighth of them for the
    /// Nether.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<WorldBounds>,
}

impl Default for OtherDimensionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            generator: None,
            bounds: None,
        }
    }
}

/// World configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorldConfig {
    /// 0 runs the Overworld with the Nether and the End; 1 or 2 only that
    /// dimension.
    pub dimension: i32,
    pub bounds: WorldBounds,
    pub generator: WorldGenerator,
    /// Storage provider (leveldb or blazedb).
    pub storage_provider: StorageProvider,
    /// BlazeDB cache capacity in chunks (default: 4096).
    pub blazedb_cache_chunks: usize,
    /// Chunk generation worker threads; 0 picks all available cores but one (at least 1,
    /// at most 32).
    pub generation_threads: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nether: Option<OtherDimensionConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub the_end: Option<OtherDimensionConfig>,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            dimension: 0,
            bounds: WorldBounds::Infinite,
            generator: WorldGenerator::SuperFlat,
            storage_provider: StorageProvider::LevelDb,
            blazedb_cache_chunks: 4096,
            generation_threads: 0,
            nether: None,
            the_end: None,
        }
    }
}

impl WorldConfig {
    /// A Nether or End running alone must not pick up Overworld density inputs.
    pub(crate) fn standalone_bedrock(
        &self,
    ) -> Result<Option<std::sync::Arc<dyn generator::Generator>>, String> {
        if self.dimension == 0 || !matches!(self.generator, WorldGenerator::Bedrock { .. }) {
            return Ok(None);
        }
        let dimension = Dimension::try_from(self.dimension).map_err(|e| e.to_string())?;
        self.generator.runtime_in(dimension.into(), None, None)
    }

    /// The dimensions a server of this config runs, its home first: the
    /// Overworld and the others that are switched on, or only the one it names.
    pub fn runs(&self) -> Vec<Dimension> {
        let home = Dimension::try_from(self.dimension)
            .expect("`world.dimension` is checked when the config is loaded");
        if home != Dimension::Overworld {
            return vec![home];
        }
        let enabled = |dimension: &Dimension| self.beside(*dimension).is_some();
        Dimension::ALL.into_iter().filter(enabled).collect()
    }

    /// Default settings with a void world and a stone platform of `platform_radius_chunks`
    /// around the origin: generated inline, no generation pool or tokio runtime needed.
    pub fn void_spawn_platform(platform_radius_chunks: u32) -> Self {
        Self {
            generator: WorldGenerator::VoidSpawnPlatform {
                platform_radius_chunks,
            },
            ..Self::default()
        }
    }

    /// The config of `dimension` beside the Overworld this one is of; `None`
    /// when it is switched off.
    pub fn beside(&self, dimension: Dimension) -> Option<Self> {
        let own = match dimension {
            Dimension::Overworld => return Some(*self),
            Dimension::Nether => self.nether,
            Dimension::TheEnd => self.the_end,
        }
        .unwrap_or_default();
        let bounds = match dimension {
            Dimension::Nether => self.bounds.shrunk(NETHER_SCALE),
            _ => self.bounds,
        };
        own.enabled.then(|| Self {
            dimension: dimension.wire(),
            generator: own
                .generator
                .unwrap_or_else(|| self.generator.of_the_others()),
            bounds: own.bounds.unwrap_or(bounds),
            ..*self
        })
    }
}
