//! A world's storage as a server with blocks of packs sees it.

use std::sync::Arc;

use async_trait::async_trait;

use super::provider::{ChunkColumn, Groundless, StorageResult, WorldProvider};
use crate::registry::BlockRegistry;
use crate::world::{ChunkPos, WorldBounds};

/// Puts the blocks of this server's packs into every column that is read from
/// `inner`, whose reader knows them by name only
/// ([`Chunk::define`](crate::world::Chunk::define)). Everything else goes
/// through.
pub(crate) struct DefinedBlocks {
    inner: Arc<dyn WorldProvider>,
    blocks: Arc<BlockRegistry>,
}

impl DefinedBlocks {
    pub fn new(inner: Arc<dyn WorldProvider>, blocks: Arc<BlockRegistry>) -> Self {
        Self { inner, blocks }
    }
}

#[async_trait]
impl WorldProvider for DefinedBlocks {
    async fn load_column(&self, pos: ChunkPos, dim: i32) -> StorageResult<Option<ChunkColumn>> {
        let mut column = self.inner.load_column(pos, dim).await?;
        if let Some(column) = &mut column {
            column.chunk.define(&self.blocks);
        }
        Ok(column)
    }

    async fn load_groundless(&self, pos: ChunkPos, dim: i32) -> StorageResult<Groundless> {
        self.inner.load_groundless(pos, dim).await
    }

    async fn some_columns(
        &self,
        dim: i32,
        bounds: WorldBounds,
        most: usize,
    ) -> StorageResult<Vec<ChunkPos>> {
        self.inner.some_columns(dim, bounds, most).await
    }

    async fn save_column(&self, pos: ChunkPos, dim: i32, col: &ChunkColumn) -> StorageResult<()> {
        self.inner.save_column(pos, dim, col).await
    }

    async fn flush(&self) -> StorageResult<()> {
        self.inner.flush().await
    }

    async fn checkpoint(&self) -> StorageResult<()> {
        self.inner.checkpoint().await
    }

    async fn hold_files(&self) -> StorageResult<()> {
        self.inner.hold_files().await
    }

    async fn release_files(&self) -> StorageResult<()> {
        self.inner.release_files().await
    }

    async fn close(&self) -> StorageResult<()> {
        self.inner.close().await
    }
}
