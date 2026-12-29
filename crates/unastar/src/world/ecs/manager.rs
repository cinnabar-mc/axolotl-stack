//! Chunk manager resource for O(1) chunk entity lookup.

use bevy_ecs::prelude::*;
use rustc_hash::FxHashMap;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::components::{
    ChunkActorStore, ChunkData, ChunkPendingUnload, ChunkPosition, ChunkState, ChunkStateFlags,
    ChunkViewers, PendingActorRestore,
};
use super::generation_worker::{ChunkGenerationWorker, ColumnSource, generation_threads};
use super::streaming::{ChunkNetCache, ColumnLoads, HeldColumn};
use crate::dimension::Dimension;
use crate::registry::BlockRegistry;
use crate::storage::defined::DefinedBlocks;
use crate::storage::{ChunkColumn, StorageResult, WorldProvider};
use crate::world::generator::{ChunkPipeline, Generator};
use crate::world::{Chunk, ChunkPos, WorldConfig};

/// Run a storage future to completion from synchronous ECS code. It runs on a
/// helper thread, on the current tokio runtime when there is one (so a caller
/// inside the runtime does not block one of its workers) and on a private one
/// otherwise.
pub(crate) fn block_on_storage<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let handle = tokio::runtime::Handle::try_current().ok();
    std::thread::spawn(move || match handle {
        Some(handle) => handle.block_on(future),
        None => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("chunk storage runtime")
            .block_on(future),
    })
    .join()
    .expect("chunk storage thread panicked")
}

/// The components every chunk entity spawns with.
pub(crate) type ChunkEntityComponents = (
    ChunkPosition,
    ChunkData,
    ChunkState,
    ChunkViewers,
    ChunkActorStore,
    ChunkStateFlags,
    ChunkNetCache,
);

/// Components of a chunk entity for a column fresh from storage or the
/// generator. Generated chunks start dirty; stored actors are recorded in the
/// chunk's [`ChunkActorStore`] and returned for restoring.
pub(crate) fn chunk_entity_components(
    pos: ChunkPosition,
    column: ChunkColumn,
    was_loaded: bool,
) -> (ChunkEntityComponents, Option<PendingActorRestore>) {
    let mut state_flags = if was_loaded {
        ChunkStateFlags::default()
    } else {
        ChunkStateFlags::new_generated()
    };
    if column.chunk.is_populated() {
        state_flags.clear_needs_population();
    }
    let store = ChunkActorStore {
        stored: column.actors.iter().map(|actor| actor.unique_id).collect(),
        ..ChunkActorStore::default()
    };
    let restore = (!column.actors.is_empty()).then_some(PendingActorRestore(column.actors));
    (
        (
            pos,
            ChunkData::new(column.chunk),
            ChunkState::Loaded,
            ChunkViewers::default(),
            store,
            state_flags,
            ChunkNetCache::default(),
        ),
        restore,
    )
}

/// Components of a chunk entity for an unloaded column whose write failed:
/// its edits and actors come back, it stays dirty, and its unload is retried
/// after a backoff (see [`ChunkPendingUnload::after_failed_save`]). Storage
/// still has the records the write was to delete, so the chunk goes on
/// listing them.
pub(crate) fn held_column_components(
    mut held: HeldColumn,
    grace_ticks: u32,
) -> (
    ChunkEntityComponents,
    Option<PendingActorRestore>,
    ChunkPendingUnload,
) {
    let retry = ChunkPendingUnload {
        ticks_remaining: 0,
        failed_saves: held.failed_saves.saturating_sub(1),
    }
    .after_failed_save(grace_ticks);
    let not_deleted = std::mem::take(&mut held.column.removed_actors);
    let (mut components, restore) = chunk_entity_components(
        ChunkPosition::new(held.pos.0, held.pos.1),
        held.column,
        true,
    );
    components.4.stored.extend(not_deleted);
    components.5.mark_dirty();
    (components, restore, retry)
}

