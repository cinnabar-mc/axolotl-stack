//! Saving while the server runs, so that a crash or a kill loses at most what
//! changed since the last save (docs/decisions/0073-autosave-in-budgeted-passes.md).
//!
//! A *pass* starts `[autosave] interval_seconds` after the previous one ended
//! and writes, in this order:
//!
//! 1. every player, and every loaded chunk with something to write (edited,
//!    holding mobs, or with actors stored earlier);
//! 2. the level data, once those writes ended, so every saved mob has the
//!    unique id its scores are stored under;
//! 3. a checkpoint of the world provider.
//!
//! The tick only copies what is saved, at most `saves_per_tick` chunks and
//! players; the writes run in the background like the ones of unloading
//! chunks, at most [`MAX_WRITES_IN_FLIGHT`] at once.
//!
//! What keeps the data safe:
//!
//! - A chunk's dirty flag is cleared when it is copied, not when the write
//!   ends: an edit made meanwhile sets it again, and the next pass writes it.
//! - A chunk being written carries [`SaveInFlight`], so it is neither written
//!   a second time nor unloaded until the write ends.
//! - A failed write marks the chunk dirty again. Players and level data are
//!   part of every pass. Each cause is logged once until a pass succeeds.
//! - Whoever writes the same record next waits for the write in flight
//!   ([`settle_player`], [`before_final_save`]), so an older copy never lands
//!   last.
//!
//! `/save hold` ([`SaveState`]) asks for a pass of its own, then nothing is
//! written here until `/save resume`, which starts a pass at once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};

use bevy_ecs::prelude::*;
use tokio::sync::mpsc;
use tracing::{debug, error, info};
use uuid::Uuid;

use crate::command::exec::SaveState;
use crate::config::{AutosaveConfig, PlayerLastPosition};
use crate::entity::components::{PlayerUuid, Position, Projectile};
use crate::entity::mob::MobKind;
use crate::entity::mob::persistence::{
    ChunkSnapshot, MobUniqueId, restore_chunk_actors, snapshot_chunks,
};
use crate::network::SessionId;
use crate::server::game::SessionEntityMap;
use crate::server::game::player_record;
use crate::server::game::types::{PlayerDataStoreResource, PlayerProviderResource};
use crate::storage::{ChunkColumn, WorldProvider};
use crate::world::ChunkPos;
use crate::world::ecs::streaming::spawn_job;
use crate::world::ecs::{
    ChunkActorStore, ChunkManager, ChunkPosition, ChunkStateFlags, PendingActorRestore,
    SaveInFlight, world_to_chunk_coords,
};
use crate::world::level_data;

const TICKS_PER_SECOND: u64 = 20;
/// Background writes at most. Each holds a copy of what it writes and a
/// thread of the blocking pool, which unload writes and storage reads share.
const MAX_WRITES_IN_FLIGHT: usize = 32;
/// The wait before the pass `/save hold` asked for is tried again when some
/// of it could not be written.
const HOLD_RETRY_TICKS: u64 = 10 * TICKS_PER_SECOND;

/// The autosave of a world.
#[derive(Resource)]
pub struct Autosave {
    /// Ticks from the end of a pass to the start of the next; `None`: no
    /// periodic pass.
    interval: Option<u64>,
    saves_per_tick: usize,
    /// Ticks until the next pass starts; `None`: none is due.
    wait: Option<u64>,
    /// The `/save` state this last ran in.
    state: SaveState,
    pass: Option<Pass>,
    tx: mpsc::UnboundedSender<Finished>,
    rx: mpsc::UnboundedReceiver<Finished>,
    /// Writes in flight.
    writes: usize,
    /// Players among them.
    players: HashSet<Uuid>,
    /// What storage holds of the actors of the chunks written here (see
    /// [`actors_fingerprint`]): a chunk whose mobs stood still is not written
    /// again.
    actors: HashMap<Entity, u64>,
    /// Causes of failed writes logged since the last pass without one.
    reported: HashSet<String>,
}

/// One round of saving everything that changed.
struct Pass {
    /// Players and chunks still to copy.
    queue: VecDeque<Item>,
    stage: Stage,
    /// Started for a `/save hold`, so it covers every change before the hold.
    hold: bool,
    saved: usize,
    failed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Player(Entity),
    Chunk(Entity),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    PlayersAndChunks,
    Level,
    Checkpoint,
}

