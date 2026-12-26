//! Which generator makes each dimension of a world, and which version of it.
//!
//! A generator changes: the Bedrock-style one once seeded its random otherwise, and
//! had no Nether and no End. A world goes on with what it began with, or its new
//! chunks would not fit the old ones. So it keeps a record of ours beside its level
//! data (`unastar_generators`), which BDS does not know and leaves alone:
//!
//! | Field | Holds |
//! |---|---|
//! | `Overworld`, `Nether`, `TheEnd` | `Generator` (`java`, `bedrock`, `flat`), `Version`, `Seed`; none for a platform in the void |
//! | `NetherAlone`, `TheEndAlone` | the same for a server that runs only that dimension (`world.dimension` 1 or 2), which makes other terrain in it |
//!
//! It is written before the world's first chunk. A world without it is
//!
//! - an **old flat world of ours**, when its saved chunks have the floor of version 1
//!   ([`floor_of`]), whoever wrote its `level.dat` since, or nobody, and whatever the
//!   config asks for now;
//! - **new**, when it has no `level.dat`: each dimension gets what the config says,
//!   in its newest version;
//! - **BDS's**, when it has a record BDS puts into every world: the Bedrock-style
//!   generators with the seed of its `level.dat`, if this build has them. One that
//!   unastar has already made chunks for is taken for BDS's too;
//! - **from before the record**: what it got then, the first version of the
//!   Bedrock-style Overworld and the Java-style Nether and End, or the first
//!   version of the flat Overworld.
//!
//! The same goes for a field the record lacks: a dimension the world was not yet run
//! with.
//!
//! The record counts before the config. Why: decision 0154.

use tracing::{info, warn};

use super::chunk::blocks;
use super::level_data::LevelDataError;
use super::{Chunk, OtherDimensionConfig, WorldConfig, WorldGenerator};
use crate::config::java_build_requirement;
use crate::dimension::Dimension;
use crate::storage::level::dat::LevelDat;
use crate::storage::level::nbt::{Compound, CompoundExt, Tag, read_record, write_record};
use crate::storage::level::records::{GENERATORS_KEY, RecordError};
use crate::storage::level::{LevelFiles, LevelRecordStore};
use crate::storage::{StorageResult, WorldProvider};

/// Goes up when the output of the Bedrock-style generators changes on purpose. 2:
/// BDS's random starts from the low half of the world seed, not from both.
pub const BEDROCK_VERSION: u32 = 2;
/// The same for the Java-style ones.
pub const JAVA_VERSION: u32 = 1;
/// The same for the flat one. 2: it lies where BDS's does, with the grass at y -61;
/// before, it was at y 3. A Nether or an End that runs alone stays with version 1.
const FLAT_VERSION: u32 = 2;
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
struct Build {
    /// The structure templates of the Java-style generators.
    java_templates: bool,
    bedrock: bool,
}

const THIS_BUILD: Build = Build {
    java_templates: cfg!(feature = "java-worldgen"),
    bedrock: cfg!(feature = "bedrock-worldgen"),
};