/// Puts columns whose unload write failed back into the world (see
/// [`held_column_components`]), restoring their actors at once.
pub fn restore_held_columns(world: &mut World, held: Vec<HeldColumn>) {
    for column in held {
        spawn_held_column(world, column);
    }
}

fn spawn_held_column(world: &mut World, held: HeldColumn) -> Entity {
    let grace_ticks = world
        .get_resource::<super::ChunkLoadConfig>()
        .map_or(ChunkPendingUnload::default().ticks_remaining, |config| {
            config.unload_grace_ticks
        });
    let pos = ChunkPosition::new(held.pos.0, held.pos.1);
    let (components, actors, retry) = held_column_components(held, grace_ticks);
    let mut spawned = world.spawn((components, retry));
    if let Some(actors) = actors {
        spawned.insert(actors);
    }
    let entity = spawned.id();
    world.resource_mut::<ChunkManager>().insert(pos, entity);
    crate::entity::mob::persistence::restore_actors_of_chunk(world, entity);
    entity
}

/// A positive hit stays valid until this manager removes or replaces a mapping.
#[derive(Clone, Copy)]
struct LastChunk {
    epoch: u64,
    coords: (i32, i32),
    entity: Entity,
}

thread_local! {
    static LAST_CHUNK: Cell<Option<LastChunk>> = const { Cell::new(None) };
}

/// Distinguish managers, including one created at the address of a dropped world.
fn fresh_epoch() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Global resource for chunk entity management.
///
/// Provides O(1) lookup from chunk coordinates to ECS entity, and owns what
/// loading needs: the storage provider, the generator and its pool.
///
/// NOTE: Chunk data is stored in the ECS ChunkData component, not in this manager.
/// This manager only tracks the mapping from coordinates to entities.
#[derive(Resource)]
pub struct ChunkManager {
    /// Map from chunk coordinates to ECS entity.
    chunks: FxHashMap<(i32, i32), Entity>,
    epoch: u64,
    /// Residency and encoding changes since the last streaming pass.
    pub(super) changed: Vec<(i32, i32)>,
    /// World configuration for generation.
    world_config: WorldConfig,
    /// Optional world provider for loading chunks from disk.
    provider: Option<Arc<dyn WorldProvider>>,
    /// The server's blocks, when packs bring some ([`Self::set_added_blocks`]).
    added_blocks: Option<Arc<BlockRegistry>>,
    /// Generator pipeline for the configured world generator (shared with the pool).
    pipeline: Arc<ChunkPipeline>,
    /// Chunks that need viewers added once their entity is fully spawned/ready.
    pub pending_viewers: HashMap<(i32, i32), Vec<Entity>>,
    /// Generation pool (only for generators that are too expensive to run inline).
    generation_worker: Option<ChunkGenerationWorker>,
    /// The heights blocks can be at in this dimension.
    build: Range<i32>,
    /// Runtime that runs background loads (none outside a multi-thread
    /// runtime: tools and tests use a private one).
    runtime: Option<tokio::runtime::Handle>,
    /// The chunks of the world's ticking areas.
    areas: BTreeSet<(i32, i32)>,
    /// The chunks the game keeps beside them ([`Self::keep`]).
    kept: BTreeSet<(i32, i32)>,
    /// Both: they stay loaded and tick without a player.
    area_chunks: BTreeSet<(i32, i32)>,
    /// See [`Self::pearl_chunks`].
    pearl_chunks: BTreeSet<(i32, i32)>,
}