/// What a background write wrote.
#[derive(Debug)]
enum Written {
    Chunk {
        chunk: Entity,
        pos: ChunkPos,
        /// Unique ids of the actors in the column, for [`ChunkActorStore`].
        actors: Vec<i64>,
        fingerprint: u64,
    },
    Player(Uuid),
    Level {
        deletes: Vec<Vec<u8>>,
    },
    Checkpoint,
}

impl fmt::Display for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chunk { pos, .. } => write!(f, "chunk ({}, {})", pos.x, pos.z),
            Self::Player(uuid) => write!(f, "player {uuid}"),
            Self::Level { .. } => f.write_str("the level data"),
            Self::Checkpoint => f.write_str("the world database's checkpoint"),
        }
    }
}

/// A background write that ended.
struct Finished {
    written: Written,
    /// Why it failed.
    result: Result<(), String>,
}

/// Reports a background write once: with its result, or as failed when the
/// job is dropped without one (it panicked, or the runtime stopped).
struct Report {
    tx: mpsc::UnboundedSender<Finished>,
    written: Option<Written>,
}

impl Report {
    fn send(&mut self, result: Result<(), String>) {
        if let Some(written) = self.written.take() {
            let _ = self.tx.send(Finished { written, result });
        }
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        self.send(Err("the write ended without a result".into()));
    }
}

/// Saves `world` as `config` says from now on.
pub fn install(world: &mut World, config: AutosaveConfig) {
    world.insert_resource(Autosave::new(config));
}

/// The autosave's share of a tick, after everything that changes the world in
/// it.
pub fn tick(world: &mut World) {
    world.try_resource_scope(|world, mut autosave: Mut<Autosave>| autosave.run(world));
}

/// Waits until no older copy of the session's player is being written.
pub async fn settle_player(world: &mut World, session_id: SessionId) {
    let player = world
        .get_resource::<SessionEntityMap>()
        .and_then(|sessions| sessions.get(session_id))
        .and_then(|player| world.get::<PlayerUuid>(player))
        .map(|uuid| uuid.0);
    if let Some(player) = player {
        settle(world, |autosave| autosave.players.contains(&player)).await;
    }
}

/// Makes the world ready for the save that ends the server: no older copy is
/// still being written, and the mobs of chunks that loaded on the last ticks
/// are in the world (a save takes stored mobs that are nowhere for dead).
pub async fn before_final_save(world: &mut World) {
    settle(world, |autosave| autosave.writes > 0).await;
    restore_chunk_actors(world);
}

/// Takes the results of finished writes until `busy` no longer holds.
async fn settle(world: &mut World, busy: impl Fn(&Autosave) -> bool) {
    let Some(mut autosave) = world.remove_resource::<Autosave>() else {
        return;
    };
    while busy(&autosave) {
        let Some(finished) = autosave.rx.recv().await else {
            break;
        };
        autosave.finished(world, finished);
    }
    world.insert_resource(autosave);
}

