//! Chunk management systems for the ECS world.
//!
//! This module contains systems for:
//! - Processing chunk load queues (center-outward)
//! - Updating chunk viewers when players move
//! - Managing chunk unload with grace periods
//! - Keeping the chunks of ticking areas loaded and ticking without a player
//! - Sending chunk data to players
//! - Broadcasting block updates to viewers
//!
//! ## Performance Considerations
//! - Chunk ticking uses O(Players × SimDist²) not O(Chunks × Players)
//! - Player cleanup uses ChunkLoader's known set, not full world scan
//! - Publisher updates only sent on position/radius change, not per-chunk

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use tracing::{debug, error, trace, warn};

use crate::command::exec::TickingAreas;
use crate::entity::components::{ChunkRadius, Player, PlayerSession, Position};
use crate::entity::mob::persistence::{
    Unsaved, chunks_awaiting_mob_writes, restore_some_actors, snapshot_with, unload_mob,
    unsaved_chunks,
};
use crate::registry::block::BlockNetworkIds;
use crate::server::game::waits::Waits;
use crate::storage::ChunkColumn;
use crate::world::ecs::generation_worker::{Need, Rank};
use crate::world::ecs::manager::{chunk_entity_components, restore_held_columns};
use crate::world::ecs::streaming::{
    Admission, ChunkNetCache, ColumnLoads, EncodedColumn, LoadState, MAX_GENERATIONS_AHEAD,
    StreamStats, log_stream_stats,
};
use crate::world::ecs::{
    BlobCache, ChunkData, ChunkLoader, ChunkManager, ChunkPendingUnload, ChunkPosition, ChunkState,
    ChunkStateFlags, ChunkTickingState, ChunkViewers, PendingActorRestore, SaveInFlight,
};
use crate::world::inhabitants::{MovingIn, move_in};
use jolyne::valentine::types::BlockPos;
use jolyne::valentine::{
    McpePacket, NetworkChunkPublisherUpdatePacket, PlayStatusPacket, PlayStatusPacketStatus,
};

/// Configuration for chunk loading behavior.
#[derive(Resource, Debug, Clone)]
pub struct ChunkLoadConfig {
    /// Dimension ID for chunk packets.
    pub dimension: i32,
    /// Simulation distance in chunks.
    pub simulation_distance: i32,
    /// Grace period ticks before unloading chunks with no viewers.
    pub unload_grace_ticks: u32,
    /// Block state numbering of encoded sub-chunks.
    pub block_network_ids: BlockNetworkIds,
}

impl Default for ChunkLoadConfig {
    fn default() -> Self {
        Self {
            dimension: 0,
            simulation_distance: 6,
            unload_grace_ticks: 100,
            block_network_ids: BlockNetworkIds::Hashed,
        }
    }
}

impl ChunkLoadConfig {
    /// Create from ServerConfig.
    pub fn from_server_config(config: &crate::server::ServerConfig) -> Self {
        Self {
            dimension: config.world.dimension,
            simulation_distance: config.simulation_distance,
            unload_grace_ticks: config.chunk_unload_ticks,
            block_network_ids: config.block_network_ids,
        }
    }
}

// NOTE: PlayerDisconnecting marker has been removed.
// ChunkLoader now has an on_remove hook that automatically cleans up
// chunk viewers when the component is removed during entity despawn.
// See loader.rs for the implementation.

/// Component tracking the last publisher position sent to client.
/// Used to avoid spamming NetworkChunkPublisherUpdate.
#[derive(Component, Debug, Default)]
pub struct LastPublisherState {
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub radius: i32,
}

impl LastPublisherState {
    /// Whether the player has been sent a view. Players join with an empty
    /// view (jolyne sends no `NetworkChunkPublisherUpdate`), so no chunk may
    /// be sent before this view.
    pub fn published(&self) -> bool {
        self.radius != 0
    }
}

/// Marks a player whose join still owes `PlayStatus(PlayerSpawn)`: the
/// streamed spawn hands the player over at its `RequestChunkRadius`, and the
/// spawn status follows the view and the chunks of the player's first tick
/// (BDS order) without waiting for chunk generation.
#[derive(Component, Debug, Default)]
pub struct AwaitingSpawnStatus;

/// A player waiting for its spawn status, with what the status packets need.
type SpawnStatusPlayer = (
    Entity,
    &'static PlayerSession,
    &'static LastPublisherState,
    Option<&'static crate::entity::components::Health>,
    &'static crate::entity::components::PlayerName,
    &'static crate::entity::components::PlayerUuid,
    Option<&'static crate::command::exec::UnlockedRecipes>,
);

/// System: Send `PlayStatus(PlayerSpawn)` once, after this tick's publisher
/// update and chunks. The client then loads the terrain still streaming in
/// and sends `SetLocalPlayerAsInitialized` when it is ready.
///
/// BDS 1.26.51 sends `SetHealth` with the player's health right before it
/// (member join capture `00202-SetHealthPacket.bin`); it is the only time
/// BDS sends that packet, health changes travel in `UpdateAttributes`.
///
/// This is also where plugins learn of the join: `PlayerJoin` is queued
/// exactly once, when `AwaitingSpawnStatus` clears, so `on-player-join` never
/// runs while the client is still on the loading screen.
///
/// The player's unlocked recipes follow the spawn status (BDS lists them after
/// `PlayStatus(PlayerSpawn)` in the member join capture).
pub fn send_spawn_status(
    mut commands: Commands,
    players: Query<SpawnStatusPlayer, With<AwaitingSpawnStatus>>,
    mut events: Option<ResMut<crate::ecs::events::EventBuffer>>,
) {
    for (player_entity, session, publisher_state, health, name, uuid, unlocked) in players.iter() {
        if !publisher_state.published() {
            continue; // the view comes first
        }
        let health = health.cloned().unwrap_or_default();
        // [INFERENCE] Fractional health is truncated; BDS was measured at 20.
        session.send(McpePacket::from(jolyne::valentine::SetHealthPacket {
            health: health.current as i32,
        }));
        let spawned = session.send(McpePacket::from(PlayStatusPacket {
            status: PlayStatusPacketStatus::PlayerSpawn,
        }));
        if spawned {
            debug!(player = ?player_entity, "Sent PlayStatus(PlayerSpawn)");
            commands
                .entity(player_entity)
                .remove::<AwaitingSpawnStatus>();
            let unlocked = unlocked.cloned().unwrap_or_default();
            session.send(McpePacket::from(crate::command::exec::recipes_join_packet(
                &unlocked,
            )));
            if let Some(events) = events.as_mut() {
                events.push(crate::ecs::events::ServerEvent::PlayerJoin {
                    entity: player_entity,
                    player_id: uuid.0.to_string(),
                    username: name.0.clone(),
                });
            }
        } else {
            debug!(player = ?player_entity, "Failed to send PlayStatus(PlayerSpawn) (channel full or closed); retrying next tick");
        }
    }
}

/// System: Send `NetworkChunkPublisherUpdate` when a player's chunk or radius
/// changes, including the first tick after join. Runs before every system
/// that sends chunks, so the view always precedes its terrain.
#[allow(clippy::type_complexity)]
pub fn send_chunk_publisher_updates(
    mut players: Query<
        (
            Entity,
            &Position,
            &PlayerSession,
            &ChunkLoader,
            &mut LastPublisherState,
        ),
        // One that has just changed dimension is sent its old view once more
        // instead (`dimension::travel::exchange`).
        (
            With<Player>,
            Without<crate::dimension::travel::exchange::Landing>,
        ),
    >,
) {
    for (player_entity, position, session, loader, mut publisher_state) in players.iter_mut() {
        let chunk_x = (position.0.x.floor() as i32) >> 4;
        let chunk_z = (position.0.z.floor() as i32) >> 4;
        let publisher_radius = loader.radius().saturating_mul(16);
        if publisher_state.chunk_x == chunk_x
            && publisher_state.chunk_z == chunk_z
            && publisher_state.radius == publisher_radius
        {
            continue;
        }
        debug!(player=?player_entity, old_pos = ?(publisher_state.chunk_x, publisher_state.chunk_z), new_pos = ?(chunk_x, chunk_z), "View changed, sending NetworkChunkPublisherUpdate");
        let sent = session.send(McpePacket::from(NetworkChunkPublisherUpdatePacket {
            newpositionforview: BlockPos {
                x: position.0.x.floor() as i32,
                y: position.0.y.floor() as i32,
                z: position.0.z.floor() as i32,
            },
            newradiusforview: publisher_radius as u32,
            server_built_chunks_list: vec![],
        }));
        if !sent {
            debug!(player = ?player_entity, "Failed to send NetworkChunkPublisherUpdate (channel full or closed)");
            continue;
        }
        publisher_state.chunk_x = chunk_x;
        publisher_state.chunk_z = chunk_z;
        publisher_state.radius = publisher_radius;
    }
}

// NOTE: initialize_chunk_loaders has been removed.
//
// ChunkLoader and LastPublisherState are now included in PlayerBundle at spawn time.
// This eliminates archetype changes that occurred when these components were
// added by a system after the player entity was spawned.
//
// The initialization logic that was here is now in GameServer::spawn_player().

/// Apply movement and radius changes before publishing or streaming the view.
pub fn update_chunk_loaders(
    chunk_manager: Res<ChunkManager>,
    mut players: Query<(Entity, &Position, &ChunkRadius, &mut ChunkLoader), With<Player>>,
    mut chunks: Query<&mut ChunkViewers>,
) {
    for (player_entity, position, radius, mut loader) in players.iter_mut() {
        loader.observe_position(position.0.x, position.0.z);
        let chunk_x = (position.0.x / 16.0).floor() as i32;
        let chunk_z = (position.0.z / 16.0).floor() as i32;
        let current_pos = loader.position();

        trace!(
            player = ?player_entity,
            player_chunk = ?(chunk_x, chunk_z),
            loader_chunk = ?current_pos,
            "Update chunk loaders - checking position"
        );

        if current_pos == (chunk_x, chunk_z) && loader.radius() == radius.0 {
            continue;
        }

        let evicted = loader.set_view((chunk_x, chunk_z), radius.0);
        for (ex, ez) in &evicted {
            if let Some(chunk_entity) = chunk_manager.get_by_coords(*ex, *ez)
                && let Ok(mut viewers) = chunks.get_mut(chunk_entity)
            {
                viewers.remove(player_entity);

                trace!(
                    player = ?player_entity,
                    chunk = ?(ex, ez),
                    remaining_viewers = viewers.len(),
                    "Player left chunk view"
                );
            }
        }

        // NOTE: Don't update publisher_state here - send_chunk_publisher_updates
        // detects the change and sends the NetworkChunkPublisherUpdate

        trace!(
            player = ?player_entity,
            from = ?current_pos,
            to = ?(chunk_x, chunk_z),
            pending = loader.queue_len(),
            evicted = evicted.len(),
            radius = loader.radius(),
            "Player view changed - queuing new chunks"
        );
    }
}