/// The current runtime, if background loads can run on it while the tick
/// blocks its thread: a current-thread runtime (`#[tokio::test]`) runs
/// nothing until the caller yields, which a ticking test never does.
fn background_runtime() -> Option<tokio::runtime::Handle> {
    tokio::runtime::Handle::try_current()
        .ok()
        .filter(|handle| handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
}

impl ChunkManager {
    /// Create a new chunk manager with the given world configuration.
    ///
    /// Generators that use the generation pool must be created inside a tokio runtime.
    pub fn new(world_config: WorldConfig) -> Self {
        Self::with_generator(world_config, world_config.generator.build())
    }

    pub(crate) fn with_generator(world_config: WorldConfig, generator: Arc<dyn Generator>) -> Self {
        let pipeline = Arc::new(ChunkPipeline::new(generator));
        let generation_worker = world_config.generator.uses_generation_pool().then(|| {
            ChunkGenerationWorker::spawn(generation_threads(world_config.generation_threads))
        });

        Self {
            chunks: FxHashMap::default(),
            epoch: fresh_epoch(),
            changed: Vec::new(),
            world_config,
            provider: None,
            added_blocks: None,
            pipeline,
            pending_viewers: HashMap::new(),
            generation_worker,
            build: Chunk::STORAGE,
            runtime: background_runtime(),
            areas: BTreeSet::new(),
            kept: BTreeSet::new(),
            area_chunks: BTreeSet::new(),
            pearl_chunks: BTreeSet::new(),
        }
    }

    /// The chunk manager of `dimension` beside this one's, with its
    /// `world_config` ([`WorldConfig::beside`]): it reads the same storage and
    /// shares the generation pool, and has no chunks yet.
    pub fn sibling(&self, dimension: Dimension, world_config: WorldConfig) -> Self {
        let pool = || {
            self.generation_worker.clone().unwrap_or_else(|| {
                ChunkGenerationWorker::spawn(generation_threads(world_config.generation_threads))
            })
        };
        Self {
            chunks: FxHashMap::default(),
            epoch: fresh_epoch(),
            changed: Vec::new(),
            provider: self.provider.clone(),
            added_blocks: self.added_blocks.clone(),
            pipeline: Arc::new(ChunkPipeline::new(
                world_config.generator.build_in(dimension),
            )),
            pending_viewers: HashMap::new(),
            generation_worker: world_config.generator.uses_generation_pool().then(pool),
            build: Chunk::STORAGE,
            runtime: self.runtime.clone(),
            areas: BTreeSet::new(),
            kept: BTreeSet::new(),
            area_chunks: BTreeSet::new(),
            pearl_chunks: BTreeSet::new(),
            world_config,
        }
    }

    /// Sets the heights blocks can be at. Chunks loaded or generated from now
    /// on are cut to them ([`Chunk::confine`]).
    pub fn set_build_range(&mut self, build: Range<i32>) {
        self.build = build;
    }

    /// The heights blocks can be at in this dimension.
    pub fn build_range(&self) -> Range<i32> {
        self.build.clone()
    }

    /// What the generation pool makes this dimension's chunks with.
    pub fn column_source(&self) -> ColumnSource {
        ColumnSource {
            dimension: self.world_config.dimension,
            pipeline: self.pipeline.clone(),
            bounds: self.world_config.bounds,
        }
    }

    /// The generator pipeline of this world.
    pub fn pipeline(&self) -> &Arc<ChunkPipeline> {
        &self.pipeline
    }

    /// Names the blocks of this server when packs bring some: the columns of a
    /// provider that is set afterwards have them. Without packs their blocks
    /// stay what the storage reader makes of them.
    pub(crate) fn set_added_blocks(&mut self, blocks: Arc<BlockRegistry>) {
        self.added_blocks = Some(blocks);
    }

    /// Set the world provider for chunk loading. Storage reads run on the
    /// current tokio runtime when it is multi-threaded.
    pub fn set_provider(&mut self, provider: Arc<dyn WorldProvider>) {
        self.provider = Some(match &self.added_blocks {
            Some(blocks) => Arc::new(DefinedBlocks::new(provider, Arc::clone(blocks))),
            None => provider,
        });
        if self.runtime.is_none() {
            self.runtime = background_runtime();
        }
    }

    /// Runtime for background loads, if the world lives inside one.
    pub fn runtime(&self) -> Option<&tokio::runtime::Handle> {
        self.runtime.as_ref()
    }

    /// Get a reference to the world provider.
    pub fn provider(&self) -> Option<Arc<dyn WorldProvider>> {
        self.provider.clone()
    }

    /// Get the dimension ID from world config.
    pub fn dimension(&self) -> i32 {
        self.world_config.dimension
    }

    /// Run the world as another dimension (tests).
    #[cfg(test)]
    pub fn set_dimension(&mut self, dimension: i32) {
        self.world_config.dimension = dimension;
    }

    /// The chunks the world's ticking areas, and what [`Self::keep`] was told,
    /// keep loaded and ticking.
    pub fn area_chunks(&self) -> &BTreeSet<(i32, i32)> {
        &self.area_chunks
    }

    /// Replaces the chunks the ticking areas keep. Chunks no longer among
    /// them unload like any chunk nobody views.
    pub(super) fn set_area_chunks(&mut self, chunks: BTreeSet<(i32, i32)>) {
        if self.areas != chunks {
            self.areas = chunks;
            self.area_chunks = &self.areas | &self.kept;
        }
    }

    /// Keeps `chunks` loaded and ticking as a ticking area would, in place of the
    /// ones of the last call: the arena of the dragon fight, the only caller.
    pub fn keep(&mut self, chunks: BTreeSet<(i32, i32)>) {
        if self.kept != chunks {
            self.kept = chunks;
            self.area_chunks = &self.areas | &self.kept;
        }
    }

    /// The chunks ender pearls fly in: they stay loaded, but do not tick.
    pub fn pearl_chunks(&self) -> &BTreeSet<(i32, i32)> {
        &self.pearl_chunks
    }

    /// Replaces the chunks pearls keep, as [`Self::set_area_chunks`] does.
    pub(crate) fn set_pearl_chunks(&mut self, chunks: BTreeSet<(i32, i32)>) {
        self.pearl_chunks = chunks;
    }

    /// Whether the chunk at `pos` stays loaded without a viewer.
    pub fn keeps(&self, pos: (i32, i32)) -> bool {
        self.area_chunks.contains(&pos) || self.pearl_chunks.contains(&pos)
    }

    /// Insert a chunk entity mapping.
    pub fn insert(&mut self, pos: ChunkPosition, entity: Entity) {
        if self.chunks.insert((pos.x, pos.z), entity).is_some() {
            self.epoch = fresh_epoch();
        }
        self.changed.push((pos.x, pos.z));
    }

    /// Remove a chunk entity mapping and return the entity if it existed.
    pub fn remove(&mut self, pos: &ChunkPosition) -> Option<Entity> {
        self.remove_by_coords(pos.x, pos.z)
    }

    /// Remove a chunk entity mapping by raw coordinates.
    pub fn remove_by_coords(&mut self, x: i32, z: i32) -> Option<Entity> {
        let entity = self.chunks.remove(&(x, z))?;
        self.epoch = fresh_epoch();
        self.changed.push((x, z));
        Some(entity)
    }

    /// Get the entity for a chunk position.
    pub fn get(&self, pos: &ChunkPosition) -> Option<Entity> {
        self.get_by_coords(pos.x, pos.z)
    }

    /// Get the entity for raw coordinates.
    pub fn get_by_coords(&self, x: i32, z: i32) -> Option<Entity> {
        let coords = (x, z);
        if let Some(last) = LAST_CHUNK.get()
            && last.epoch == self.epoch
            && last.coords == coords
        {
            return Some(last.entity);
        }
        let entity = *self.chunks.get(&coords)?;
        LAST_CHUNK.set(Some(LastChunk {
            epoch: self.epoch,
            coords,
            entity,
        }));
        Some(entity)
    }

    /// Check if a chunk exists.
    pub fn contains(&self, pos: &ChunkPosition) -> bool {
        self.contains_coords(pos.x, pos.z)
    }

    /// Check if a chunk exists by raw coordinates.
    pub fn contains_coords(&self, x: i32, z: i32) -> bool {
        self.chunks.contains_key(&(x, z))
    }

    /// Get number of loaded chunks.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// Check if no chunks are loaded.
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Iterate over all chunk positions and entities.
    pub fn iter(&self) -> impl Iterator<Item = ((i32, i32), Entity)> + '_ {
        self.chunks.iter().map(|(&k, &v)| (k, v))
    }

    /// Get all chunk positions.
    pub fn positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.keys().copied()
    }

    /// Get world configuration.
    pub fn world_config(&self) -> &WorldConfig {
        &self.world_config
    }

    /// Generate a new chunk at the given position (all air outside `world.bounds`).
    /// This creates the chunk data but doesn't spawn an ECS entity.
    pub fn generate_chunk(&self, x: i32, z: i32) -> Chunk {
        self.pipeline
            .generate_within(self.world_config.bounds, ChunkPos::new(x, z))
            .expect("chunk contains an unrepresentable native actor")
    }

    /// Load or generate a chunk column at the given position.
    ///
    /// Returns (column, was_loaded) where was_loaded indicates if the column
    /// was loaded from disk (true, with its stored actors) or newly generated
    /// (false).
    ///
    /// Only a storage miss generates terrain. A storage error is returned so
    /// the caller drops the request: generating would replace the stored
    /// column, and panicking would take down the tick thread.
    pub fn load_or_generate_chunk(&self, x: i32, z: i32) -> StorageResult<(ChunkColumn, bool)> {
        let pos = ChunkPos::new(x, z);
        let dim = self.world_config.dimension;

        // Try to load from provider if available
        if let Some(provider) = &self.provider {
            let provider = provider.clone();
            let column = block_on_storage(async move { provider.load_column(pos, dim).await })?;
            if let Some(mut column) = column {
                super::streaming::cut_stored(&mut column.chunk, &self.build);
                self.pipeline
                    .complete(self.world_config.bounds, &mut column.chunk);
                return Ok((column, true));
            }
        }

        // Fall through to generation
        let mut chunk = self.generate_chunk(x, z);
        chunk.confine(&self.build);
        let mut column = ChunkColumn::new(chunk);
        if let Some(provider) = &self.provider {
            let provider = provider.clone();
            column = block_on_storage(async move {
                crate::storage::people(&mut column, &*provider, dim).await?;
                Ok::<_, crate::storage::StorageError>(column)
            })?;
        }
        Ok((column, false))
    }

    /// Whether missing chunks are generated by the pool (expensive generators)
    /// rather than inline.
    pub fn has_generation_pool(&self) -> bool {
        self.generation_worker.is_some()
    }

    /// Worker threads of the generation pool (0 without one).
    pub fn generation_threads(&self) -> usize {
        self.generation_worker
            .as_ref()
            .map_or(0, ChunkGenerationWorker::threads)
    }

    /// The generation pool (expensive generators only). Storage misses are
    /// requested with no provider: the caller has already read storage.
    pub fn generation_pool(&self) -> Option<ChunkGenerationWorker> {
        self.generation_worker.clone()
    }
}

