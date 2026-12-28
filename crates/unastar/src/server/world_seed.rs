//! The seed of a world whose `unastar.toml` names none but whose
//! `server.properties` has a `level-seed`: as on BDS it is for a new world,
//! and a world that exists keeps the seed its level.dat holds.

use rand::Rng;
use tracing::info;

use crate::config::{LevelSeed, UnastarConfig};
use crate::storage::level::LevelFiles;
use crate::world::WorldGenerator;
use crate::world::level_data::LevelDataError;

/// Sets the seed of `config`. Whether it was drawn just now, and nothing but
/// the server's memory knows it yet.
pub(super) fn settle(
    config: &mut UnastarConfig,
    files: &LevelFiles,
) -> Result<bool, LevelDataError> {
    let Some(level_seed) = config.level_seed.take() else {
        return Ok(false);
    };
    let (WorldGenerator::Java { seed }
    | WorldGenerator::RuntimeOverworld { seed }
    | WorldGenerator::Bedrock { seed, .. }) = &mut config.world.generator
    else {
        return Ok(false);
    };
    let saved = files.read()?;
    let drawn = saved.is_none() && level_seed == LevelSeed::Drawn;
    let stored = match &saved {
        Some(dat) => dat.long("RandomSeed")?,
        None => None,
    };
    *seed = match (stored, level_seed) {
        (Some(stored), _) => stored,
        (None, LevelSeed::Given(given)) => given,
        // A level.dat without a seed: the world was made with the one there is.
        (None, LevelSeed::Drawn) if saved.is_some() => *seed,
        (None, LevelSeed::Drawn) => rand::thread_rng().r#gen(),
    };
    info!(seed = *seed, new = saved.is_none(), "The world's seed");
    Ok(drawn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::level::dat::LevelDat;
    use crate::world::level_data::new_world;

    fn config(level_seed: LevelSeed) -> UnastarConfig {
        let mut config = UnastarConfig {
            level_seed: Some(level_seed),
            ..UnastarConfig::default()
        };
        config.world.generator = WorldGenerator::Java { seed: 1 };
        config
    }

    fn seed(config: &UnastarConfig) -> i64 {
        match config.world.generator {
            WorldGenerator::Java { seed } => seed,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_world_keeps_the_seed_it_was_made_with() {
        let directory = tempfile::tempdir().unwrap();
        let files = LevelFiles::new(directory.path().join("world"));

        // A new world: the given one, or one of its own.
        let mut given = config(LevelSeed::Given(77));
        assert!(!settle(&mut given, &files).unwrap());
        assert_eq!(seed(&given), 77);
        let mut drawn = config(LevelSeed::Drawn);
        assert!(settle(&mut drawn, &files).unwrap());
        let mut other = config(LevelSeed::Drawn);
        settle(&mut other, &files).unwrap();
        assert_ne!(seed(&drawn), seed(&other));

        // Once it exists, `level-seed` says nothing any more.
        let dat = LevelDat::fresh(&new_world(&drawn.server_config()));
        files.write(&dat, "world").unwrap();
        for level_seed in [LevelSeed::Given(77), LevelSeed::Drawn] {
            let mut again = config(level_seed);
            assert!(!settle(&mut again, &files).unwrap());
            assert_eq!(seed(&again), seed(&drawn));
        }

        // Without a `level-seed`, unastar.toml decides.
        let mut ours = UnastarConfig {
            level_seed: None,
            ..config(LevelSeed::Drawn)
        };
        settle(&mut ours, &files).unwrap();
        assert_eq!(seed(&ours), 1);
    }
}