/// System: takes over the chunks of the world's ticking areas whenever the
/// areas change (`/tickingarea`, or the level data of a world that loaded).
/// [`stream_chunks`] loads them, the unload systems leave them alone and
/// [`update_chunk_ticking`] ticks them, all without a player.
pub fn update_ticking_areas(areas: Option<Res<TickingAreas>>, mut manager: ResMut<ChunkManager>) {
    if let Some(areas) = areas
        && areas.is_changed()
    {
        let chunks = areas.kept_chunks(manager.dimension()).collect();
        manager.set_area_chunks(chunks);
    }
}

// =============================================================================
// Streaming (see `streaming.rs` for the stages)
// =============================================================================

/// Spawns a loaded column with its encoding if a view requested it. A column the
/// world already has (created synchronously meanwhile) is dropped.
fn spawn_column(
    commands: &mut Commands,
    manager: &mut ChunkManager,
    pos: (i32, i32),
    mut column: ChunkColumn,
    encoded: Option<Arc<EncodedColumn>>,
    stored: bool,
) {
    if manager.contains_coords(pos.0, pos.1) {
        return;
    }
    let inhabitants = column.chunk.take_inhabitants();
    let position = ChunkPosition::new(pos.0, pos.1);
    let (mut components, actors) = chunk_entity_components(position, column, stored);
    if let Some(encoded) = encoded {
        components.6 = ChunkNetCache::new(encoded);
    }
    let mut spawned = commands.spawn(components);
    // Stored actors are restored by `restore_loaded_chunk_actors`.
    if let Some(actors) = actors {
        spawned.insert(actors);
    }
    if !stored && !inhabitants.is_empty() {
        spawned.insert(MovingIn(inhabitants));
    }
    let entity = spawned.id();
    manager.insert(position, entity);
}

/// System: turns finished background loads into chunk entities, within
/// [`super::streaming::SPAWN_BUDGET`], installs finished re-encodings of edited chunks, and puts
/// back columns whose unload write failed. A column that failed to load leaves
/// every queue (it is requested again only when the view is rebuilt), never
/// replaced by generated terrain.
pub fn apply_loaded_columns(
    mut commands: Commands,
    mut manager: ResMut<ChunkManager>,
    mut loads: ResMut<ColumnLoads>,
    mut loaders: Query<&mut ChunkLoader>,
    mut caches: Query<&mut ChunkNetCache>,
) {
    let started = Instant::now();
    #[cfg(test)]
    loads.wait_for_terrain(manager.provider().is_some());
    let drained = loads.drain(manager.dimension());
    for (pos, revision) in drained.failed_encodes {
        if let Some(entity) = manager.get_by_coords(pos.0, pos.1)
            && let Ok(mut cache) = caches.get_mut(entity)
        {
            cache.retry(revision);
            manager.changed.push(pos);
        }
    }
    for (pos, encoded) in drained.reencoded {
        if let Some(entity) = manager.get_by_coords(pos.0, pos.1)
            && let Ok(mut cache) = caches.get_mut(entity)
        {
            cache.install(encoded);
            manager.changed.push(pos);
        }
    }
    #[cfg(test)]
    let wait = loads.waits.on();
    for loaded in loads.ready_to_spawn(|| {
        #[cfg(test)]
        if wait {
            return Duration::ZERO;
        }
        started.elapsed()
    }) {
        spawn_column(
            &mut commands,
            &mut manager,
            loaded.pos,
            loaded.column,
            loaded.encoded,
            loaded.stored,
        );
    }
    if !drained.failed.is_empty() {
        for mut loader in loaders.iter_mut() {
            for &pos in &drained.failed {
                loader.dequeue(pos);
            }
        }
    }
    if !drained.retry.is_empty() {
        for mut loader in loaders.iter_mut() {
            for &pos in &drained.retry {
                loader.requeue(pos);
            }
        }
    }
    if !drained.held.is_empty() {
        let held = drained.held;
        commands.queue(move |world: &mut World| restore_held_columns(world, held));
    }
}

/// Reserve session room before offering a blob, since the cache records it as sent.
fn send_column(
    room: tokio::sync::mpsc::Permit<'_, crate::network::outbound::Outbound>,
    loader: &mut ChunkLoader,
    cache: Option<&mut BlobCache>,
    encoded: &EncodedColumn,
    pos: (i32, i32),
    dimension: i32,
    now: Instant,
) {
    let by_id = cache.is_some_and(|cache| cache.offer(encoded.biome_blob(), now));
    let packet = if by_id {
        encoded.cached_level_chunk(pos.0, pos.1, dimension)
    } else {
        encoded.level_chunk(pos.0, pos.1, dimension)
    };
    room.send(McpePacket::from(packet).into());
    loader
        .window_mut()
        .sent(pos, encoded.highest_subchunk() > 0, now);
    loader.mark_loaded(pos.0, pos.1);
}

/// System: streams every player's view.
///
/// Walks each player's queue in priority order and sends the columns that are
/// in memory and encoded while the player's
/// [`SendWindow`](super::streaming::SendWindow) has room (unacknowledged
/// columns, and the transport's queue below the byte budget; the answers
/// carrying the terrain are bounded when they are queued, in
/// `apply_chunk_requests`); there is no per-tick cap, and the first column
/// that does not fit ends the player's sending for the tick so the order
/// holds. Columns not in memory are collected as loads (storage
/// reads, or generation for worlds without storage) and generation requests,
/// and the nearest wishes are started first, rotating players on ties
/// across ticks, up to [`super::streaming::MAX_STORAGE_READS`] loads and
/// [`MAX_GENERATIONS_AHEAD`] generated columns. What the
/// views leave of those budgets loads the columns each moving player reaches
/// next ([`ChunkLoader::prefetch`]), so they are in memory when they enter
/// the view, and what the players leave loads the ticking areas' chunks.
/// The columns that still wait for a generation worker are then ranked again,
/// and those that left every view are given up ([`ColumnLoads::rank`]).
/// Nothing is read, generated or encoded on the tick: an edited chunk is
/// copied and encoded in the background, and sent once that finished.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn stream_chunks(
    mut commands: Commands,
    config: Res<ChunkLoadConfig>,
    mut manager: ResMut<ChunkManager>,
    mut loads: ResMut<ColumnLoads>,
    stats: Res<StreamStats>,
    mut players: Query<
        (
            Entity,
            &PlayerSession,
            &mut ChunkLoader,
            &LastPublisherState,
            Option<&mut BlobCache>,
        ),
        With<Player>,
    >,
    mut chunks: Query<(&ChunkData, Option<&mut ChunkNetCache>)>,
    mut pending_viewers: Local<Vec<((i32, i32), Entity)>>,
    mut ticks: Local<u32>,
    mut view_turns: Local<[usize; 2]>,
    mut ahead_turns: Local<[usize; 2]>,
) {
    let now = Instant::now();
    let ids = config.block_network_ids;
    let has_storage = manager.provider().is_some();
    let has_pool = manager.has_generation_pool();
    // Worlds with storage read every column first; worlds without storage
    // and a cheap generator generate it in the background the same way.
    let loads_first = has_storage || !has_pool;
    let budget = LoadBudget {
        reads: if loads_first {
            loads.available_reads()
        } else {
            0
        },
        generations: if has_pool {
            MAX_GENERATIONS_AHEAD.saturating_sub(loads.generations_ahead())
        } else {
            0
        },
        loads_first,
    };
    // Per player, nearest first: columns to load and columns to generate, for
    // the view, then ahead of it.
    let mut wishes: Vec<Wish> = Vec::new();
    let mut prefetches: Vec<Wish> = Vec::new();

    for (player, session, mut loader, publisher, mut cache) in players.iter_mut() {
        loader.index_work(&manager, &loads);
        // `send_chunk_publisher_updates` ran first; terrain waits for the view.
        if !publisher.published() {
            continue;
        }
        let unacked = loader.window_mut().expire(now);
        if unacked > 0 {
            stats.unacked.fetch_add(unacked as u64, Ordering::Relaxed);
        }
        let transport_queued = session.transport_queued_bytes();
        stats.record_queue(transport_queued);
        let started = Instant::now();
        let mut cursor = 0;
        let mut sent = 0;
        while loader.has_encoding_room()
            && let Some(pos) = loader.load_queue.next_resident(&mut cursor)
        {
            if !loader.window_mut().may_send(transport_queued, now) {
                break;
            }
            let Some(room) = session.reserve() else {
                break;
            };
            if let Some(entity) = manager.get_by_coords(pos.0, pos.1) {
                // Spawned by this tick's loads only once commands apply.
                let Ok((data, net_cache)) = chunks.get_mut(entity) else {
                    continue;
                };
                // Being encoded: it goes out once the encoding finished.
                let Some(encoded) = current_encoding(
                    &mut commands,
                    entity,
                    pos,
                    &data.inner,
                    net_cache,
                    &mut loads,
                    manager.runtime(),
                    ids,
                    &stats,
                ) else {
                    loader.wait_for_encoding(pos);
                    continue;
                };
                send_column(
                    room,
                    &mut loader,
                    cache.as_deref_mut(),
                    &encoded,
                    pos,
                    config.dimension,
                    now,
                );
                sent += 1;
                pending_viewers.push((pos, player));
            }
        }
        if sent != 0 {
            stats.sent.record_many(sent, started.elapsed());
        }
        wishes.push(Wish::for_view(&loader, &budget));
        // Columns about to enter the view are loaded (not sent) with what
        // the view leaves of the budgets.
        let mut prefetch = Wish {
            center: loader.position(),
            ..Wish::default()
        };
        for pos in loader.prefetch() {
            if prefetch.is_full(&budget) {
                break;
            }
            if !manager.contains_coords(pos.0, pos.1) {
                prefetch.want(pos, loads.state(pos), &budget);
            }
        }
        prefetches.push(prefetch);
    }
    manager.changed.clear();
    loads.changed.clear();
    for (pos, player) in pending_viewers.drain(..) {
        manager.pending_viewers.entry(pos).or_default().push(player);
    }
    // What the game waits for comes first, or full views would hold it up.
    let mut requested = Wish::default();
    for (pos, state) in loads.requests(&manager) {
        requested.want(pos, state, &budget);
    }
    let mut start = |wishes: &[Wish], turns: &mut [usize; 2], ids, budget| {
        start_loads(&manager, &mut loads, &stats, ids, wishes, turns, budget)
    };
    let left = start(&[requested], &mut [0; 2], None, budget);
    let left = start(&wishes, &mut view_turns, Some(ids), left);
    let left = start(&prefetches, &mut ahead_turns, None, left);
    let areas = area_wish(&manager, &loads, &left);
    start_loads(
        &manager,
        &mut loads,
        &stats,
        None,
        &[areas],
        &mut [0; 2],
        left,
    );
    loads.rank(&manager, |pos| {
        let loaders = players.iter().map(|(_, _, loader, ..)| loader);
        let nearest = loaders.filter_map(|loader| loader.rank(pos)).min();
        nearest.or_else(|| {
            let kept = manager.keeps(pos);
            kept.then(|| Rank::new(Need::Kept, (0.0, 0.0), pos))
        })
    });

    // Now and then, forget storage misses and failed loads no player and no
    // ticking area wants.
    *ticks += 1;
    if (*ticks).is_multiple_of(200) {
        loads.forget_unwanted(|pos| {
            manager.keeps(pos)
                || players
                    .iter()
                    .any(|(_, _, loader, ..)| loader.wants_load(pos))
        });
    }
}