/// Extension trait for spawning chunk entities directly on World.
/// This is needed for synchronous chunk creation outside of ECS systems.
pub trait ChunkManagerWorldExt {
    /// Get or create a chunk entity synchronously.
    /// It spawns immediately, without deferral, and
    /// restores the chunk's stored actors before returning. A storage read
    /// error creates nothing and is returned.
    fn get_or_create_chunk(&mut self, x: i32, z: i32) -> StorageResult<Entity>;
}

impl ChunkManagerWorldExt for bevy_ecs::world::World {
    fn get_or_create_chunk(&mut self, x: i32, z: i32) -> StorageResult<Entity> {
        // Check if entity already exists
        {
            let chunk_manager = self
                .get_resource::<ChunkManager>()
                .expect("ChunkManager must exist");
            if let Some(entity) = chunk_manager.get_by_coords(x, z) {
                return Ok(entity);
            }
        }

        // A column still being written after an unload is read only once the
        // write is done; one whose write failed comes back as it was.
        let held = self
            .get_resource_mut::<ColumnLoads>()
            .and_then(|mut loads| {
                loads.wait_for_save((x, z));
                loads.take_held_at((x, z))
            });
        if let Some(held) = held {
            return Ok(spawn_held_column(self, held));
        }
        let (mut column, was_loaded) = self
            .get_resource::<ChunkManager>()
            .expect("ChunkManager must exist")
            .load_or_generate_chunk(x, z)?;
        let inhabitants = column.chunk.take_inhabitants();
        let pos = ChunkPosition::new(x, z);
        let (components, actors) = chunk_entity_components(pos, column, was_loaded);
        let mut spawned = self.spawn(components);
        if let Some(actors) = actors {
            spawned.insert(actors);
        }
        let entity = spawned.id();

        // Register in ChunkManager
        let mut chunk_manager = self
            .get_resource_mut::<ChunkManager>()
            .expect("ChunkManager must exist");
        chunk_manager.insert(pos, entity);

        crate::entity::mob::persistence::restore_actors_of_chunk(self, entity);
        if !was_loaded {
            crate::world::inhabitants::settle(self, entity, inhabitants);
        }
        Ok(entity)
    }
}

