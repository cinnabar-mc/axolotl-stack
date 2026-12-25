//! The height of a saved flat world. BDS's flat world has its bedrock at y -64
//! and so have new ones here, but unastar once put it at y 0: such a world goes
//! on there, or new chunks would lie 64 blocks below the old ones.
//!
//! Its level.dat says so when its layers begin with air
//! ([`LevelDat::raise_flat_layers`](crate::storage::level::dat::LevelDat::raise_flat_layers)).
//! The first servers wrote BDS's own layers there though, so without that the
//! saved chunks decide; the level data then keeps the answer.

use tracing::info;

use crate::storage::level::LevelFiles;
use crate::storage::{StorageResult, WorldProvider};
use crate::world::chunk::blocks;
use crate::world::level_data::LevelDataError;
use crate::world::{Chunk, WorldConfig, WorldGenerator};

/// How many saved chunks are looked at, should the first ones not tell.
const MOST_CHUNKS: usize = 64;

/// Gives `world` the generator that goes on with what is saved. Only a flat
/// world is looked at.
pub(super) async fn settle(
    world: &mut WorldConfig,
    files: &LevelFiles,
    chunks: &dyn WorldProvider,
) -> Result<(), LevelDataError> {
    if world.generator != WorldGenerator::SuperFlat {
        return Ok(());
    }
    let recorded = files
        .read()?
        .is_some_and(|dat| dat.has_raised_flat_layers());
    if recorded || saved_from_zero(world, chunks).await? {
        info!("This flat world was made with its bedrock at y 0 and goes on there");
        world.generator = WorldGenerator::RaisedFlat;
    }
    Ok(())
}

/// Whether the saved chunks have their bedrock at y 0. The first that has any
/// tells; without one it is a new world.
async fn saved_from_zero(world: &WorldConfig, chunks: &dyn WorldProvider) -> StorageResult<bool> {
    let dimension = world.dimension;
    let places = chunks
        .some_columns(dimension, world.bounds, MOST_CHUNKS)
        .await?;
    for pos in places {
        if let Some(column) = chunks.load_column(pos, dimension).await?
            && let Some(from_zero) = lies_from_zero(&column.chunk)
        {
            return Ok(from_zero);
        }
    }
    Ok(false)
}