/// The chunks of the ticking areas and of the pearls that are not in memory, as
/// far as the `budget` the players left goes.
fn area_wish(manager: &ChunkManager, loads: &ColumnLoads, budget: &LoadBudget) -> Wish {
    let mut wish = Wish::default();
    for &pos in manager.area_chunks().iter().chain(manager.pearl_chunks()) {
        if wish.is_full(budget) {
            break;
        }
        if !manager.contains_coords(pos.0, pos.1) {
            wish.want(pos, loads.state(pos), budget);
        }
    }
    wish
}

/// The encoding of a chunk entity's current contents, or `None` while it is
/// being encoded in the background. A chunk spawned without a cache (tools and
/// tests) gets one.
#[allow(clippy::too_many_arguments)]
fn current_encoding(
    commands: &mut Commands,
    entity: Entity,
    pos: (i32, i32),
    chunk: &crate::world::Chunk,
    cache: Option<Mut<ChunkNetCache>>,
    loads: &mut ColumnLoads,
    runtime: Option<&tokio::runtime::Handle>,
    ids: BlockNetworkIds,
    stats: &StreamStats,
) -> Option<Arc<EncodedColumn>> {
    match cache {
        Some(mut cache) => cache.current(pos, chunk, loads, runtime, ids, stats),
        None => {
            let mut cache = ChunkNetCache::default();
            let encoded = cache.current(pos, chunk, loads, runtime, ids, stats);
            commands.entity(entity).insert(cache);
            encoded
        }
    }
}

/// What this tick may still start: storage reads (or background generation
/// for worlds that load first) and pool generations.
#[derive(Debug, Clone, Copy)]
struct LoadBudget {
    reads: usize,
    generations: usize,
    /// Worlds with storage, or without a generation pool, read (or generate
    /// in the background) every column first; the pool gets storage misses.
    loads_first: bool,
}

/// One player's wished loads, nearest first, within a [`LoadBudget`].
#[derive(Debug, Default)]
struct Wish {
    center: (i32, i32),
    lookahead: (f32, f32),
    reads: Vec<(i32, i32)>,
    generations: Vec<(i32, i32)>,
}

impl Wish {
    /// A storage-backed pool can have free generation slots but no misses yet.
    fn for_view(loader: &ChunkLoader, budget: &LoadBudget) -> Self {
        let queue = &loader.load_queue;
        let view = Self {
            center: loader.position(),
            lookahead: queue.lookahead,
            ..Self::default()
        };
        if budget.loads_first {
            Self {
                reads: queue.unasked().take(budget.reads).collect(),
                generations: queue.misses().take(budget.generations).collect(),
                ..view
            }
        } else {
            Self {
                generations: queue
                    .unasked_or_missing()
                    .take(budget.generations)
                    .collect(),
                ..view
            }
        }
    }

    /// Whether no more of either kind fits the budget.
    fn is_full(&self, budget: &LoadBudget) -> bool {
        self.reads.len() >= budget.reads && self.generations.len() >= budget.generations
    }

    /// Wishes for `pos`, which is not in memory, given its load state: a
    /// storage miss (or, in a pool world without storage, a column not yet
    /// asked for) is generated; any other column not yet asked for is read.
    fn want(&mut self, pos: (i32, i32), state: Option<LoadState>, budget: &LoadBudget) {
        let generate = match state {
            Some(LoadState::Missing) => true,
            None => !budget.loads_first,
            Some(_) => return,
        };
        if generate {
            if self.generations.len() < budget.generations {
                self.generations.push(pos);
            }
        } else if self.reads.len() < budget.reads {
            self.reads.push(pos);
        }
    }
}

/// Merge one head per player. Each equal-distance successor waits a round.
fn admit(
    wishes: &[Wish],
    columns: fn(&Wish) -> &[(i32, i32)],
    next: &mut usize,
    slots: &mut usize,
    mut start: impl FnMut((i32, i32)) -> bool,
) {
    if *slots == 0 || wishes.is_empty() {
        return;
    }
    let first = *next % wishes.len();
    let candidate = |turn: usize, index: usize| {
        let player = (first + turn) % wishes.len();
        let wish = &wishes[player];
        let &(x, z) = columns(wish).get(index)?;
        let (dx, dz) = (x - wish.center.0, z - wish.center.1);
        let (near, ahead) = ChunkLoader::priority(dx, dz, wish.lookahead);
        Some(Reverse((
            [near.to_bits(), ahead.to_bits()],
            turn,
            index,
            (x, z),
        )))
    };
    let mut heads: BinaryHeap<_> = (0..wishes.len())
        .filter_map(|turn| candidate(turn, 0))
        .collect();
    while let Some(Reverse((distance, turn, index, pos))) = heads.pop() {
        if start(pos) {
            // Only a tie spends a player's turn.
            if heads
                .peek()
                .is_some_and(|Reverse((other, ..))| *other == distance)
            {
                *next = (first + turn + 1) % wishes.len();
            }
            *slots -= 1;
            if *slots == 0 {
                break;
            }
        }
        if let Some(head) = candidate(turn + wishes.len(), index + 1) {
            heads.push(head);
        }
    }
}

/// Reads and generations refill independently, even when one is stalled.
fn start_loads(
    manager: &ChunkManager,
    loads: &mut ColumnLoads,
    stats: &StreamStats,
    ids: Option<BlockNetworkIds>,
    wishes: &[Wish],
    [read, generate]: &mut [usize; 2],
    mut budget: LoadBudget,
) -> LoadBudget {
    admit(
        wishes,
        |wish| &wish.reads,
        read,
        &mut budget.reads,
        |pos| {
            if loads.state(pos).is_some() || manager.contains_coords(pos.0, pos.1) {
                return false;
            }
            loads.start_read(pos, manager, ids, stats);
            true
        },
    );
    admit(
        wishes,
        |wish| &wish.generations,
        generate,
        &mut budget.generations,
        |pos| {
            matches!(loads.state(pos), None | Some(LoadState::Missing))
                && !manager.contains_coords(pos.0, pos.1)
                && loads.start_generation(pos, manager, ids, stats) == Admission::Queued
        },
    );
    budget
}

/// Where a column asked for with [`request_column`] is; the greater of two
/// is what waiting for both comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColumnRequest {
    /// In memory.
    Loaded,
    /// Being read or generated: ask again next tick.
    Loading,
    /// It cannot be read (logged by [`ColumnLoads::drain`]).
    Failed,
}

/// Asks for the column at `pos` outside every player's view, for code that
/// must read its blocks. The load runs in the background like the views' own;
/// the column then stays in memory for the unload grace period
/// ([`ChunkLoadConfig::unload_grace_ticks`]). A world without chunks has
/// nothing to wait for.
pub fn request_column(world: &mut World, pos: (i32, i32)) -> ColumnRequest {
    if world
        .get_resource::<ChunkManager>()
        .is_none_or(|manager| manager.contains_coords(pos.0, pos.1))
    {
        return ColumnRequest::Loaded;
    }
    let stats = world.resource::<StreamStats>().clone();
    world.resource_scope(|world, mut loads: Mut<ColumnLoads>| {
        let manager = world.resource::<ChunkManager>();
        match loads.state(pos) {
            None if loads.available_reads() > 0 => loads.start_read(pos, manager, None, &stats),
            Some(LoadState::Missing) => {
                // Without room it stays missing, and the tick asks for it first.
                let admission = loads.start_generation(pos, manager, None, &stats);
                if admission == Admission::Unavailable {
                    return ColumnRequest::Failed;
                }
            }
            Some(LoadState::Failed) => return ColumnRequest::Failed,
            None
            | Some(
                LoadState::Reading
                | LoadState::Generating
                | LoadState::Ready
                | LoadState::Saving
                | LoadState::Held,
            ) => {}
        }
        loads.request(pos);
        ColumnRequest::Loading
    })
}

/// System: Handle ChunkRadius changes.
/// When a player's chunk radius changes, update their loader; the publisher
/// update follows from the loader's new radius.
#[allow(clippy::type_complexity)]
pub fn handle_radius_changes(
    chunk_manager: Res<ChunkManager>,
    mut players: Query<
        (Entity, &ChunkRadius, &mut ChunkLoader),
        (With<Player>, Changed<ChunkRadius>),
    >,
    mut chunks: Query<&mut ChunkViewers>,
) {
    for (player, radius, mut loader) in players.iter_mut() {
        if loader.radius() != radius.0 {
            let evicted = loader.set_radius(radius.0);
            for (x, z) in &evicted {
                if let Some(chunk) = chunk_manager.get_by_coords(*x, *z)
                    && let Ok(mut viewers) = chunks.get_mut(chunk)
                {
                    viewers.remove(player);
                }
            }

            trace!(
                new_radius = radius.0,
                evicted_count = evicted.len(),
                "Player chunk radius changed"
            );
        }
    }
}