fn of_config(world: &WorldConfig, dimension: Dimension) -> WorldGenerator {
    let own = match dimension {
        Dimension::Overworld => return world.generator,
        Dimension::Nether => world.nether,
        Dimension::TheEnd => world.the_end,
    };
    own.and_then(|own| own.generator)
        .unwrap_or_else(|| world.generator.of_the_others())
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

fn entry(generator: WorldGenerator) -> Option<Tag> {
    let (name, version, seed) = match generator {
        WorldGenerator::VoidSpawnPlatform { .. } => return None,
        WorldGenerator::SuperFlat => ("flat", FLAT_VERSION, 0),
        WorldGenerator::RaisedFlat => ("flat", 1, 0),
        WorldGenerator::Java { seed } => ("java", JAVA_VERSION, seed),
        WorldGenerator::Bedrock { seed, version } => ("bedrock", version, seed),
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

fn generator(entry: &Compound) -> Result<WorldGenerator, RecordError> {
    let (name, seed) = (entry.string("Generator")?, entry.long("Seed")?);
    let version = entry.int("Version")?;
    let (newest, generator) = match name {
        "flat" if version == 1 => (FLAT_VERSION, WorldGenerator::RaisedFlat),
        "flat" => (FLAT_VERSION, WorldGenerator::SuperFlat),
        "java" => (JAVA_VERSION, WorldGenerator::Java { seed }),
        "bedrock" => {
            let version = version as u32;
            (BEDROCK_VERSION, WorldGenerator::Bedrock { seed, version })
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
        let made = generator(record.compound(field)?)?;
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
    for (dimension, own) in [
        (Dimension::Nether, world.nether),
        (Dimension::TheEnd, world.the_end),
    ] {
        if own.and_then(|own| own.generator).is_none() {
            set(world, dimension, generator);
        }
    }
}

/// The generators of a world from before the record.
fn as_before(world: &mut WorldConfig, floor: Option<WorldGenerator>) {
    if floor.is_some()
        || matches!(
            world.generator,
            WorldGenerator::SuperFlat | WorldGenerator::RaisedFlat
        )
    {
        world.generator = floor.unwrap_or(WorldGenerator::RaisedFlat);
        default_others(world, WorldGenerator::FLAT_SECONDARY);
        return;
    }
    let WorldGenerator::Bedrock { seed, version } = &mut world.generator else {
        return;
    };
    *version = 1;
    let java = WorldGenerator::Java { seed: *seed };
    for dimension in [Dimension::Nether, Dimension::TheEnd] {
        if matches!(of_config(world, dimension), WorldGenerator::Bedrock { .. }) {
            set(world, dimension, java);
        }
    }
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

/// The flat generator that made the saved chunks of the dimension `world.generator` is
/// for: the first of them that has a flat floor tells. `None` without one. A chunk that
/// cannot be read tells nothing: it is no more a reason not to start than later on.
async fn floor_of(
    world: &WorldConfig,
    chunks: &dyn WorldProvider,
) -> StorageResult<Option<WorldGenerator>> {
    let dimension = world.dimension;
    let places = chunks
        .some_columns(dimension, world.bounds, MOST_CHUNKS)
        .await?;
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

/// Settles which generators make the world of `files` and `records`, before its
/// first chunk, and writes that down where it was not.
pub async fn settle(
    world: &mut WorldConfig,
    files: &LevelFiles,
    records: &dyn LevelRecordStore,
    chunks: &dyn WorldProvider,
) -> Result<(), LevelDataError> {
    settle_in(THIS_BUILD, world, files, records, chunks).await
}

async fn settle_in(
    build: Build,
    world: &mut WorldConfig,
    files: &LevelFiles,
    records: &dyn LevelRecordStore,
    chunks: &dyn WorldProvider,
) -> Result<(), LevelDataError> {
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
    let missing = apply(world, &record).map_err(unreadable)?;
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
    let flat = called_flat || dat.is_none() || chosen.generator == WorldGenerator::SuperFlat;
    let floor = if unsaid && flat {
        floor_of(world, chunks).await?
    } else {
        None
    };
    // A raised floor identifies an old flat world even after BDS has saved it.
    if let Some(dat) = &dat
        && floor != Some(WorldGenerator::RaisedFlat)
        && records.saved_by_bds().await?
    {
        let flat = world.dimension == 0 && called_flat;
        if flat && !build.bedrock {
            // Leave the record for a build that can restore the other dimensions.
            warn!("BDS made this flat world, and this build has no Bedrock-style generator");
            return can_be_built(build, world);
        }
        as_bds(&mut chosen, dat, flat)?;
    } else if dat.is_some() || floor.is_some() {
        as_before(&mut chosen, floor);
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
        if let Some(entry) = entry(generator) {
            record.insert(field.to_owned(), entry);
            info!(field, ?generator, "The world's generator");
        }
    }
    can_be_built(build, world)?;
    let record = (GENERATORS_KEY.to_vec(), write_record(&record));
    records.save_level_records(vec![record], Vec::new()).await?;
    Ok(())
}

/// Check saved generators before writing records or generating chunks.
fn can_be_built(build: Build, world: &WorldConfig) -> Result<(), LevelDataError> {
    for &(field, dimension) in fields(world) {
        let requirement = match of_config(world, dimension) {
            WorldGenerator::Bedrock { .. } if !build.bedrock => {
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
    Ok(())
}

#[cfg(test)]
mod tests;