/// Whether the floor of `chunk` is at y 0; `None` when it has none, there or at
/// the lowest block. A few blocks of bedrock somebody placed are no floor.
fn lies_from_zero(chunk: &Chunk) -> Option<bool> {
    let floor_at = |y: i16| {
        let columns = (0..16u8).flat_map(|x| (0..16u8).map(move |z| (x, z)));
        let bedrock = columns.filter(|&(x, z)| chunk.get_block(x, y, z) == *blocks::BEDROCK);
        bedrock.count() > 128
    };
    if floor_at(Chunk::STORAGE.start as i16) {
        Some(false)
    } else {
        floor_at(0).then_some(true)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::*;
    use crate::server::game::ServerConfig;
    use crate::storage::blazedb::BlazeDBProvider;
    use crate::storage::level::LevelRecordStore;
    use crate::storage::{ChunkColumn, LevelDBWorldProvider};
    use crate::world::ChunkPos;
    use crate::world::level_data;

    fn flat() -> WorldConfig {
        WorldConfig {
            generator: WorldGenerator::SuperFlat,
            ..WorldConfig::default()
        }
    }

    async fn save(provider: &dyn WorldProvider, generator: WorldGenerator, at: ChunkPos, dim: i32) {
        let chunk = generator.build().generate_proto(at).chunk;
        let column = ChunkColumn {
            chunk,
            actors: Vec::new(),
            removed_actors: Vec::new(),
        };
        provider.save_column(at, dim, &column).await.unwrap();
        provider.flush().await.unwrap();
    }

    async fn settled(directory: &Path, provider: &dyn WorldProvider) -> WorldGenerator {
        let mut world = flat();
        settle(&mut world, &LevelFiles::new(directory), provider)
            .await
            .unwrap();
        world.generator
    }

    /// The level data of a world that was settled as `generator`, written as the
    /// server writes it.
    async fn write_level(
        directory: &Path,
        records: Arc<dyn LevelRecordStore>,
        generator: WorldGenerator,
    ) {
        let config = ServerConfig {
            world: WorldConfig {
                generator,
                ..flat()
            },
            ..ServerConfig::default()
        };
        let new_world = level_data::new_world(&config);
        let mut server = crate::server::game::GameServer::with_config(config);
        let world = server.ecs.world_mut();
        level_data::open(LevelFiles::new(directory), records, &new_world)
            .await
            .unwrap()
            .apply(world)
            .unwrap();
        level_data::capture(world)
            .expect("level storage")
            .write()
            .await
            .unwrap();
    }

    /// A world with saved chunks from y 0 goes on there, also when its level.dat
    /// names BDS's layers, as the ones of old servers do; from then on its
    /// level.dat says so by itself.
    #[tokio::test]
    async fn an_old_flat_world_keeps_its_height() {
        let directory = tempfile::tempdir().unwrap();
        let db = LevelDBWorldProvider::open(directory.path().join("db")).unwrap();
        let provider = Arc::new(db);
        let root = directory.path();
        write_level(root, provider.clone(), WorldGenerator::SuperFlat).await;
        assert_eq!(settled(root, &*provider).await, WorldGenerator::SuperFlat);

        // Air says nothing, nor does what another dimension has.
        let air = WorldGenerator::VoidSpawnPlatform {
            platform_radius_chunks: 0,
        };
        save(&*provider, air, ChunkPos::new(-9, 4), 0).await;
        save(
            &*provider,
            WorldGenerator::RaisedFlat,
            ChunkPos::new(1, 1),
            1,
        )
        .await;
        assert_eq!(settled(root, &*provider).await, WorldGenerator::SuperFlat);

        let at = ChunkPos::new(-3, 700);
        save(&*provider, WorldGenerator::RaisedFlat, at, 0).await;
        assert_eq!(settled(root, &*provider).await, WorldGenerator::RaisedFlat);

        write_level(root, provider.clone(), WorldGenerator::RaisedFlat).await;
        let dat = LevelFiles::new(root).read().unwrap().unwrap();
        assert!(dat.has_raised_flat_layers());
        let elsewhere = tempfile::tempdir().unwrap();
        let empty = LevelDBWorldProvider::open(elsewhere.path().join("db")).unwrap();
        assert_eq!(settled(root, &empty).await, WorldGenerator::RaisedFlat);
    }

    #[tokio::test]
    async fn an_old_flat_world_in_blazedb_keeps_its_height() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let provider = BlazeDBProvider::open(root.join("db"), None).unwrap();
        assert_eq!(settled(root, &*provider).await, WorldGenerator::SuperFlat);
        let at = ChunkPos::new(5, -6);
        save(&*provider, WorldGenerator::RaisedFlat, at, 0).await;
        assert_eq!(settled(root, &*provider).await, WorldGenerator::RaisedFlat);
        provider.close().await.unwrap();
    }

    /// New worlds and those BDS saved have their floor at the lowest block, also
    /// with bedrock somebody placed higher up.
    #[tokio::test]
    async fn a_flat_world_at_the_height_of_bds_stays_there() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let provider = LevelDBWorldProvider::open(root.join("db")).unwrap();
        assert_eq!(settled(root, &provider).await, WorldGenerator::SuperFlat);
        let at = ChunkPos::new(0, 0);
        let mut chunk = WorldGenerator::SuperFlat.build().generate_proto(at).chunk;
        chunk.fill_floor(1, *blocks::BEDROCK);
        assert_eq!(lies_from_zero(&chunk), Some(false));
        save(&provider, WorldGenerator::SuperFlat, at, 0).await;
        assert_eq!(settled(root, &provider).await, WorldGenerator::SuperFlat);
    }

    /// Other generators are left alone, whatever is saved.
    #[tokio::test]
    async fn only_flat_worlds_are_looked_at() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let provider = LevelDBWorldProvider::open(root.join("db")).unwrap();
        save(
            &provider,
            WorldGenerator::RaisedFlat,
            ChunkPos::new(0, 0),
            0,
        )
        .await;
        let mut world = WorldConfig::void_spawn_platform(1);
        settle(&mut world, &LevelFiles::new(root), &provider)
            .await
            .unwrap();
        assert_eq!(world, WorldConfig::void_spawn_platform(1));
    }
}
