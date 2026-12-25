//! LevelDB-based player provider.
//!
//! Implements `PlayerProvider` using `bleveldb` for player data storage.
//! Uses a separate database from world data.

use async_trait::async_trait;
use bleveldb::{Options, WriteBatch};
use std::path::Path;
use std::sync::Arc;
use tokio::task;
use uuid::Uuid;

use crate::storage::leveldb::Database;
use crate::storage::provider::{PlayerData, PlayerProvider, StorageError, StorageResult};

/// LevelDB-based player provider.
///
/// Stores player data in a separate database at `players/db`.
/// Key = UUID bytes (16 bytes), Value = JSON-encoded PlayerData.
pub struct LevelDBPlayerProvider {
    db: Arc<Database>,
}

fn options() -> Options {
    let options = Options::new();
    options.create_if_missing(true);
    options
}

impl LevelDBPlayerProvider {
    /// Open or create a player database.
    ///
    /// # Arguments
    /// * `path` - Path to the `db` directory (e.g., `players/db`)
    pub fn open<P: AsRef<Path>>(path: P) -> StorageResult<Self> {
        let db = Database::open(path.as_ref(), options)?;
        Ok(Self { db: Arc::new(db) })
    }

    async fn store(
        &self,
        uuid: Uuid,
        data: &PlayerData,
        write: fn(&Database, &WriteBatch) -> StorageResult<()>,
    ) -> StorageResult<()> {
        let db = self.db.clone();
        let key = uuid.as_bytes().to_vec();
        let value =
            serde_json::to_vec(data).map_err(|e| StorageError::Serialization(e.to_string()))?;

        task::spawn_blocking(move || {
            let mut batch = WriteBatch::new();
            batch.put(&key, &value);
            write(&db, &batch)
        })
        .await
        .map_err(|e| StorageError::Database(format!("Join error: {e}")))?
    }
}

#[async_trait]
impl PlayerProvider for LevelDBPlayerProvider {
    async fn load(&self, uuid: Uuid) -> StorageResult<Option<PlayerData>> {
        let db = self.db.clone();
        let key = uuid.as_bytes().to_vec();

        task::spawn_blocking(move || {
            db.get(&key)?
                .map(|data| serde_json::from_slice(&data))
                .transpose()
                .map_err(|e| StorageError::Deserialization(e.to_string()))
        })
        .await
        .map_err(|e| StorageError::Database(format!("Join error: {e}")))?
    }

    async fn save(&self, uuid: Uuid, data: &PlayerData) -> StorageResult<()> {
        self.store(uuid, data, Database::write).await
    }

    async fn save_to_disk(&self, uuid: Uuid, data: &PlayerData) -> StorageResult<()> {
        self.store(uuid, data, Database::write_to_disk).await
    }

    async fn close(&self) -> StorageResult<()> {
        // Database is closed when Arc is dropped
        Ok(())
    }
}