impl Default for ChunkManager {
    fn default() -> Self {
        Self::new(WorldConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::world::World;

    #[test]
    fn test_chunk_manager_insert_get() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();

        let mut manager = ChunkManager::new(WorldConfig::void_spawn_platform(1));
        let pos = ChunkPosition::new(1, 2);

        assert!(!manager.contains(&pos));
        manager.insert(pos, entity);
        assert!(manager.contains(&pos));
        assert_eq!(manager.get(&pos), Some(entity));
        assert_eq!(manager.get_by_coords(1, 2), Some(entity));
    }

    #[test]
    fn consecutive_lookups_follow_the_world_and_mapping() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let pos = ChunkPosition::new(-3, 0);
        let mut a = ChunkManager::default();
        let mut b = ChunkManager::default();
        a.insert(pos, first);
        b.insert(pos, second);
        assert_eq!(a.get(&pos), Some(first));
        assert_eq!(a.get_by_coords(-3, 0), Some(first));
        assert_eq!(b.get(&pos), Some(second));
        b.insert(pos, first);
        assert_eq!(b.get(&pos), Some(first));
        b.remove(&pos);
        assert_eq!(b.get(&pos), None);
        b.insert(pos, second);
        assert_eq!(b.get(&pos), Some(second));
    }

    #[test]
    fn test_chunk_manager_remove() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();