/// System: Schedule chunks for unload when they have no viewers and are in no
/// ticking area. Adds ChunkPendingUnload with grace period.
#[allow(clippy::type_complexity)]
pub fn schedule_chunk_unloads(
    mut commands: Commands,
    config: Res<ChunkLoadConfig>,
    manager: Res<ChunkManager>,
    loaders: Query<&ChunkLoader>,
    mut unsent: Local<rustc_hash::FxHashSet<(i32, i32)>>,
    mut chunks: Query<
        (
            Entity,
            &ChunkPosition,
            &ChunkViewers,
            Has<ChunkPendingUnload>,
            Option<&mut ChunkNetCache>,
        ),
        With<ChunkState>,
    >,
) {
    // Only build the index when a viewerless column has bytes to reclaim.
    let demand = std::cell::LazyCell::new(move || {
        unsent.clear();
        unsent.extend(loaders.iter().flat_map(|loader| loader.load_queue.unsent()));
        unsent
    });
    for (entity, pos, viewers, unloading, cache) in &mut chunks {
        if !viewers.is_empty() || manager.pending_viewers.contains_key(&pos.as_tuple()) {
            continue;
        }
        if let Some(mut cache) = cache
            && cache.is_resident()
            && !demand.contains(&pos.as_tuple())
        {
            *cache = ChunkNetCache::default();
        }
        if !unloading && !manager.keeps(pos.as_tuple()) {
            commands
                .entity(entity)
                .insert(ChunkPendingUnload::new(config.unload_grace_ticks));

            trace!(
                chunk = ?(pos.x, pos.z),
                grace_ticks = config.unload_grace_ticks,
                "Chunk scheduled for unload"
            );
        }
    }
}

/// System: Cancel chunk unload if viewers return or a ticking area covers it.
pub fn cancel_chunk_unloads(
    mut commands: Commands,
    manager: Res<ChunkManager>,
    chunks: Query<(Entity, &ChunkPosition, &ChunkViewers), With<ChunkPendingUnload>>,
) {
    for (entity, pos, viewers) in chunks.iter() {
        if !viewers.is_empty()
            || manager.pending_viewers.contains_key(&pos.as_tuple())
            || manager.keeps(pos.as_tuple())
        {
            commands.entity(entity).remove::<ChunkPendingUnload>();

            trace!(
                chunk = ?(pos.x, pos.z),
                viewers = viewers.len(),
                "Chunk unload cancelled - viewers returned or a ticking area covers it"
            );
        }
    }
}

/// Rate limit for the summary of chunks held in memory because their save
/// before unload failed: one line when the first chunk is held, then at most
/// one per [`Self::INTERVAL_TICKS`] while any stay held.
#[derive(Resource, Debug, Default)]
pub struct HeldChunkReport {
    ticks_until_next: u32,
}

impl HeldChunkReport {
    /// 30 seconds at 20 TPS.
    pub const INTERVAL_TICKS: u32 = 600;
    /// From this many held chunks the summary is an error, not a warning.
    pub const ERROR_THRESHOLD: usize = 64;

    /// Advance one tick with `held` chunks held; true when a summary is due.
    pub fn due(&mut self, held: usize) -> bool {
        if held == 0 {
            // The next incident is reported as soon as it starts.
            self.ticks_until_next = 0;
            return false;
        }
        if self.ticks_until_next == 0 {
            self.ticks_until_next = Self::INTERVAL_TICKS;
            true
        } else {
            self.ticks_until_next -= 1;
            false
        }
    }
}

/// While present, no unloading chunk is written, so that a backup can copy the
/// world's files (`/save hold`). Chunks that changed or hold mobs stay loaded
/// past their grace period. The others unload, also the generated ones nobody
/// touched ([`discard_untouched`]): players who explore leave thousands of
/// those behind in a minute.
#[derive(Resource, Debug, Default)]
pub struct UnloadWritesPaused {
    /// Expired chunks kept in memory by the pause as of the last tick, over
    /// all dimensions.
    pub waiting: usize,
}

/// Tick time spent unloading expired chunks at most; chunks left over stay
/// expired and unload on the next ticks.
const UNLOAD_BUDGET: Duration = Duration::from_millis(4);
/// Expired chunks unloaded together (one pass over the mobs per batch).
const UNLOAD_BATCH: usize = 16;
/// Unloads stop while this many writes are in flight. Each write holds a
/// blocking-pool thread for its storage write, which can stall for a while
/// when storage compacts; storage reads (and so generation of fresh terrain,
/// which starts with a read) share that pool, so writes must never take all
/// of it. Expired chunks wait in memory until the writes catch up.
const MAX_SAVES_IN_FLIGHT: usize = 64;

/// System: Process pending chunk unloads.
/// Ticks down grace periods. An expired chunk is written in the background
/// together with the mobs standing in it (when anything changed), and the mobs
/// and the chunk are removed from the world; the column is not read again
/// until the write finished. Unloading stops for the tick after
/// [`UNLOAD_BUDGET`], or while [`MAX_SAVES_IN_FLIGHT`] writes are pending;
/// [`UnloadWritesPaused`] keeps the chunks that changed, and a chunk in which
/// something may have changed hands waits for the next autosave
/// ([`crate::server::autosave::wait_for_pass`]). If a write fails
/// the column comes back with its edits and mobs (see
/// [`ColumnLoads::take_held`]) and its unload is retried with an exponential
/// backoff per chunk (see [`ChunkPendingUnload::after_failed_save`]); one
/// rate-limited summary reports how many chunks are held (see
/// [`HeldChunkReport`]).
pub fn process_chunk_unloads(world: &mut World) {
    let started = Instant::now();
    // A chunk an autosave is writing, or that a mob it is writing walked
    // into, waits for that write (see `SaveInFlight`).
    let awaiting = chunks_awaiting_mob_writes(world);
    let mut pending = world
        .query_filtered::<(Entity, &ChunkPosition, &mut ChunkPendingUnload), Without<SaveInFlight>>(
        );
    let mut expired: Vec<Entity> = pending
        .iter_mut(world)
        .filter_map(|(entity, pos, mut grace)| {
            (grace.tick() && !awaiting.contains(&pos.as_tuple())).then_some(entity)
        })
        .collect();
    // Nothing but chunks leaves the world here: one reckoning does for all of them.
    let mut waits = None;
    let paused = world.contains_resource::<UnloadWritesPaused>();
    if paused {
        let unsaved: HashSet<Entity> = if expired.is_empty() {
            HashSet::new()
        } else {
            let waits = waits.insert(Waits::reckon(world));
            unsaved_chunks(world, waits)
                .into_iter()
                .filter(|&(_, why)| why != Unsaved::Untouched)
                .map(|(chunk, _)| chunk)
                .collect()
        };
        let before = expired.len();
        expired.retain(|chunk| !unsaved.contains(chunk));
        let waiting = before - expired.len();
        // The home ticks first; the other dimensions add theirs.
        let counts_first = crate::dimension::is_home(world);
        let mut pause = world.resource_mut::<UnloadWritesPaused>();
        pause.waiting = waiting + if counts_first { 0 } else { pause.waiting };
    } else if !expired.is_empty() {
        let waiting = crate::server::autosave::wait_for_pass(world, &expired);
        expired.retain(|chunk| !waiting.contains(chunk));
    }
    for batch in expired.chunks(UNLOAD_BATCH) {
        if started.elapsed() >= UNLOAD_BUDGET
            || world.resource::<ColumnLoads>().saves_in_flight() >= MAX_SAVES_IN_FLIGHT
        {
            break;
        }
        if paused {
            discard_untouched(world, batch);
        }
        let waits = waits.get_or_insert_with(|| Waits::reckon(world));
        unload_expired_chunks(world, batch, waits);
    }
    report_held_chunks(world);
}

/// Makes `chunks`, which hold no mobs, unload without a write if they are as
/// the generator made them: it makes the same terrain again. What it rolled
/// for them besides, the first animals, is rolled again.
fn discard_untouched(world: &mut World, chunks: &[Entity]) {
    for &chunk in chunks {
        if let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk)
            && flags.is_untouched()
        {
            flags.clear_dirty();
        }
    }
}

/// Count held chunks and log the rate-limited summary when one is due.
fn report_held_chunks(world: &mut World) {
    let held = world
        .query::<&ChunkPendingUnload>()
        .iter(world)
        .filter(|pending| pending.is_held())
        .count();
    let due = world
        .get_resource_or_insert_with(HeldChunkReport::default)
        .due(held);
    if !due {
        return;
    }
    if held >= HeldChunkReport::ERROR_THRESHOLD {
        error!(
            held,
            "{held} chunks held in memory awaiting save; storage writes are failing and memory use grows with every chunk left"
        );
    } else {
        warn!(
            held,
            "{held} chunks held in memory awaiting save; storage writes are failing"
        );
    }
}

/// Start writing the chunks whose grace period ran out and remove them (and
/// their mobs) from the world.
fn unload_expired_chunks(world: &mut World, expired: &[Entity], waits: &Waits) {
    let failed_saves: HashMap<Entity, u32> = expired
        .iter()
        .filter_map(|&chunk| Some((chunk, world.get::<ChunkPendingUnload>(chunk)?.failed_saves)))
        .collect();
    for snapshot in snapshot_with(world, expired, true, waits) {
        let pos = snapshot.pos;
        if let Some(column) = snapshot.column {
            let failed = failed_saves.get(&snapshot.chunk).copied().unwrap_or(0);
            world.resource_scope(|world, mut loads: Mut<ColumnLoads>| {
                loads.start_save(
                    (pos.x, pos.z),
                    column,
                    failed,
                    crate::server::game::maps::without_record(world),
                    world.resource::<ChunkManager>(),
                );
            });
        }
        for mob in snapshot.mobs {
            unload_mob(world, mob);
        }
        world
            .resource_mut::<ChunkManager>()
            .remove_by_coords(pos.x, pos.z);
        world.despawn(snapshot.chunk);
        debug!(chunk = ?(pos.x, pos.z), "Chunk unloaded");
    }
}

/// Tick time spent restoring the stored actors of loaded chunks at most.
const RESTORE_BUDGET: Duration = Duration::from_millis(4);
/// Stored actors of one chunk restored in a tick at most. A farm can leave
/// thousands of items in one.
const MAX_RESTORED_PER_CHUNK: usize = 128;

/// System: restores the actors stored with chunks that loaded, chunk by chunk
/// and at most [`MAX_RESTORED_PER_CHUNK`] of each, until [`RESTORE_BUDGET`] is
/// spent; the rest follow on the next ticks.
pub fn restore_loaded_chunk_actors(world: &mut World) {
    let started = Instant::now();
    let mut pending = world.query_filtered::<Entity, With<PendingActorRestore>>();
    let chunks: Vec<Entity> = pending.iter(world).collect();
    for chunk in chunks {
        if started.elapsed() >= RESTORE_BUDGET {
            break;
        }
        restore_some_actors(world, chunk, MAX_RESTORED_PER_CHUNK);
    }
}

