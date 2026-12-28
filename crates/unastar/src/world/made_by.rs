//! Which generator makes each dimension of a world, and which version of it.
//!
//! A generator changes: the Bedrock-style one once seeded its random otherwise, and
//! had no Nether and no End. A world goes on with what it began with, or its new
//! chunks would not fit the old ones. So it keeps a record of ours beside its level
//! data (`unastar_generators`), which BDS does not know and leaves alone:
//!
//! | Field | Holds |
//! |---|---|
//! | `Overworld`, `Nether`, `TheEnd` | `Generator` (`java`, `runtime_overworld`, `bedrock`, `bedrock_runtime`, `bedrock_runtime_overworld`, `flat`), `Version`, `Seed`; none for a platform in the void |
//! | `NetherAlone`, `TheEndAlone` | the same for a server that runs only that dimension (`world.dimension` 1 or 2). Runtime BDS uses `bedrock_runtime_dimension` here |
//!
//! It is written before the world's first chunk. A world without it is
//!
//! - an **old flat world of ours** when its saved chunks have the raised floor of
//!   version 1 ([`floor_of`]), even if BDS saved it later;
//! - **BDS's** when it has a record BDS puts into every world. Non-flat BDS worlds
//!   require `bedrock-worldgen` and use the seed in `level.dat`;
//! - **new** when it has no BDS marker, `level.dat` or saved chunks;
//! - **from before the record** otherwise. A flat floor or flat `level.dat` identifies
//!   a flat world. Legacy Java terrain needs its saved seed. An explicit Bedrock
//!   generator keeps version 1 with the Java-style Nether and End.
//!
//! The same goes for a field the record lacks: a dimension the world was not yet run
//! with.
//!
//! The record counts before the config. Why: decision 0154.

use std::{path::Path, sync::Arc};
use tracing::{info, warn};
use unastar_packs::cache::Cache;

use super::chunk::blocks;
use super::generator::RuntimeOverworld;
use super::generator::bedrock::BdsSource;
use super::level_data::LevelDataError;
use super::{Chunk, OtherDimensionConfig, WorldBounds, WorldConfig, WorldGenerator};
use crate::config::{UnastarConfig, java_build_requirement};
use crate::dimension::Dimension;
use crate::storage::WorldProvider;
use crate::storage::level::dat::LevelDat;
use crate::storage::level::nbt::{Compound, CompoundExt, Tag, read_record, write_record};
use crate::storage::level::records::{GENERATORS_KEY, RecordError};
use crate::storage::level::{LevelFiles, LevelRecordStore};

/// Goes up when the output of the Bedrock-style generators changes on purpose. 2:
/// BDS's random starts from the low half of the world seed, not from both. 3: the
/// Overworld's biomes, caves and ravines are BDS's block for block.
pub const BEDROCK_VERSION: u32 = 3;
/// The same for the Java-style ones.
pub const JAVA_VERSION: u32 = 1;
/// The same for the flat one. 2: it lies where BDS's does, with the grass at y -61;
/// before, it was at y 3. A Nether or an End that runs alone stays with version 1.
const FLAT_VERSION: u32 = 2;
/// Runtime base terrain is its own saved generator, independent of Java decoration.
const RUNTIME_VERSION: u32 = 1;
/// How many saved chunks are looked at for a flat floor, should the first not tell.
const MOST_CHUNKS: usize = 64;
/// `Generator` in the level.dat of a flat world, and of one in the void of ours.
const FLAT_OF_BDS: i32 = 2;

pub(super) const fn newest_bedrock() -> u32 {
    BEDROCK_VERSION
}

/// The fields a server of this config needs, each with the dimension whose place in
/// the config it is about: one that runs alone has `world.generator`.
fn fields(world: &WorldConfig) -> &'static [(&'static str, Dimension)] {
    match world.dimension {
        1 => &[("NetherAlone", Dimension::Overworld)],
        2 => &[("TheEndAlone", Dimension::Overworld)],
        _ => &[
            ("Overworld", Dimension::Overworld),
            ("Nether", Dimension::Nether),
            ("TheEnd", Dimension::TheEnd),
        ],
    }
}