        let mut manager = ChunkManager::new(WorldConfig::void_spawn_platform(1));
        let pos = ChunkPosition::new(1, 2);

        manager.insert(pos, entity);
        assert_eq!(manager.remove(&pos), Some(entity));
        assert!(!manager.contains(&pos));
        assert_eq!(manager.remove(&pos), None);
    }

    /// Inline generation: chunks outside the bounds are air, inside they are terrain.
    #[test]
    fn inline_generation_is_air_outside_world_bounds() {
        let config = WorldConfig {
            bounds: crate::world::WorldBounds::Rect {
                min_x: -1,
                max_x: 0,
                min_z: 0,
                max_z: 2,
            },
            generator: crate::world::WorldGenerator::SuperFlat,
            ..WorldConfig::default()
        };
        let manager = ChunkManager::new(config);
        for (x, z, inside) in [(-1, 0, true), (0, 2, true), (1, 0, false), (0, -1, false)] {
            assert_eq!(
                manager.generate_chunk(x, z).highest_subchunk() == 0,
                !inside,
                "chunk ({x}, {z}) inside bounds: {inside}"
            );
        }
    }

    #[test]
    fn test_chunk_manager_iter() {
        let mut world = World::new();
        let e1 = world.spawn_empty().id();
        let e2 = world.spawn_empty().id();

        let mut manager = ChunkManager::new(WorldConfig::void_spawn_platform(1));
        manager.insert(ChunkPosition::new(0, 0), e1);
        manager.insert(ChunkPosition::new(1, 0), e2);

        let positions: Vec<_> = manager.positions().collect();
        assert_eq!(positions.len(), 2);
    }
}