/// System: Flush pending viewers from ChunkManager to ECS components.
/// Ensures that even if a chunk was just spawned, its viewers are eventually synchronized.
/// That is a tick after the chunk was sent: who left, or flew past it, meanwhile is no
/// viewer, and nothing would ever take it off the chunk, which stayed loaded for good.
pub fn flush_pending_viewers(
    mut chunk_manager: ResMut<ChunkManager>,
    mut chunks: Query<&mut ChunkViewers>,
    loaders: Query<&ChunkLoader>,
) {
    if chunk_manager.is_empty() {
        return;
    }

    // We use a temporary vector to avoid borrowing issues while draining
    let mut still_pending = std::collections::HashMap::new();

    // Drain pending viewers and try to apply them to chunk entities
    let pending_items: Vec<_> = chunk_manager.pending_viewers.drain().collect();

    for (pos, viewers) in pending_items {
        if let Some(chunk_entity) = chunk_manager.get_by_coords(pos.0, pos.1) {
            if let Ok(mut viewers_comp) = chunks.get_mut(chunk_entity) {
                for viewer in viewers {
                    let views = loaders.get(viewer);
                    if views.is_ok_and(|loader| loader.is_loaded(pos.0, pos.1)) {
                        viewers_comp.insert(viewer);
                    }
                }
            } else {
                // Entity exists in manager but component not ready yet (likely spawned this tick)
                still_pending.insert(pos, viewers);
            }
        }
    }

    chunk_manager.pending_viewers = still_pending;
}

/// Whether a chunk `x` and `z` chunks from a player's ticks at a simulation
/// distance: a diamond with cut tips, on BDS 1.26.51
/// (`unastar-data/data/measured/technical/shape.json`).
fn ticks_beside(x: i32, z: i32, distance: i32) -> bool {
    x.abs().max(z.abs()) <= distance && x.abs() + z.abs() <= distance + 1
}

/// System: Update ChunkStateFlags::TICKING: the chunks around a player
/// ([`ticks_beside`]) and those of ticking areas tick.
///
/// OPTIMIZED (Phase 2): Uses bitflags mutation instead of component insert/remove,
/// avoiding all archetype thrashing. Reuses a persistent HashSet via ChunkTickingState
/// to eliminate per-tick allocations (~57KB/tick with many players).
pub fn update_chunk_ticking(
    config: Res<ChunkLoadConfig>,
    manager: Res<ChunkManager>,
    mut ticking_state: ResMut<ChunkTickingState>,
    players: Query<&Position, With<Player>>,
    mut chunks: Query<(&ChunkPosition, &mut ChunkStateFlags)>,
) {
    let sim_dist = config.simulation_distance;

    // Fast path: no players and no ticking areas = clear all ticking flags
    if players.is_empty() && manager.area_chunks().is_empty() {
        for (_, mut state) in chunks.iter_mut() {
            if state.is_ticking() {
                state.set_ticking(false);
            }
        }
        return;
    }

    // Clear and reuse the HashSet instead of allocating new
    // O(Players × SimDist²) - e.g., 50 players × 6² = 1,800 entries max
    ticking_state.should_tick.clear();

    for pos in players.iter() {
        let cx = (pos.0.x / 16.0).floor() as i32;
        let cz = (pos.0.z / 16.0).floor() as i32;

        for x in (cx - sim_dist)..=(cx + sim_dist) {
            for z in (cz - sim_dist)..=(cz + sim_dist) {
                if ticks_beside(x - cx, z - cz, sim_dist) {
                    ticking_state.should_tick.insert((x, z));
                }
            }
        }
    }
    ticking_state.should_tick.extend(manager.area_chunks());

    // Update chunk flags - no archetype changes!
    // Simply mutate the bitflag instead of inserting/removing components
    for (pos, mut state) in chunks.iter_mut() {
        let is_in_range = ticking_state.should_tick.contains(&pos.as_tuple());
        if state.is_ticking() != is_in_range {
            state.set_ticking(is_in_range);

            if !is_in_range {
                trace!(
                    chunk = ?(pos.x, pos.z),
                    "Chunk stopped ticking (no player near, no ticking area)"
                );
            }
        }
    }
}

// NOTE: cleanup_disconnecting_player_views system has been removed.
// ChunkLoader's on_remove hook now handles cleanup automatically when
// the entity is despawned. This eliminates the need for the
// PlayerDisconnecting marker and the explicit cleanup system.

/// Helper to compute chunk coordinates from world coordinates.
#[inline]
pub fn world_to_chunk_coords(world_x: i32, world_z: i32) -> (i32, i32) {
    (world_x >> 4, world_z >> 4)
}

/// Helper to compute local block coordinates from world coordinates.
/// Unsupported heights map to an out-of-bounds sentinel rejected by Chunk's
/// get/set methods, never to a wrapped, valid block coordinate.
#[inline]
pub fn world_to_local_coords(world_x: i32, world_y: i32, world_z: i32) -> (u8, i16, u8) {
    let local_x = (world_x & 15) as u8;
    let local_z = (world_z & 15) as u8;
    let max_y = crate::world::chunk::MIN_Y + i32::from(crate::world::chunk::SUBCHUNK_COUNT) * 16;
    let local_y = if (crate::world::chunk::MIN_Y..max_y).contains(&world_y) {
        world_y as i16
    } else {
        i16::MAX
    };
    (local_x, local_y, local_z)
}

// ============================================================================
// Block Update Observer
// ============================================================================

use super::events::BlockChanged;

/// There while blocks change by themselves ([`by_itself`]).
#[derive(Resource)]
pub struct ByItself;

/// Runs `change`, whose block changes are nobody's doing: random ticks, flowing
/// liquids, fire, the weather. Chunks that only change so can be saved at any
/// time ([`ChunkStateFlags::mark_changed_by_itself`]). There are too many of them
/// for each to wait for the save that has the players in it: they are all around
/// every player who travels. What drops from such a change marks its chunk
/// (`entity::spawn_item_drop`), and so do containers.
pub(crate) fn by_itself(world: &mut World, change: impl FnOnce(&mut World)) {
    world.insert_resource(ByItself);
    change(world);
    world.remove_resource::<ByItself>();
}

/// Observer for immediate reaction to block changes.
///
/// This observer fires synchronously within the same tick as the block change,
/// enabling immediate game logic reactions:
/// - Mark chunk dirty for persistence
/// - TODO: Check neighbor blocks for physics (sand falling, etc.)
/// - TODO: Update lighting
/// - TODO: Trigger redstone updates
///
/// Register with: `world.add_observer(on_block_changed)`
pub fn on_block_changed(
    trigger: On<BlockChanged>,
    mut chunks: Query<&mut ChunkStateFlags>,
    by_itself: Option<Res<ByItself>>,
) {
    let event = trigger.event();

    // Mark chunk dirty for persistence
    if let Ok(mut state) = chunks.get_mut(event.chunk_entity) {
        if by_itself.is_some() {
            state.mark_changed_by_itself();
        } else {
            state.mark_dirty();
        }
    }

    trace!(
        chunk = ?event.chunk_entity,
        pos = ?event.block_pos,
        old = event.old_block,
        new = event.new_block,
        "Block changed (observer)"
    );

    // TODO: Check neighbor blocks for physics (sand falling, etc.)
    // TODO: Update lighting
    // TODO: Trigger redstone updates
}

/// Plugin-like function to add all chunk systems to a schedule.
/// Call this during ECS setup.
///
/// NOTE: initialize_chunk_loaders was removed. ChunkLoader and LastPublisherState
/// are now included in PlayerBundle at spawn time to avoid archetype changes.
///
/// NOTE: cleanup_disconnecting_player_views was removed. ChunkLoader's on_remove
/// hook now handles cleanup automatically when player entities are despawned.
///
/// ## Streaming
///
/// - `apply_loaded_columns` spawns the columns background loads finished (storage reads,
///   generation, encoding); it runs first so the load slots it frees are refilled by the
///   same tick's requests.
/// - `stream_chunks` sends what each view needs within the player's send window and starts
///   the loads it is missing. Nothing on the tick waits for storage or generation.
pub fn register_chunk_systems(schedule: &mut bevy_ecs::schedule::Schedule) {
    use crate::ecs::{ChunkSet, stage_marker};

    schedule.add_systems(
        (
            // NOTE: initialize_chunk_loaders removed - components now in PlayerBundle
            update_ticking_areas,
            crate::entity::projectile::pearl::keep_chunks,
            update_chunk_loaders,
            send_chunk_publisher_updates, // the view precedes every chunk below
            flush_pending_viewers,
            stage_marker("chunks: apply loads"),
            // Finished loads first: the slots they free are refilled this tick.
            apply_loaded_columns,
            stage_marker("chunks: stream"),
            stream_chunks,
            stage_marker("chunks: restore actors"),
            // The mobs stored with the chunks loaded above, and those generated with
            // their structures.
            (restore_loaded_chunk_actors, move_in).chain(),
            send_spawn_status, // after the first view and chunks
            stage_marker("chunks: unloads"),
            schedule_chunk_unloads,
            cancel_chunk_unloads,
            process_chunk_unloads,
            stage_marker("chunks: ticking"),
            update_chunk_ticking,
            log_stream_stats,
        )
            .chain()
            .in_set(ChunkSet),
    );
}