/// What a build can make.
#[derive(Debug, Clone, Copy)]
struct Build<'a> {
    /// The structure templates of the Java-style generators.
    java_templates: bool,
    bedrock: bool,
    java_data_dir: Option<&'a Path>,
    java_server_jar: Option<&'a Path>,
    bds_env: Option<BdsSource>,
    cache: Option<&'a Cache>,
}

impl Build<'_> {
    /// Only the Overworld can switch density providers in a new world.
    fn uses_java_terrain(self, field: &str) -> bool {
        field == "Overworld" && (self.java_data_dir.is_some() || self.java_server_jar.is_some())
    }

    fn source(self, generator: WorldGenerator) -> Option<BdsSource> {
        generator.bds_source(self.bedrock, self.bds_env)
    }

    fn terrain(self, seed: i64) -> Result<Arc<RuntimeOverworld>, String> {
        let (dir, jar) = (self.java_data_dir, self.java_server_jar);
        RuntimeOverworld::prepare(seed, dir, jar, self.cache)
    }
}

const THIS_BUILD: Build<'static> = Build {
    java_templates: cfg!(feature = "java-worldgen"),
    bedrock: cfg!(feature = "bedrock-worldgen"),
    bds_env: None,
    java_data_dir: None,
    java_server_jar: None,
    cache: None,
};

fn configured(world: &WorldConfig, dimension: Dimension) -> Option<WorldGenerator> {
    match dimension {
        Dimension::Overworld => Some(world.generator),
        Dimension::Nether => world.nether?.generator,
        Dimension::TheEnd => world.the_end?.generator,
    }
}

fn of_config(world: &WorldConfig, dimension: Dimension) -> WorldGenerator {
    configured(world, dimension).unwrap_or_else(|| world.generator.of_the_others())
}

fn set(world: &mut WorldConfig, dimension: Dimension, generator: WorldGenerator) {
    let own = match dimension {
        Dimension::Overworld => {
            world.generator = generator;
            return;
        }
        Dimension::Nether => &mut world.nether,
        Dimension::TheEnd => &mut world.the_end,
    };
    own.get_or_insert_with(OtherDimensionConfig::default)
        .generator = Some(generator);
}

fn entry(build: Build<'_>, field: &str, generator: WorldGenerator) -> Option<Tag> {
    let (name, version, seed) = match generator {
        WorldGenerator::VoidSpawnPlatform { .. } => return None,
        WorldGenerator::SuperFlat => ("flat", FLAT_VERSION, 0),
        WorldGenerator::RaisedFlat => ("flat", 1, 0),
        WorldGenerator::Java { seed } => ("java", JAVA_VERSION, seed),
        WorldGenerator::RuntimeOverworld { seed } => ("runtime_overworld", RUNTIME_VERSION, seed),
        WorldGenerator::Bedrock { seed, version, .. } => {
            let name = if build.source(generator).is_some() {
                if matches!(field, "NetherAlone" | "TheEndAlone") {
                    "bedrock_runtime_dimension"
                } else if build.uses_java_terrain(field) {
                    "bedrock_runtime_overworld"
                } else {
                    "bedrock_runtime"
                }
            } else {
                "bedrock"
            };
            (name, version, seed)
        }
    };
    let fields = [
        ("Generator", Tag::String(name.into())),
        ("Version", Tag::Int(version as i32)),
        ("Seed", Tag::Long(seed)),
    ];
    Some(Tag::Compound(
        fields.map(|(name, tag)| (name.to_owned(), tag)).into(),
    ))
}