impl Autosave {
    pub fn new(config: AutosaveConfig) -> Self {
        let interval = (config.interval_seconds > 0)
            .then(|| u64::from(config.interval_seconds) * TICKS_PER_SECOND);
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            interval,
            saves_per_tick: config.saves_per_tick.max(1) as usize,
            wait: interval,
            state: SaveState::Running,
            pass: None,
            tx,
            rx,
            writes: 0,
            players: HashSet::new(),
            actors: HashMap::new(),
            reported: HashSet::new(),
        }
    }

    fn run(&mut self, world: &mut World) {
        while let Ok(finished) = self.rx.try_recv() {
            self.finished(world, finished);
        }
        self.follow_state(
            world
                .get_resource::<SaveState>()
                .copied()
                .unwrap_or_default(),
        );
        if self.state == SaveState::Held {
            return;
        }
        if self.pass.is_none() {
            match &mut self.wait {
                None => return,
                Some(0) => self.begin(world),
                Some(ticks) => {
                    *ticks -= 1;
                    return;
                }
            }
        }
        self.advance(world);
    }

    /// `/save` ran: a hold and a resume both start a pass, at once or after
    /// the one that is running.
    fn follow_state(&mut self, state: SaveState) {
        if state == self.state {
            return;
        }
        self.state = state;
        match &mut self.pass {
            // Resumed before the hold's pass ended: it is an ordinary one.
            Some(pass) => pass.hold = false,
            None => self.wait = Some(0),
        }
    }

    fn begin(&mut self, world: &mut World) {
        self.actors
            .retain(|&chunk, _| world.get_entity(chunk).is_ok());
        let mut players = world.query_filtered::<Entity, With<PlayerUuid>>();
        let mut queue: VecDeque<Item> = players.iter(world).map(Item::Player).collect();
        queue.extend(chunks_to_save(world).into_iter().map(Item::Chunk));
        self.pass = Some(Pass {
            queue,
            stage: Stage::PlayersAndChunks,
            hold: self.state == SaveState::Saving,
            saved: 0,
            failed: 0,
        });
    }

    /// One tick's worth of the pass. Each stage waits for the writes of the
    /// one before it.
    fn advance(&mut self, world: &mut World) {
        let Some(pass) = &mut self.pass else {
            return;
        };
        if !pass.queue.is_empty() {
            self.save_batch(world);
            return;
        }
        if self.writes > 0 {
            return;
        }
        match pass.stage {
            Stage::PlayersAndChunks => {
                pass.stage = Stage::Level;
                self.save_level(world);
            }
            Stage::Level => {
                pass.stage = Stage::Checkpoint;
                self.checkpoint(world);
            }
            Stage::Checkpoint => self.end(world),
        }
    }

    /// Copies the next players and chunks and starts writing them.
    fn save_batch(&mut self, world: &mut World) {
        let Some(pass) = &mut self.pass else {
            return;
        };
        let mut queue = std::mem::take(&mut pass.queue);
        let mut left = self
            .saves_per_tick
            .min(MAX_WRITES_IN_FLIGHT.saturating_sub(self.writes));
        let mut chunks = Vec::new();
        let mut busy = Vec::new();
        while left > 0
            && let Some(item) = queue.pop_front()
        {
            match item {
                Item::Player(player) => {
                    if self.save_player(world, player) {
                        left -= 1;
                    }
                }
                Item::Chunk(chunk) => {
                    // Unloaded since the pass began: saved then.
                    let Ok(entity) = world.get_entity(chunk) else {
                        continue;
                    };
                    // Its stored mobs are not in the world yet and would be
                    // taken for dead; the next pass writes it.
                    if entity.contains::<PendingActorRestore>() {
                        continue;
                    }
                    if entity.contains::<SaveInFlight>() {
                        busy.push(item);
                    } else {
                        chunks.push(chunk);
                        left -= 1;
                    }
                }
            }
        }
        queue.extend(busy);
        let next = self.save_chunks(world, &chunks);
        queue.retain(|item| !matches!(item, Item::Chunk(chunk) if next.contains(chunk)));
        for chunk in next {
            queue.push_front(Item::Chunk(chunk));
        }
        if let Some(pass) = &mut self.pass {
            pass.queue = queue;
        }
    }

    /// Starts writing the player to every configured store; `false` when
    /// there is nothing to write.
    fn save_player(&mut self, world: &World, player: Entity) -> bool {
        let provider = world
            .get_resource::<PlayerProviderResource>()
            .map(|resource| resource.0.clone());
        let positions = world
            .get_resource::<PlayerDataStoreResource>()
            .map(|resource| resource.0.clone());
        if provider.is_none() && positions.is_none() {
            return false;
        }
        let Some((uuid, data)) = player_record(world, player) else {
            return false;
        };
        if !self.players.insert(uuid) {
            return false;
        }
        self.start(world, Written::Player(uuid), async move {
            let record = match provider {
                Some(provider) => provider.save(uuid, &data).await.map_err(|e| e.to_string()),
                None => Ok(()),
            };
            let position = match positions {
                Some(positions) => positions
                    .save_last_position(&uuid.to_string(), &PlayerLastPosition::from(&data))
                    .await
                    .map_err(|e| e.to_string()),
                None => Ok(()),
            };
            record.and(position)
        });
        true
    }

    /// Copies `chunks` with their mobs and starts writing those that changed.
    /// Returns the chunks to write next (see [`crossed_into`]).
    fn save_chunks(&mut self, world: &mut World, chunks: &[Entity]) -> Vec<Entity> {
        let Some((provider, dimension)) = world_provider(world) else {
            return Vec::new();
        };
        if chunks.is_empty() {
            return Vec::new();
        }
        let snapshots = snapshot_chunks(world, chunks, false);
        let next = crossed_into(world, &snapshots);
        for ChunkSnapshot {
            chunk, pos, column, ..
        } in snapshots
        {
            let Some(column) = column else {
                continue;
            };
            let fingerprint = actors_fingerprint(&column);
            let mut entity = world.entity_mut(chunk);
            let mut dirty = false;
            if let Some(mut flags) = entity.get_mut::<ChunkStateFlags>() {
                dirty = flags.is_dirty();
                flags.clear_dirty();
            }
            if !dirty && self.actors.get(&chunk) == Some(&fingerprint) {
                continue;
            }
            entity.insert(SaveInFlight);
            let written = Written::Chunk {
                chunk,
                pos,
                actors: column.actors.iter().map(|actor| actor.unique_id).collect(),
                fingerprint,
            };
            let provider = provider.clone();
            self.start(world, written, async move {
                provider
                    .save_column(pos, dimension, &column)
                    .await
                    .map_err(|e| e.to_string())
            });
        }
        next
    }

    fn save_level(&mut self, world: &mut World) {
        let Some(save) = level_data::capture(world) else {
            return;
        };
        let written = Written::Level {
            deletes: save.deletes().to_vec(),
        };
        self.start(world, written, async move {
            save.write().await.map_err(|e| e.to_string())
        });
    }

    fn checkpoint(&mut self, world: &World) {
        let Some((provider, _)) = world_provider(world) else {
            return;
        };
        self.start(world, Written::Checkpoint, async move {
            provider.checkpoint().await.map_err(|e| e.to_string())
        });
    }

    fn start(
        &mut self,
        world: &World,
        written: Written,
        write: impl Future<Output = Result<(), String>> + Send + 'static,
    ) {
        self.writes += 1;
        let mut report = Report {
            tx: self.tx.clone(),
            written: Some(written),
        };
        let runtime = world
            .get_resource::<ChunkManager>()
            .and_then(ChunkManager::runtime);
        spawn_job(runtime, async move {
            let result = write.await;
            report.send(result);
        });
    }

    /// A write ended: storage holds what was copied, or it stays unsaved.
    fn finished(&mut self, world: &mut World, Finished { written, result }: Finished) {
        self.writes -= 1;
        let saved = result.is_ok();
        let what = written.to_string();
        match written {
            Written::Chunk {
                chunk,
                actors,
                fingerprint,
                ..
            } => {
                if let Ok(mut entity) = world.get_entity_mut(chunk) {
                    entity.remove::<SaveInFlight>();
                    if !saved {
                        if let Some(mut flags) = entity.get_mut::<ChunkStateFlags>() {
                            flags.mark_dirty();
                        }
                    } else if let Some(mut store) = entity.get_mut::<ChunkActorStore>() {
                        store.stored = actors;
                    }
                }
                if saved {
                    self.actors.insert(chunk, fingerprint);
                } else {
                    self.actors.remove(&chunk);
                }
            }
            Written::Player(uuid) => {
                self.players.remove(&uuid);
            }
            Written::Level { deletes } => {
                if !saved {
                    level_data::restore_deletes(world, deletes);
                }
            }
            Written::Checkpoint => {}
        }
        if let Some(pass) = &mut self.pass {
            if saved {
                pass.saved += 1;
            } else {
                pass.failed += 1;
            }
        }
        let Err(cause) = result else {
            return;
        };
        debug!(%what, %cause, "Autosave write failed");
        if !self.reported.contains(&cause) {
            error!(
                "Autosave could not write {what}: {cause}. It stays in memory and is saved again \
                 on the next pass; more writes failing for this reason are not logged"
            );
            self.reported.insert(cause);
        }
    }

    fn end(&mut self, world: &mut World) {
        let Some(pass) = self.pass.take() else {
            return;
        };
        let clean = pass.failed == 0;
        debug!(
            saved = pass.saved,
            failed = pass.failed,
            "Autosave pass ended"
        );
        if clean && !self.reported.is_empty() {
            self.reported.clear();
            info!("Autosave works again; everything it could not write is saved");
        }
        self.wait = match (self.state, pass.hold) {
            (SaveState::Saving, true) if clean => {
                self.state = SaveState::Held;
                world.insert_resource(SaveState::Held);
                None
            }
            (SaveState::Saving, true) => Some(HOLD_RETRY_TICKS),
            // The hold came during this pass, which may have copied a chunk
            // before its last change.
            (SaveState::Saving, false) => Some(0),
            (SaveState::Running | SaveState::Held, _) => self.interval,
        };
    }
}