#[cfg(test)]
mod tests {
    /// The chunks that tick around a player at each distance BDS was asked
    /// for (`measured/technical/shape.json`).
    #[test]
    fn a_player_ticks_the_chunks_it_ticks_on_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../unastar-data/data/measured/technical/shape.json"
        ))
        .unwrap();
        let cases = fixture["cases"].as_object().unwrap();
        for (name, case) in cases {
            let distance: i32 = name.trim_start_matches("distance ").parse().unwrap();
            // The player stands in chunk 0, 0 at first.
            let bds = case["rows"][0][2].as_object().unwrap();
            for x in -distance - 2..=distance + 2 {
                let span = bds.get(&x.to_string()).map(|span| {
                    let (low, high) = span.as_str().unwrap().split_once("..").unwrap();
                    low.parse::<i32>().unwrap()..=high.parse().unwrap()
                });
                for z in -distance - 2..=distance + 2 {
                    let ticks = span.as_ref().is_some_and(|span| span.contains(&z));
                    let ours = super::ticks_beside(x, z, distance);
                    assert_eq!(ours, ticks, "{name}: {x}, {z}");
                }
            }
        }
        assert_eq!(cases.len(), 6);
    }

    use super::*;
    use crate::world::ecs::generation_worker::test_support::GatedGenerator;
    use crate::world::ecs::streaming::MAX_STORAGE_READS;

    #[test]
    fn who_left_before_the_flush_views_nothing() {
        use bevy_ecs::system::RunSystemOnce;
        let mut world = World::new();
        let chunk = world.spawn(ChunkViewers::default()).id();
        let mut loader = ChunkLoader::new(2);
        loader.mark_loaded(0, 0);
        let stays = world.spawn(loader).id();
        let flew_past = world.spawn(ChunkLoader::new(2)).id();
        let left = world.spawn_empty().id();
        world.despawn(left);
        let config = crate::world::WorldConfig::void_spawn_platform(1);
        let mut manager = ChunkManager::new(config);
        manager.insert(ChunkPosition::new(0, 0), chunk);
        let sent = vec![left, flew_past, stays];
        manager.pending_viewers.insert((0, 0), sent);
        world.insert_resource(manager);
        world.run_system_once(flush_pending_viewers).unwrap();
        let viewers = world.get::<ChunkViewers>(chunk).unwrap();
        assert!(viewers.iter().eq([stays]));
    }

    #[test]
    fn a_wish_reads_new_columns_and_generates_misses_within_the_budget() {
        let budget = LoadBudget {
            reads: 1,
            generations: 1,
            loads_first: true,
        };
        let mut wish = Wish::default();
        wish.want((0, 0), None, &budget);
        wish.want((1, 0), None, &budget);
        wish.want((2, 0), Some(LoadState::Missing), &budget);
        wish.want((3, 0), Some(LoadState::Reading), &budget);
        assert_eq!(wish.reads, [(0, 0)]);
        assert_eq!(wish.generations, [(2, 0)]);
        assert!(wish.is_full(&budget));

        // A pool world without storage generates what it has not asked for.
        let pool_only = LoadBudget {
            reads: 0,
            generations: 2,
            loads_first: false,
        };
        let mut wish = Wish::default();
        wish.want((0, 0), None, &pool_only);
        assert_eq!(wish.generations, [(0, 0)]);
        assert!(wish.reads.is_empty());
    }

    /// A read refused by a full pool keeps its place among unasked columns.
    #[tokio::test]
    async fn pool_only_view_keeps_misses_in_order() {
        let (mut world, generator) = gated_world(1);
        generator.open();
        set_areas(
            &mut world,
            (0..MAX_GENERATIONS_AHEAD as i32).map(|x| (x, 100)),
        );
        world.run_system_cached(stream_chunks).unwrap();
        let mut loader = ChunkLoader::new_at(1, (0, 0));
        let missed = loader.queue()[1];
        request_column(&mut world, missed);
        assert!(finish_generations(&mut world).failed.is_empty());
        let loads = world.resource::<ColumnLoads>();
        assert_eq!(loads.state(missed), Some(LoadState::Missing));
        loader.index_work(world.resource::<ChunkManager>(), loads);
        let budget = LoadBudget {
            reads: 0,
            generations: 3,
            loads_first: false,
        };
        assert_eq!(
            Wish::for_view(&loader, &budget).generations,
            loader.queue()[..3]
        );
    }

    #[test]
    fn ticking_areas_load_with_what_the_players_leave_of_the_budget() {
        let mut manager = ChunkManager::new(crate::world::WorldConfig::void_spawn_platform(1));
        manager.set_area_chunks([(0, 0), (1, 0), (2, 0), (3, 0)].into());
        manager.insert(ChunkPosition::new(0, 0), Entity::PLACEHOLDER);
        let loads = ColumnLoads::default();
        let budget = |reads| LoadBudget {
            reads,
            generations: 0,
            loads_first: true,
        };
        let none = area_wish(&manager, &loads, &budget(0));
        assert!(none.reads.is_empty(), "the players took every read");
        let two = area_wish(&manager, &loads, &budget(2));
        assert_eq!(two.reads, [(1, 0), (2, 0)], "(0, 0) is in memory");
    }

    /// A world of [`GatedGenerator`] terrain without storage or players: ticking
    /// areas ask for its chunks.
    fn gated_world(threads: usize) -> (World, Arc<GatedGenerator>) {
        let generator = Arc::new(GatedGenerator::default());
        let config = crate::world::WorldConfig {
            // Only decides that the pool generates.
            generator: crate::world::WorldGenerator::RuntimeOverworld { seed: 0 },
            generation_threads: threads,
            ..Default::default()
        };
        let mut world = World::new();
        world.insert_resource(ChunkManager::with_generator(config, generator.clone()));
        world.insert_resource(ChunkLoadConfig::default());
        world.insert_resource(ColumnLoads::default());
        world.insert_resource(StreamStats::default());
        (world, generator)
    }

    fn set_areas(world: &mut World, chunks: impl IntoIterator<Item = (i32, i32)>) {
        let chunks = chunks.into_iter().collect();
        world.resource_mut::<ChunkManager>().set_area_chunks(chunks);
    }

    /// Waits for the generations under way, without a tick, and takes them in.
    fn finish_generations(world: &mut World) -> crate::world::ecs::streaming::DrainedLoads {
        let mut loads = world.resource_mut::<ColumnLoads>();
        loads.wait_for_terrain(false);
        loads.drain(0)
    }

    /// Number of queue positions examined since the last sample.
    fn take_probes(world: &World, player: Entity) -> usize {
        world
            .get::<ChunkLoader>(player)
            .unwrap()
            .load_queue
            .probes
            .swap(0, Ordering::Relaxed)
    }

    /// A full pool and no new terrain must not make a stationary view walk its backlog.
    #[tokio::test]
    async fn large_view_work_budget() {
        let (mut world, generator) = gated_world(2);
        let (tx, mut rx) = crate::network::outbound::channel(1);
        let loader = ChunkLoader::new_at(64, (0, 0));
        let first = loader.queue()[..MAX_GENERATIONS_AHEAD].to_vec();
        let far = loader.queue()[loader.queue_len() - 2..].to_vec();
        let player = world
            .spawn((
                Player,
                PlayerSession::new(1, String::new(), None, None, tx),
                loader,
                LastPublisherState {
                    radius: 64 * 16,
                    ..Default::default()
                },
            ))
            .id();
        take_probes(&world, player);
        world.run_system_cached(stream_chunks).unwrap();
        let initial = take_probes(&world, player);
        world.run_system_cached(stream_chunks).unwrap();
        let stalled = take_probes(&world, player);
        generator.open();
        assert!(finish_generations(&mut world).failed.is_empty());
        let made = generator.made();
        assert!(made.len() > 64);
        assert_eq!(made.len(), first.len());
        assert!(first.iter().all(|pos| made.contains(pos)));
        assert!(
            stalled <= MAX_GENERATIONS_AHEAD,
            "{stalled} probes with a full pool, {initial} on entry"
        );
        assert_eq!(initial, MAX_GENERATIONS_AHEAD);
        world.run_system_cached(stream_chunks).unwrap();
        take_probes(&world, player);
        world.run_system_cached(stream_chunks).unwrap();
        assert_eq!(take_probes(&world, player), 0);

        // Later columns become ready first. A full session defers the second.
        for &(x, z) in far.iter().rev() {
            let data = ChunkData::new(crate::world::Chunk::new(x, z));
            let encoded = EncodedColumn::encode(&data.inner, BlockNetworkIds::Hashed);
            let chunk = world
                .spawn((data, ChunkNetCache::new(Arc::new(encoded))))
                .id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(x, z), chunk);
        }
        for (i, &(x, z)) in far.iter().enumerate() {
            world.run_system_cached(stream_chunks).unwrap();
            assert!(take_probes(&world, player) <= 2 * far.len());
            let loader = world.get::<ChunkLoader>(player).unwrap();
            assert!(loader.is_loaded(x, z));
            assert_eq!(loader.loaded_count(), i + 1);
            assert!(rx.try_recv().is_ok());
        }
    }

    /// Pending encodings need no polling before their completions are applied.
    #[tokio::test]
    async fn pending_encoding_work_budget() {
        let (mut world, _) = gated_world(1);
        let loader = ChunkLoader::new_at(1, (0, 0));
        for &(x, z) in loader.queue() {
            let data = ChunkData::new(crate::world::Chunk::new(x, z));
            let chunk = world.spawn((data, ChunkNetCache::default())).id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(x, z), chunk);
        }
        let (tx, mut rx) = crate::network::outbound::channel(1);
        let player = world
            .spawn((
                Player,
                PlayerSession::new(1, String::new(), None, None, tx),
                loader,
                LastPublisherState {
                    radius: 16,
                    ..Default::default()
                },
            ))
            .id();
        world.run_system_cached(stream_chunks).unwrap();
        take_probes(&world, player);
        world.run_system_cached(stream_chunks).unwrap();
        assert_eq!(take_probes(&world, player), 0);
        assert!(rx.try_recv().is_err());
        world.run_system_cached(apply_loaded_columns).unwrap();
        world.run_system_cached(stream_chunks).unwrap();
        assert!(rx.try_recv().is_ok());
        assert!(world.get::<ChunkLoader>(player).unwrap().is_loaded(0, 0));
    }

    #[test]
    fn a_nearer_admission_preserves_the_turn_among_tied_players() {
        let mut wishes = [0, 10, 20].map(|x| Wish {
            center: (x, 0),
            reads: vec![(x, 1)],
            ..Wish::default()
        });
        wishes[0].reads = vec![(0, 0)];
        let mut next = 2;
        let mut seen = Vec::new();
        for _ in 0..2 {
            admit(
                &wishes,
                |w| &w.reads,
                &mut next,
                &mut 1,
                |pos| {
                    seen.push(pos);
                    true
                },
            );
            wishes[0].reads.clear();
        }
        assert_eq!(seen, [(0, 0), (20, 1)]);
    }

    #[test]
    fn stopping_with_one_slot_still_admits_the_centre() {
        let mut loader = ChunkLoader::new_at(8, (-1, 0));
        loader.observe_position(-6.4, 0.0);
        loader.observe_position(0.0, 0.0);
        loader.set_view((0, 0), 8);
        assert_eq!(loader.queue()[0], (4, 0));
        for _ in 0..12 {
            loader.observe_position(0.0, 0.0);
        }
        assert!(loader.lookahead().0 < 0.3);
        let mut next = 0;
        let mut admitted = Vec::new();
        let budget = LoadBudget {
            reads: 0,
            generations: 1,
            loads_first: false,
        };
        for z in [2, -2] {
            let outer = Wish {
                center: (100, 0),
                generations: vec![(100, z)],
                ..Wish::default()
            };
            let wishes = [Wish::for_view(&loader, &budget), outer];
            admit(
                &wishes,
                |w| &w.generations,
                &mut next,
                &mut 1,
                |pos| {
                    loader.dequeue(pos);
                    admitted.push(pos);
                    true
                },
            );
        }
        assert!(admitted.contains(&(0, 0)), "{admitted:?}");
    }

    /// A returning player's whole view is resident but has no cached network bytes.
    fn uncached_view(room: usize) -> (World, Entity, crate::network::outbound::Receiver) {
        let (mut world, _) = gated_world(1);
        let loader = ChunkLoader::new_at(10, (0, 0));
        for &(x, z) in loader.queue() {
            let data = ChunkData::new(crate::world::Chunk::new(x, z));
            let chunk = world.spawn((data, ChunkNetCache::default())).id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(x, z), chunk);
        }
        let (tx, rx) = crate::network::outbound::channel(room);
        let player = world
            .spawn((
                Player,
                PlayerSession::new(1, String::new(), None, None, tx),
                loader,
                LastPublisherState {
                    radius: 160,
                    ..Default::default()
                },
            ))
            .id();
        (world, player, rx)
    }

    #[tokio::test]
    async fn blocked_uncached_views_start_no_encodes() {
        use crate::world::ecs::SendWindow;
        use jolyne::stream::transport::SendQueueProbe;
        use jolyne::valentine::ChunkRadiusUpdatedPacket;
        for transport in [true, false] {
            let (mut world, player, _rx) = uncached_view(1);
            let mut session = world.get_mut::<PlayerSession>(player).unwrap();
            if transport {
                session.set_send_queue(SendQueueProbe::new(|| SendWindow::BYTE_BUDGET));
            } else {
                assert!(session.send(McpePacket::from(ChunkRadiusUpdatedPacket {
                    chunk_radius: 10
                })));
            }
            world.run_system_cached(stream_chunks).unwrap();
            world.run_system_cached(apply_loaded_columns).unwrap();
            assert_eq!(world.resource::<StreamStats>().reencoded.count(), 0);
        }
    }

    #[tokio::test]
    async fn returning_view_bounds_snapshots_until_they_land() {
        use crate::world::ecs::SendWindow;
        for room in [SendWindow::INITIAL, 3] {
            let (mut world, player, mut rx) = uncached_view(256);
            let now = Instant::now();
            let mut loader = world.get_mut::<ChunkLoader>(player).unwrap();
            for i in room..SendWindow::INITIAL {
                loader.window_mut().sent((100, i as i32), true, now);
            }
            for _ in 0..4 {
                world.run_system_cached(stream_chunks).unwrap();
            }
            world.run_system_cached(apply_loaded_columns).unwrap();
            let count = world.resource::<StreamStats>().reencoded.count() as usize;
            assert!(
                (1..=room.min(ChunkLoader::MAX_DEFERRED_ENCODINGS)).contains(&count),
                "{count} for {room} slots"
            );
            world.run_system_cached(stream_chunks).unwrap();
            assert!(rx.try_recv().is_ok());
            assert!(world.get::<ChunkLoader>(player).unwrap().is_loaded(0, 0));
        }
    }

    #[test]
    fn short_read_refills_rotate_ties_across_ticks() {
        let mut wishes = [10, 20, 30].map(|x| Wish {
            center: (x, 0),
            reads: vec![(x, -1), (x, 1)],
            ..Wish::default()
        });
        let mut next = 0;
        let mut seen = HashSet::new();
        for expected in [(10, -1), (20, -1), (30, -1), (10, 1), (20, 1), (30, 1)] {
            let mut slots = 1;
            admit(
                &wishes,
                |wish| &wish.reads,
                &mut next,
                &mut slots,
                |pos| seen.insert(pos),
            );
            assert_eq!(slots, 0);
            assert!(seen.contains(&expected));
            for wish in &mut wishes {
                wish.reads.retain(|pos| !seen.contains(pos));
            }
        }
    }

    /// Each tick frees fewer slots than there are disjoint views.
    #[tokio::test]
    async fn short_refills_finish_every_inner_view_before_distant_terrain() {
        const PLAYERS: usize = 100;
        const REFILL: usize = 7;
        let (mut world, generator) = gated_world(1);
        generator.open();
        let mut inner = HashSet::new();
        for player in 0..PLAYERS {
            let center = (player as i32 * 32, 0);
            let loader = ChunkLoader::new_at(5, center);
            for x in center.0 - 1..=center.0 + 1 {
                inner.extend((-1..=1).map(|z| (x, z)));
            }
            let (tx, _) = crate::network::outbound::channel(1);
            world.spawn((
                Player,
                PlayerSession::new(player as _, String::new(), None, None, tx),
                loader,
                LastPublisherState {
                    radius: 80,
                    ..Default::default()
                },
            ));
        }
        assert_eq!(inner.len(), 9 * PLAYERS);
        while !inner.is_empty() {
            world.run_system_cached(stream_chunks).unwrap();
            assert!(finish_generations(&mut world).failed.is_empty());
            let made = generator.made();
            assert!(
                made.len() <= 9 * PLAYERS + MAX_GENERATIONS_AHEAD,
                "{} generated with {} inner columns still missing",
                made.len(),
                inner.len()
            );
            for pos in made {
                inner.remove(&pos);
            }
            for _ in 0..REFILL {
                let column = world.resource_mut::<ColumnLoads>().next_ready().unwrap();
                let (x, z) = column.pos;
                world
                    .resource_mut::<ChunkManager>()
                    .insert(ChunkPosition::new(x, z), Entity::PLACEHOLDER);
            }
        }
    }

    /// A ticking area needs network bytes only during a visit.
    #[tokio::test]
    async fn a_ticking_area_encodes_once_when_two_viewers_arrive() {
        let (mut world, generator) = gated_world(1);
        generator.open();
        set_areas(&mut world, [(0, 0)]);
        world.run_system_cached(stream_chunks).unwrap();
        world.run_system_cached(apply_loaded_columns).unwrap();
        let stats = world.resource::<StreamStats>().clone();
        assert_eq!(stats.generated.count(), 1);
        assert_eq!(stats.encoded.count() + stats.reencoded.count(), 0);
        assert_eq!(stats.hashes.load(Ordering::Relaxed), 0);
        let entity = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let ids = world.resource::<ChunkLoadConfig>().block_network_ids;
        let expected =
            EncodedColumn::encode(&world.get::<ChunkData>(entity).unwrap().inner.clone(), ids);
        let mut viewers = Vec::new();
        for id in [1, 2] {
            let mut loader = ChunkLoader::new(1);
            loader.requeue((0, 0));
            let (tx, rx) = crate::network::outbound::channel(1);
            let player = world
                .spawn((
                    Player,
                    PlayerSession::new(id, String::new(), None, None, tx),
                    loader,
                    LastPublisherState {
                        radius: 16,
                        ..Default::default()
                    },
                ))
                .id();
            viewers.push((player, rx));
        }
        world.run_system_cached(stream_chunks).unwrap();
        world.run_system_cached(apply_loaded_columns).unwrap();

        // Both sessions fill before the first send. Keep the bytes for their retry.
        for (player, _) in &viewers {
            let session = world.get::<PlayerSession>(*player).unwrap();
            assert!(session.send(McpePacket::from(
                jolyne::valentine::ChunkRadiusUpdatedPacket { chunk_radius: 1 }
            )));
        }
        world.run_system_cached(stream_chunks).unwrap();
        world.run_system_cached(schedule_chunk_unloads).unwrap();
        assert!(world.get::<ChunkNetCache>(entity).unwrap().is_resident());
        for (_, rx) in &mut viewers {
            rx.try_recv().unwrap();
        }
        world.run_system_cached(stream_chunks).unwrap();
        world.run_system_cached(flush_pending_viewers).unwrap();
        assert_eq!(stats.encoded.count() + stats.reencoded.count(), 1);
        // The biomes and one nonempty section.
        assert_eq!(stats.hashes.load(Ordering::Relaxed), 2);
        for (player, mut rx) in viewers {
            let packet = rx.try_recv().unwrap();
            assert_eq!(
                packet.data,
                McpePacket::from(expected.level_chunk(0, 0, 0)).data
            );
            world
                .get::<ChunkNetCache>(entity)
                .unwrap()
                .assert_current(&world.get::<ChunkData>(entity).unwrap().inner);
            world.despawn(player);
            world.run_system_cached(schedule_chunk_unloads).unwrap();
        }
        assert!(!world.get::<ChunkNetCache>(entity).unwrap().is_resident());
        assert!(world.get::<ChunkData>(entity).is_some());
    }

    /// Fill the read budget without spawning any finished columns.
    fn ready_inline_world() -> World {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.init_resource::<ChunkLoadConfig>();
        world.init_resource::<ColumnLoads>();
        world.init_resource::<StreamStats>();
        set_areas(
            &mut world,
            (0..2 * MAX_STORAGE_READS as i32).map(|x| (x, 0)),
        );
        world.run_system_cached(stream_chunks).unwrap();
        assert!(finish_generations(&mut world).failed.is_empty());
        assert_eq!(
            world.resource::<ColumnLoads>().ready_len(),
            MAX_STORAGE_READS
        );
        world
    }

    /// A tick with no spawn time must not start another batch of inline generation.
    #[test]
    fn ready_columns_keep_their_read_budget_until_spawn() {
        let mut world = ready_inline_world();
        world.run_system_cached(stream_chunks).unwrap();
        assert_eq!(world.resource::<ColumnLoads>().reads_in_flight(), 0);
        world.resource_mut::<ColumnLoads>().next_ready().unwrap();
        world.run_system_cached(stream_chunks).unwrap();
        assert_eq!(world.resource::<ColumnLoads>().reads_in_flight(), 1);
        assert!(finish_generations(&mut world).failed.is_empty());
        assert_eq!(
            world.resource::<ColumnLoads>().ready_len(),
            MAX_STORAGE_READS
        );
    }

    /// A direct request must wait for a slot and take it before a competing view.
    #[test]
    fn requested_reads_wait_for_room_and_come_before_views() {
        let mut world = ready_inline_world();
        let (tx, _rx) = crate::network::outbound::channel(1);
        let center = (-10, -10);
        world.spawn((
            Player,
            PlayerSession::new(1, String::new(), None, None, tx),
            ChunkLoader::new_at(1, center),
            LastPublisherState {
                radius: 16,
                ..Default::default()
            },
        ));
        let requested = (100, 100);
        assert_eq!(
            request_column(&mut world, requested),
            ColumnRequest::Loading
        );
        assert_eq!(world.resource::<ColumnLoads>().reads_in_flight(), 0);
        let mut loads = world.resource_mut::<ColumnLoads>();
        loads.forget_unwanted(|_| false);
        loads.next_ready().unwrap();
        world.run_system_cached(stream_chunks).unwrap();
        let loads = world.resource::<ColumnLoads>();
        assert_eq!(loads.reads_in_flight(), 1);
        assert_eq!(loads.state(requested), Some(LoadState::Reading));
        assert_eq!(loads.state(center), None);

        world.resource_mut::<ColumnLoads>().next_ready().unwrap();
        world.run_system_cached(stream_chunks).unwrap();
        assert_eq!(
            world.resource::<ColumnLoads>().state(center),
            Some(LoadState::Reading)
        );
        assert!(finish_generations(&mut world).failed.is_empty());
    }

    #[test]
    fn a_synchronous_load_settles_a_waiting_request() {
        let mut world = ready_inline_world();
        set_areas(&mut world, []);
        assert_eq!(request_column(&mut world, (8, 8)), ColumnRequest::Loading);
        let mut loads = world.resource_mut::<ColumnLoads>();
        while loads.next_ready().is_some() {}
        assert!(!loads.is_idle());
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(8, 8), Entity::PLACEHOLDER);
        world.run_system_cached(stream_chunks).unwrap();
        assert!(world.resource::<ColumnLoads>().is_idle());
    }

    /// Workers used to run dry after three chunks each and wait for the next tick.
    #[tokio::test]
    async fn one_tick_keeps_the_generation_pool_busy_for_hundreds_of_chunks() {
        let (mut world, generator) = gated_world(2);
        generator.open();
        set_areas(
            &mut world,
            (0..20).flat_map(|x| (0..20).map(move |z| (x, z))),
        );
        world.run_system_cached(stream_chunks).unwrap();
        assert!(finish_generations(&mut world).failed.is_empty());
        assert_eq!(generator.made().len(), MAX_GENERATIONS_AHEAD);

        // Nothing more is made while the finished columns wait to be spawned.
        world.run_system_cached(stream_chunks).unwrap();
        finish_generations(&mut world);
        assert_eq!(generator.made().len(), MAX_GENERATIONS_AHEAD);
        let mut loads = world.resource_mut::<ColumnLoads>();
        while loads.next_ready().is_some() {}
        world.run_system_cached(stream_chunks).unwrap();
        finish_generations(&mut world);
        assert!(generator.made().len() > MAX_GENERATIONS_AHEAD);
    }

    /// What nobody wants any more is given up before a worker takes it, except a
    /// column the game asked for, and can be asked for again.
    #[tokio::test]
    async fn columns_that_left_every_view_are_not_generated() {
        let (mut world, generator) = gated_world(1);
        let old: Vec<_> = (0..100).map(|x| (x, 0)).collect();
        let new: Vec<_> = (0..10).map(|x| (x, 50)).collect();
        set_areas(&mut world, old.clone());
        world.run_system_cached(stream_chunks).unwrap();
        generator.wait_for_start();
        let started = generator.made();
        assert_eq!(started, [(0, 0)]);

        // The queue is full, so the read only finds that the column is missing and
        // the next request queues it.
        let requested = (500, 500);
        let deadline = Instant::now() + Duration::from_secs(60);
        while world.resource::<ColumnLoads>().state(requested) != Some(LoadState::Missing) {
            assert!(Instant::now() < deadline, "the read never ended");
            request_column(&mut world, requested);
            world.resource_mut::<ColumnLoads>().drain(0);
            std::thread::yield_now();
        }
        let loading = request_column(&mut world, requested);
        assert_eq!(loading, ColumnRequest::Loading);
        let pool = world.resource::<ChunkManager>().generation_pool().unwrap();
        assert_eq!(pool.waiting(), old.len());

        set_areas(&mut world, new.clone());
        world.run_system_cached(stream_chunks).unwrap();
        assert_eq!(pool.waiting(), 1 + new.len());
        generator.open();
        let drained = finish_generations(&mut world);
        let expected: Vec<_> = started
            .iter()
            .chain([&requested])
            .chain(&new)
            .copied()
            .collect();
        assert_eq!(generator.made(), expected);

        assert!(drained.failed.is_empty(), "{:?}", drained.failed);
        let mut loads = world.resource_mut::<ColumnLoads>();
        assert_eq!((loads.state((50, 0)), loads.reads_in_flight()), (None, 0));
        assert_eq!(loads.generations_ahead(), expected.len());
        while loads.next_ready().is_some() {}
        set_areas(&mut world, [(50, 0)]);
        world.run_system_cached(stream_chunks).unwrap();
        finish_generations(&mut world);
        assert_eq!(generator.made().last(), Some(&(50, 0)));
    }

    /// Storage of a new world.
    struct EmptyStorage;

    #[async_trait::async_trait]
    impl crate::storage::WorldProvider for EmptyStorage {
        async fn load_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
        ) -> crate::storage::StorageResult<Option<ChunkColumn>> {
            Ok(None)
        }

        async fn save_column(
            &self,
            _: crate::world::ChunkPos,
            _: i32,
            _: &ChunkColumn,
        ) -> crate::storage::StorageResult<()> {
            Ok(())
        }

        async fn flush(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }

        async fn close(&self) -> crate::storage::StorageResult<()> {
            Ok(())
        }
    }

    /// Waits until each read of `columns` ended in the pool or as a miss.
    fn settle_reads(world: &mut World, columns: &[(i32, i32)]) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let mut loads = world.resource_mut::<ColumnLoads>();
            assert!(loads.drain(0).failed.is_empty());
            let state = |pos: &&(i32, i32)| loads.state(**pos) == Some(LoadState::Generating);
            let asked = columns.iter().filter(state).count();
            if loads.reads_in_flight() + asked == loads.generations_in_flight() {
                return;
            }
            assert!(Instant::now() < deadline, "the reads never ended");
            std::thread::yield_now();
        }
    }

    /// Reads that miss share the bound with what the tick asks for, however many
    /// workers there are, and leave most reads to stored columns.
    #[tokio::test]
    async fn missing_columns_of_a_stored_world_stay_within_the_bound() {
        let (mut world, generator) = gated_world(30);
        let storage = Arc::new(EmptyStorage);
        world.resource_mut::<ChunkManager>().set_provider(storage);
        let columns: Vec<_> = (0..900).map(|i| (i % 30, i / 30)).collect();
        set_areas(&mut world, columns.clone());
        let (mut generating, mut reading) = (0, 0);
        for _ in 0..5 {
            world.run_system_cached(stream_chunks).unwrap();
            settle_reads(&mut world, &columns);
            let loads = world.resource::<ColumnLoads>();
            generating = generating.max(loads.generations_in_flight());
            reading = reading.max(loads.reads_in_flight());
        }
        generator.open();
        assert_eq!(generating, MAX_GENERATIONS_AHEAD, "{reading} reads held");
        assert!(reading <= MAX_STORAGE_READS / 4, "{reading} reads held");

        // Finished columns count until they are spawned, whoever asked for them.
        world.resource_mut::<ColumnLoads>().wait_for_terrain(true);
        world.run_system_cached(stream_chunks).unwrap();
        settle_reads(&mut world, &columns);
        assert_eq!(generator.made().len(), MAX_GENERATIONS_AHEAD);
    }

    /// Columns the game asks for wait for room like any other, and get it first.
    #[tokio::test]
    async fn requested_columns_wait_for_room_and_come_before_the_views() {
        let (mut world, generator) = gated_world(2);
        set_areas(&mut world, (0..600).map(|i| (i % 30, i / 30)));
        world.run_system_cached(stream_chunks).unwrap();
        let requested: Vec<_> = (0..10).map(|i| (1000 + i * 10, 0)).collect();
        for _ in 0..3 {
            for &pos in &requested {
                let state = request_column(&mut world, pos);
                assert_eq!(state, ColumnRequest::Loading);
            }
            let deadline = Instant::now() + Duration::from_secs(60);
            while world.resource::<ColumnLoads>().reads_in_flight() > 0 {
                assert!(Instant::now() < deadline, "the reads never ended");
                world.resource_mut::<ColumnLoads>().drain(0);
                std::thread::yield_now();
            }
        }
        let generating = world.resource::<ColumnLoads>().generations_in_flight();
        generator.open();
        assert_eq!(generating, MAX_GENERATIONS_AHEAD);

        finish_generations(&mut world);
        let mut loads = world.resource_mut::<ColumnLoads>();
        while loads.next_ready().is_some() {}
        world.run_system_cached(stream_chunks).unwrap();
        finish_generations(&mut world);
        let made = generator.made();
        assert_eq!(made.len(), 2 * MAX_GENERATIONS_AHEAD);
        assert!(requested.iter().all(|pos| made.contains(pos)), "{made:?}");
    }

    /// The runtime outlives a world, and with it the tasks that wait for its
    /// columns: they must not keep the pool at work.
    #[tokio::test]
    async fn a_dropped_world_leaves_its_waiting_columns_ungenerated() {
        let (mut world, generator) = gated_world(1);
        set_areas(&mut world, (0..200).map(|x| (x * 20, 0)));
        world.run_system_cached(stream_chunks).unwrap();
        generator.wait_for_start();
        let pool = world.resource::<ChunkManager>().generation_pool().unwrap();
        assert_eq!(pool.wanted(), 199);
        drop(world);
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done() {
                assert!(Instant::now() < deadline, "{what}");
                std::thread::yield_now();
            }
        };
        until("the loads outlive their world", &|| pool.wanted() == 0);
        drop(pool);
        generator.open();
        until("the worker never ended", &|| {
            Arc::strong_count(&generator) == 1
        });
        assert_eq!(generator.made(), [(0, 0)]);
    }

    #[test]
    fn held_chunk_summary_is_rate_limited() {
        let mut report = HeldChunkReport::default();
        assert!(!report.due(0), "nothing held, nothing to report");
        assert!(report.due(1), "the first held chunk is reported at once");
        let repeats = (0..HeldChunkReport::INTERVAL_TICKS * 3)
            .filter(|_| report.due(5))
            .count();
        assert_eq!(repeats, 2, "then once per interval while chunks stay held");
        assert!(!report.due(0));
        assert!(report.due(1), "a new incident is reported at once");
    }
}
