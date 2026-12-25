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
//!
//! It is written before the world's first chunk. A world without it is
//!
//! - **new**, when it has no `level.dat`: each dimension gets what the config says,
//!   in its newest version;
//! - **BDS's**, when it has a record BDS puts into every world: the Bedrock-style
//!   generators with the seed of its `level.dat`, if this build has them. One that
//!   unastar has already made chunks for is taken for BDS's too;
//! - **from before the record**: what it got then, the first version of the
//!   Bedrock-style Overworld and the Java-style Nether and End, or the first
//!   version of the flat Overworld.
//!
//! The record counts before the config. Why: decision 0154.

use tracing::{info, warn};

use super::level_data::LevelDataError;
use super::{OtherDimensionConfig, WorldConfig, WorldGenerator};
use crate::dimension::Dimension;
use crate::storage::level::dat::LevelDat;
use crate::storage::level::nbt::{Compound, CompoundExt, Tag, read_record, write_record};
use crate::storage::level::records::{GENERATORS_KEY, RecordError};
use crate::storage::level::{LevelFiles, LevelRecordStore};

/// Goes up when the output of the Bedrock-style generators changes on purpose. 2:
/// BDS's random starts from the low half of the world seed, not from both.
pub const BEDROCK_VERSION: u32 = 2;
/// The same for the Java-style ones.
pub const JAVA_VERSION: u32 = 1;
/// The same for the flat one. 2: it lies where BDS's does, with the grass at y -61;
/// before, it was at y 3.
const FLAT_VERSION: u32 = 2;

pub(super) const fn newest_bedrock() -> u32 {
    BEDROCK_VERSION
}

const fn field(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Overworld => "Overworld",
        Dimension::Nether => "Nether",
        Dimension::TheEnd => "TheEnd",
    }
}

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

fn encode(world: &WorldConfig) -> Vec<u8> {
    let entries = Dimension::ALL.into_iter().filter_map(|dimension| {
        let entry = entry(of_config(world, dimension))?;
        Some((field(dimension).to_owned(), entry))
    });
    write_record(&entries.collect())
}

/// Puts the generators of `record` into `world`.
fn apply(world: &mut WorldConfig, record: &[u8]) -> Result<(), RecordError> {
    let record = read_record(record)?;
    let asked = Dimension::ALL.map(|dimension| (dimension, of_config(world, dimension)));
    for (dimension, asked) in asked {
        if matches!(asked, WorldGenerator::VoidSpawnPlatform { .. })
            || !record.contains_key(field(dimension))
        {
            continue;
        }
        let made = generator(record.compound(field(dimension))?)?;
        if made != asked {
            warn!(
                ?dimension,
                ?made,
                ?asked,
                "The world keeps the generator it was made with; a new world gets the config's"
            );
        }
        set(world, dimension, made);
    }
    Ok(())
}

/// The generators of a world from before the record.
fn as_before(world: &mut WorldConfig) {
    if world.generator == WorldGenerator::SuperFlat {
        world.generator = WorldGenerator::RaisedFlat;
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

/// The generators of a world BDS made. What the config asks for the Nether and the
/// End by name stays, and so does a flat or void Overworld.
fn as_bds(world: &mut WorldConfig, dat: &LevelDat) -> Result<(), LevelDataError> {
    let seed = dat.long("RandomSeed")?.unwrap_or(0);
    let bedrock = WorldGenerator::bedrock(seed);
    if !matches!(
        world.generator,
        WorldGenerator::Java { .. } | WorldGenerator::Bedrock { .. }
    ) {
        return Ok(());
    }
    for dimension in [Dimension::Nether, Dimension::TheEnd] {
        let own = match dimension {
            Dimension::Nether => world.nether,
            _ => world.the_end,
        };
        if own.and_then(|own| own.generator).is_none() {
            set(world, dimension, bedrock);
        }
    }
    // 2: BDS's flat worlds, whose Nether and End are like any other's.
    let flat = dat.int("Generator")? == Some(2);
    world.generator = if flat {
        WorldGenerator::SuperFlat
    } else {
        bedrock
    };
    Ok(())
}

/// Settles which generators make the world of `files` and `records`, before its
/// first chunk, and writes that down where it was not.
pub async fn settle(
    world: &mut WorldConfig,
    files: &LevelFiles,
    records: &dyn LevelRecordStore,
) -> Result<(), LevelDataError> {
    // A server of one other dimension has the config's generator for it. A flat one
    // begins at y 0 there, as beside an Overworld and as it always did.
    if world.dimension != 0 {
        if world.generator == WorldGenerator::SuperFlat {
            world.generator = WorldGenerator::RaisedFlat;
        }
        return Ok(());
    }
    let stored = records.load_level_records().await?;
    if let Some((_, record)) = stored.iter().find(|(key, _)| key == GENERATORS_KEY) {
        apply(world, record).map_err(|error| LevelDataError::Record {
            key: String::from_utf8_lossy(GENERATORS_KEY).into_owned(),
            error,
        })?;
        return can_be_built(world);
    }
    if let Some(dat) = files.read()? {
        if !records.saved_by_bds().await? {
            as_before(world);
        } else if cfg!(feature = "bedrock-worldgen") {
            as_bds(world, &dat)?;
        } else {
            // Not written down: a build that has them may still give it the right ones.
            warn!("BDS made this world, and this build has no Bedrock-style generator for it");
            return Ok(());
        }
    }
    can_be_built(world)?;
    let record = (GENERATORS_KEY.to_vec(), encode(world));
    records.save_level_records(vec![record], Vec::new()).await?;
    info!(
        overworld = ?world.generator,
        nether = ?of_config(world, Dimension::Nether),
        the_end = ?of_config(world, Dimension::TheEnd),
        "The world's generators"
    );
    Ok(())
}

/// Fails for a Bedrock-style dimension in a build without that generator.
fn can_be_built(world: &WorldConfig) -> Result<(), LevelDataError> {
    #[cfg(not(feature = "bedrock-worldgen"))]
    if Dimension::ALL
        .iter()
        .any(|&dimension| matches!(of_config(world, dimension), WorldGenerator::Bedrock { .. }))
    {
        return Err(LevelDataError::Invalid(
            super::BEDROCK_BUILD_REQUIREMENT.to_owned(),
        ));
    }
    let _ = world;
    Ok(())
}

#[cfg(test)]
mod tests;
