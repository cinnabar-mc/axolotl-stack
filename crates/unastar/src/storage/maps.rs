//! Where a world keeps its maps: each on its own, read when someone sees it.
//!
//! LevelDB keeps the record of a map under `map_<id>`, the key BDS uses by
//! public reference (minecraft.wiki, "Bedrock Edition level format"). BlazeDB
//! has no key-value records and gives each map a file in `maps/`, so that a save
//! writes only the maps that changed.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use bleveldb::WriteBatch;
use tokio::task;

use super::level::replace_file;
use super::provider::{StorageError, StorageResult};
use super::{BlazeDBProvider, LevelDBWorldProvider};

const PREFIX: &[u8] = b"map_";
const FOLDER: &str = "maps";

/// The records of a world's maps, by id.
#[async_trait]
pub trait MapStore: Send + Sync + 'static {
    /// The record of map `id`; `None` when there is no such map.
    async fn load_map(&self, id: i64) -> StorageResult<Option<Vec<u8>>>;

    /// Writes the records of some maps.
    async fn save_maps(&self, maps: Vec<(i64, Vec<u8>)>) -> StorageResult<()>;
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> StorageResult<T> + Send + 'static,
) -> StorageResult<T> {
    task::spawn_blocking(work)
        .await
        .map_err(|error| StorageError::Database(format!("Join error: {error}")))?
}

fn key(id: i64) -> Vec<u8> {
    [PREFIX, id.to_string().as_bytes()].concat()
}

#[async_trait]
impl MapStore for LevelDBWorldProvider {
    async fn load_map(&self, id: i64) -> StorageResult<Option<Vec<u8>>> {
        let db = self.database();
        blocking(move || db.get(&key(id))).await
    }

    async fn save_maps(&self, maps: Vec<(i64, Vec<u8>)>) -> StorageResult<()> {
        let db = self.database();
        blocking(move || {
            let mut batch = WriteBatch::new();
            for (id, record) in &maps {
                batch.put(&key(*id), record);
            }
            db.write(&batch)
        })
        .await
    }
}

fn file(directory: &Path, id: i64) -> PathBuf {
    directory.join(FOLDER).join(format!("{id}.nbt"))
}

#[async_trait]
impl MapStore for BlazeDBProvider {
    async fn load_map(&self, id: i64) -> StorageResult<Option<Vec<u8>>> {
        let path = file(self.directory(), id);
        blocking(move || match std::fs::read(path) {
            Ok(record) => Ok(Some(record)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StorageError::Io(error)),
        })
        .await
    }

    async fn save_maps(&self, maps: Vec<(i64, Vec<u8>)>) -> StorageResult<()> {
        let directory = self.directory().to_owned();
        blocking(move || {
            std::fs::create_dir_all(directory.join(FOLDER))?;
            for (id, record) in &maps {
                replace_file(&file(&directory, *id), record)?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::storage::level::LevelRecordStore;

    async fn keeps_maps(store: Arc<dyn LevelRecordStore>) {
        let maps = store.clone().maps().expect("a store of maps");
        assert_eq!(maps.load_map(5).await.unwrap(), None);
        maps.save_maps(vec![(5, vec![1, 2]), (-7, vec![3])])
            .await
            .unwrap();
        maps.save_maps(vec![(5, vec![9])]).await.unwrap();
        assert_eq!(maps.load_map(5).await.unwrap(), Some(vec![9]));
        assert_eq!(maps.load_map(-7).await.unwrap(), Some(vec![3]));
        // Not among the records that are read when the world opens.
        assert!(store.load_level_records().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn every_provider_keeps_maps_apart_from_the_level_records() {
        let dir = tempfile::tempdir().unwrap();
        let level = LevelDBWorldProvider::open(dir.path().join("level")).unwrap();
        keeps_maps(Arc::new(level)).await;
        let blaze = BlazeDBProvider::open(dir.path().join("blaze"), None).unwrap();
        keeps_maps(blaze).await;
        let files = std::fs::read_dir(dir.path().join("blaze").join(FOLDER)).unwrap();
        assert_eq!(files.count(), 2, "one file a map");
    }
}