fn world_provider(world: &World) -> Option<(std::sync::Arc<dyn WorldProvider>, i32)> {
    let manager = world.get_resource::<ChunkManager>()?;
    Some((manager.provider()?, manager.dimension()))
}

/// The chunk `position` is in.
fn chunk_at(position: &Position) -> (i32, i32) {
    world_to_chunk_coords(position.0.x.floor() as i32, position.0.z.floor() as i32)
}

/// The loaded chunks that may have something to write: edited, with mobs in
/// them, or with actors stored earlier.
fn chunks_to_save(world: &mut World) -> Vec<Entity> {
    if world_provider(world).is_none() {
        return Vec::new();
    }
    let mut mobs = world.query_filtered::<&Position, (With<MobKind>, Without<Projectile>)>();
    let with_mobs: HashSet<(i32, i32)> = mobs.iter(world).map(chunk_at).collect();
    let mut chunks = world.query::<(
        Entity,
        &ChunkPosition,
        &ChunkStateFlags,
        Option<&ChunkActorStore>,
    )>();
    chunks
        .iter(world)
        .filter(|(_, pos, flags, store)| {
            flags.is_dirty()
                || store.is_some_and(|store| !store.is_empty())
                || with_mobs.contains(&pos.as_tuple())
        })
        .map(|(chunk, ..)| chunk)
        .collect()
}