fn generator(
    build: Build<'_>,
    field: &str,
    entry: &Compound,
    asked: WorldGenerator,
) -> Result<WorldGenerator, RecordError> {
    let (name, seed) = (entry.string("Generator")?, entry.long("Seed")?);
    let version = entry.int("Version")?;
    let (newest, generator) = match name {
        "flat" if version == 1 => (FLAT_VERSION, WorldGenerator::RaisedFlat),
        "flat" => (FLAT_VERSION, WorldGenerator::SuperFlat),
        "java" => (JAVA_VERSION, WorldGenerator::Java { seed }),
        "runtime_overworld" => (RUNTIME_VERSION, WorldGenerator::RuntimeOverworld { seed }),
        "bedrock"
        | "bedrock_runtime"
        | "bedrock_runtime_overworld"
        | "bedrock_runtime_dimension" => {
            let bds_dir = if name != "bedrock" {
                if matches!(field, "NetherAlone" | "TheEndAlone")
                    != (name == "bedrock_runtime_dimension")
                {
                    return Err(RecordError::Invalid(format!(
                        "{field}: cannot switch between legacy Overworld terrain and dimension-specific terrain. Use the original build or create a new world"
                    )));
                }
                let java = name == "bedrock_runtime_overworld";
                if java != build.uses_java_terrain(field) {
                    let reason = if java {
                        "this world needs its original java_data_dir or java_server_jar"
                    } else {
                        "this world uses standalone BDS terrain. Remove the Java worldgen inputs"
                    };
                    return Err(RecordError::Invalid(reason.into()));
                }
                Some(
                    build.source(asked).or(build.bds_env).ok_or_else(|| {
                        RecordError::Invalid(super::BEDROCK_BUILD_REQUIREMENT.into())
                    })?,
                )
            } else {
                if build.source(asked).is_some() || !build.bedrock {
                    return Err(RecordError::Invalid(
                        "this world needs its original baked bedrock-worldgen generator".into(),
                    ));
                }
                None
            };
            (
                BEDROCK_VERSION,
                WorldGenerator::Bedrock {
                    seed,
                    version: version as u32,
                    bds_dir,
                },
            )
        }
        _ => return Err(RecordError::Invalid(format!("no generator {name:?}"))),
    };
    if !(1..=newest as i32).contains(&version) {
        return Err(RecordError::Invalid(format!(
            "version {version} of the generator {name:?} is not known here, only 1 to {newest}"
        )));
    }
    Ok(generator)
}

/// Puts the generators the record has into `world`, and says which are missing.
fn apply(
    build: Build<'_>,
    world: &mut WorldConfig,
    record: &Compound,
) -> Result<Vec<(&'static str, Dimension)>, RecordError> {
    let asked = fields(world).iter();
    let asked: Vec<_> = asked
        .map(|&(field, dimension)| (field, dimension, of_config(world, dimension)))
        .collect();
    let mut missing = Vec::new();
    for (field, dimension, asked) in asked {
        if matches!(asked, WorldGenerator::VoidSpawnPlatform { .. }) {
            continue;
        }
        if !record.contains_key(field) {
            missing.push((field, dimension));
            continue;
        }
        let made = generator(build, field, record.compound(field)?, asked)?;
        if made != asked {
            warn!(
                field,
                ?made,
                ?asked,
                "The world keeps the generator it was made with; a new world gets the config's"
            );
        }
        set(world, dimension, made);
    }
    Ok(missing)
}

/// Fill only dimensions without an explicit generator.
fn default_others(world: &mut WorldConfig, generator: WorldGenerator) {
    for dimension in [Dimension::Nether, Dimension::TheEnd] {
        if configured(world, dimension).is_none() {
            set(world, dimension, generator);
        }
    }
}

/// A legacy flat world used Java seed 0 for both secondary dimensions.
fn old_flat(world: &mut WorldConfig, flat: WorldGenerator) {
    world.generator = flat;
    default_others(world, WorldGenerator::FLAT_SECONDARY);
}