/// Chunks that mobs stored with the copied chunks have walked into and that
/// do not list them in storage. Writing a copied chunk takes the mob off its
/// list, so the chunk it is in now goes next: if it was written before the
/// mob came, a crash would otherwise lose a mob that was already saved.
fn crossed_into(world: &mut World, snapshots: &[ChunkSnapshot]) -> Vec<Entity> {
    let mut gone = HashSet::new();
    for snapshot in snapshots {
        let (Some(column), Some(store)) = (
            &snapshot.column,
            world.get::<ChunkActorStore>(snapshot.chunk),
        ) else {
            continue;
        };
        gone.extend(store.stored.iter().copied().filter(|id| {
            !column.removed_actors.contains(id)
                && !column.actors.iter().any(|actor| actor.unique_id == *id)
        }));
    }
    if gone.is_empty() {
        return Vec::new();
    }
    let mut mobs = world.query_filtered::<(&MobUniqueId, &Position), With<MobKind>>();
    let found: Vec<(i64, (i32, i32))> = mobs
        .iter(world)
        .filter(|(id, _)| gone.contains(&id.0))
        .map(|(id, position)| (id.0, chunk_at(position)))
        .collect();
    let manager = world.resource::<ChunkManager>();
    let mut next = Vec::new();
    for (id, (x, z)) in found {
        let Some(chunk) = manager.get_by_coords(x, z) else {
            continue;
        };
        let listed = world
            .get::<ChunkActorStore>(chunk)
            .is_some_and(|store| store.stored.contains(&id));
        let copied = snapshots.iter().any(|snapshot| snapshot.chunk == chunk);
        if !listed && !copied && !next.contains(&chunk) {
            next.push(chunk);
        }
    }
    next
}

/// Tells whether two copies of a chunk hold the same actors in the same state.
fn actors_fingerprint(column: &ChunkColumn) -> u64 {
    let mut hasher = DefaultHasher::new();
    for actor in &column.actors {
        (actor.unique_id, &actor.nbt).hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests;