/// Restore pre-record terrain when no saved chunk identified a flat floor.
fn as_before(
    world: &mut WorldConfig,
    dat: &LevelDat,
    flat: bool,
    restore: bool,
) -> Result<(), LevelDataError> {
    match world.generator {
        _ if restore && flat => {
            old_flat(world, WorldGenerator::RaisedFlat);
        }
        _ if restore => {
            if dat.int("Generator")? != Some(1) {
                return Err(LevelDataError::Invalid(
                    "missing or unknown Generator in level.dat. Configure the original generator and seed".into(),
                ));
            }
            let seed = dat.long("RandomSeed")?.ok_or_else(|| {
                LevelDataError::Invalid(
                    "cannot restore legacy terrain without RandomSeed in level.dat".into(),
                )
            })?;
            world.generator = WorldGenerator::Java { seed };
        }
        WorldGenerator::Bedrock { seed, .. } => {
            world.generator = WorldGenerator::Bedrock {
                seed,
                version: 1,
                bds_dir: None,
            };
            for dimension in [Dimension::Nether, Dimension::TheEnd] {
                if matches!(of_config(world, dimension), WorldGenerator::Bedrock { .. }) {
                    set(world, dimension, WorldGenerator::Java { seed });
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Even a flat BDS world has ordinary Bedrock terrain in its Nether and End.
fn as_bds(world: &mut WorldConfig, dat: &LevelDat, flat: bool) -> Result<(), LevelDataError> {
    if matches!(world.generator, WorldGenerator::VoidSpawnPlatform { .. }) {
        return Ok(());
    }
    let bedrock = WorldGenerator::bedrock(dat.long("RandomSeed")?.unwrap_or(0));
    default_others(world, bedrock);
    world.generator = if flat {
        WorldGenerator::SuperFlat
    } else {
        bedrock
    };
    Ok(())
}

/// Any surviving dimension rules out a fresh world, even outside the configured bounds.
async fn has_saved_chunks(chunks: &dyn WorldProvider) -> Result<bool, LevelDataError> {
    for dimension in Dimension::ALL {
        let places = chunks
            .some_columns(dimension.wire(), WorldBounds::Infinite, 1)
            .await?;
        if !places.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Without level data, distinguish an empty dimension from unrecognized saved terrain.
async fn floor_of(
    chunks: &dyn WorldProvider,
    dimension: i32,
    require_flat: bool,
) -> Result<Option<WorldGenerator>, LevelDataError> {
    // New bounds must not hide the only evidence of saved terrain.
    let places = chunks
        .some_columns(dimension, WorldBounds::Infinite, MOST_CHUNKS)
        .await?;
    if places.is_empty() {
        return Ok(None);
    }
    for pos in places {
        match chunks.load_column(pos, dimension).await {
            Ok(Some(column)) => {
                if let Some(made) = flat_floor(&column.chunk) {
                    return Ok(Some(made));
                }
            }
            Ok(None) => {}
            Err(error) => warn!(?pos, %error, "A saved chunk cannot be read"),
        }
    }
    if require_flat {
        return Err(LevelDataError::Invalid(format!(
            "saved chunks in dimension {dimension} have no recognizable flat floor and level.dat is missing. Restore level.dat or configure the original generator and seed"
        )));
    }
    Ok(None)
}

/// The flat generator whose floor `chunk` has: bedrock with dirt on it, in most columns.
/// The terrain of other worlds has bedrock at y -64 too, and at 0 before 1.18, but
/// something else on it.
fn flat_floor(chunk: &Chunk) -> Option<WorldGenerator> {
    let layer_of = |block: u32, y: i16| {
        let columns = (0..16u8).flat_map(|x| (0..16u8).map(move |z| (x, z)));
        columns
            .filter(|&(x, z)| chunk.get_block(x, y, z) == block)
            .count()
            > 128
    };
    let floor_at = |y| layer_of(*blocks::BEDROCK, y) && layer_of(*blocks::DIRT, y + 1);
    if floor_at(Chunk::STORAGE.start as i16) {
        Some(WorldGenerator::SuperFlat)
    } else {
        floor_at(0).then_some(WorldGenerator::RaisedFlat)
    }
}

/// Resolve and record generators using environment inputs for runtime terrain.
/// This validates then releases the tables. Use [`settle_server`] to retain configured inputs.
pub async fn settle(
    world: &mut WorldConfig,
    files: &LevelFiles,
    records: &dyn LevelRecordStore,
    chunks: &dyn WorldProvider,
) -> Result<(), LevelDataError> {
    let (dir, jar) = unastar_noise::runtime::resolve_inputs(None, None);
    let build = Build {
        bds_env: BdsSource::environment(),
        java_data_dir: dir.as_deref(),
        java_server_jar: jar.as_deref(),
        ..THIS_BUILD
    };
    settle_in(build, world, files, records, chunks).await?;
    Ok(())
}

/// Resolves the saved generator and holds its tables until the server builds its pipeline.
pub async fn settle_server(
    config: &mut UnastarConfig,
    files: &LevelFiles,
    records: &dyn LevelRecordStore,
    chunks: &dyn WorldProvider,
    cache: Option<&Cache>,
) -> Result<Option<Arc<RuntimeOverworld>>, LevelDataError> {
    let (dir, jar) = unastar_noise::runtime::resolve_inputs(
        config.java_data_dir.as_deref(),
        config.java_server_jar.as_deref(),
    );
    let build = Build {
        bds_env: BdsSource::environment(),
        java_data_dir: dir.as_deref(),
        java_server_jar: jar.as_deref(),
        cache,
        ..THIS_BUILD
    };
    settle_in(build, &mut config.world, files, records, chunks).await
}

async fn settle_in(
    build: Build<'_>,
    world: &mut WorldConfig,
    files: &LevelFiles,
    records: &dyn LevelRecordStore,
    chunks: &dyn WorldProvider,
) -> Result<Option<Arc<RuntimeOverworld>>, LevelDataError> {
    let unreadable = |error| LevelDataError::Record {
        key: String::from_utf8_lossy(GENERATORS_KEY).into_owned(),
        error,
    };
    let stored = records.load_level_records().await?;
    let stored = stored.iter().find(|(key, _)| key == GENERATORS_KEY);
    let mut record = match stored {
        Some((_, record)) => read_record(record).map_err(|error| unreadable(error.into()))?,
        None => Compound::new(),
    };
    let missing = apply(build, world, &record).map_err(unreadable)?;
    if missing.is_empty() {
        return can_be_built(build, world);
    }
    let mut chosen = *world;
    let dat = files.read()?;
    let called_flat = match &dat {
        Some(dat) => dat.int("Generator")? == Some(FLAT_OF_BDS),
        None => false,
    };
    let unsaid = missing.iter().any(|(_, of)| *of == Dimension::Overworld);
    // Runtime terrain never predated the generator record.
    let unrecorded_runtime =
        unsaid && matches!(chosen.generator, WorldGenerator::RuntimeOverworld { .. });
    let restore = unrecorded_runtime
        || matches!(
            chosen.generator,
            WorldGenerator::SuperFlat | WorldGenerator::RaisedFlat
        );
    let floor = if unsaid && (called_flat || dat.is_none() || restore) {
        floor_of(chunks, world.dimension, dat.is_none() && restore).await?
    } else {
        None
    };
    let mut defer_flat = false;
    // A raised floor identifies an old flat world even after BDS has saved it.
    if let Some(dat) = &dat
        && floor != Some(WorldGenerator::RaisedFlat)
        && records.saved_by_bds().await?
    {
        let flat = world.dimension == 0 && called_flat;
        as_bds(&mut chosen, dat, flat)?;
        defer_flat = flat && !build.bedrock && !unrecorded_runtime;
    } else if let Some(flat) = floor {
        old_flat(&mut chosen, flat);
    } else if let Some(dat) = &dat {
        as_before(&mut chosen, dat, called_flat || !unsaid, restore)?;
    } else if restore {
        // A surviving Nether or End may be the only dimension with saved chunks.
        for &(_, dimension) in &missing {
            if configured(&chosen, dimension).is_none()
                && let Some(flat) = floor_of(chunks, dimension.wire(), true).await?
            {
                set(&mut chosen, dimension, flat);
            }
        }
    }
    // Restoring a world can introduce an implicit Bedrock dimension or override an explicit one.
    let runtime = |config: &WorldConfig| {
        missing
            .iter()
            .any(|&(_, dim)| build.source(of_config(config, dim)).is_some())
    };
    if (runtime(world) || runtime(&chosen))
        && (dat.is_some() || records.saved_by_bds().await? || has_saved_chunks(chunks).await?)
    {
        return Err(LevelDataError::Invalid(
            "runtime Bedrock generation cannot continue imported or legacy terrain. Use the original bedrock-worldgen build or create a new world".into()
        ));
    }
    if defer_flat {
        // Leave the record for a build that can restore the other dimensions.
        warn!("BDS made this flat world, and this build has no Bedrock-style generator");
        return can_be_built(build, world);
    }
    for (field, dimension) in missing {
        let generator = match of_config(&chosen, dimension) {
            // Also alone these two have no blocks below 0 (`WorldGenerator::build_in`).
            WorldGenerator::SuperFlat if matches!(world.dimension, 1 | 2) => {
                WorldGenerator::RaisedFlat
            }
            chosen => chosen,
        };
        set(world, dimension, generator);
        if let Some(entry) = entry(build, field, generator) {
            record.insert(field.to_owned(), entry);
            info!(field, ?generator, "The world's generator");
        }
    }
    let runtime = can_be_built(build, world)?;
    let record = (GENERATORS_KEY.to_vec(), write_record(&record));
    records.save_level_records(vec![record], Vec::new()).await?;
    Ok(runtime)
}

/// Check saved generators before writing records or generating chunks.
fn can_be_built(
    build: Build<'_>,
    world: &WorldConfig,
) -> Result<Option<Arc<RuntimeOverworld>>, LevelDataError> {
    let mut runtime = None;
    for &(field, dimension) in fields(world) {
        let requirement = match of_config(world, dimension) {
            WorldGenerator::RuntimeOverworld { seed } => {
                if world.dimension != 0 || dimension != Dimension::Overworld {
                    return Err(LevelDataError::Invalid(format!(
                        "runtime_overworld cannot generate {field}"
                    )));
                }
                runtime = Some(build.terrain(seed).map_err(LevelDataError::Invalid)?);
                continue;
            }
            generator @ WorldGenerator::Bedrock { seed, .. } => {
                if let Some(source) = build.source(generator) {
                    source.validate().map_err(LevelDataError::Invalid)?;
                    if build.uses_java_terrain(field) {
                        runtime = Some(build.terrain(seed).map_err(LevelDataError::Invalid)?);
                    }
                    continue;
                }
                if build.bedrock {
                    continue;
                }
                super::BEDROCK_BUILD_REQUIREMENT.to_owned()
            }
            WorldGenerator::Java { .. }
                if !build.java_templates && dimension == Dimension::Overworld =>
            {
                java_build_requirement(field)
            }
            WorldGenerator::Java { .. }
                if !build.java_templates && !cfg!(feature = "java-data") =>
            {
                format!(
                    "the Java-style {field} needs --features java-data and UNASTAR_JAVA_DATA_DIR=<data directory>"
                )
            }
            _ => continue,
        };
        return Err(LevelDataError::Invalid(format!(
            "the world was made with a generator this build does not have: {requirement}"
        )));
    }
    Ok(runtime)
}

#[cfg(test)]
mod tests;
