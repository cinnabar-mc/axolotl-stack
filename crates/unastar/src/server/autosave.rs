//! Saving while the server runs, so that a crash or a kill loses at most what
//! changed since the last save (docs/decisions/0073-autosave-in-budgeted-passes.md).
//!
//! A *pass* starts `[autosave] interval_seconds` after the previous one ended
//! and writes, in this order:
//!
//! 1. every loaded chunk that changed by itself, then every one holding mobs or
//!    with actors stored earlier, and last the ones in which something may have
//!    changed hands, `saves_per_tick` at a time, over all dimensions. From the
//!    first of those until step 2 storage has them newer than the players, so
//!    nothing else is copied in between;
//! 2. in one tick, every player, the ones who left since the last pass, and the
//!    chunks in which something may have changed hands during step 1 (at most
//!    [`MAX_CLOSING_CHUNKS`]): the *closing tick*. An item that moved between a
//!    player and a chest meanwhile is then stored in one of them. How the
//!    dragon fight stands and which portals and raids there are is copied in the
//!    same tick;
//! 3. the level data, once those writes ended, so every saved mob has the
//!    unique id its scores are stored under;
//! 4. a checkpoint of the world provider.
//!
//! Generated chunks nobody touched are written between passes: a crash loses
//! nothing with them, and a view full of them must not delay the next pass.
//!
//! A pass covers every dimension: its chunks and mobs are [`ActorRef`]s, and
//! what is copied in one tick is copied dimension by dimension.
//!
//! The tick only copies what is saved; the writes run in the background like
//! the ones of unloading chunks, at most [`MAX_WRITES_IN_FLIGHT`] at once.
//!
//! What keeps the data safe:
//!
//! - A chunk's dirty flag is cleared when it is copied, not when the write
//!   ends: an edit made meanwhile sets it again, and it is written again.
//! - A chunk being written, and the mobs written with it, carry
//!   [`SaveInFlight`], so no chunk and no mob is written a second time, or
//!   unloaded, until the write ends.
//! - A failed write marks the chunk dirty again. Players and level data are
//!   part of every pass. Each cause is logged once until a pass succeeds.
//! - A map without a record is written before every player and chunk, whichever
//!   save takes them: their items may name it ([`maps::without_record`]).
//! - Nothing else writes what a pass writes while it runs, and the final save
//!   waits for the writes in flight ([`before_final_save`]), so an older copy
//!   never lands last.
//!
//! No player and no chunk that exchanged something is written outside a closing
//! tick, since its record alone would double or lose what the other side has:
//!
//! - A player who leaves stays in the [`OnlineRoster`] until the next pass wrote
//!   its record ([`player_left`]). Its next join reads it there.
//! - A chunk in which something may have changed hands unloads only after the
//!   next pass ([`wait_for_pass`]).
//!
//! If many wait, or no pass is due, they ask for one ([`Autosave::ask`]).
//!
//! `/save hold` ([`SaveState`]) stops the writes of unloading chunks, waits
//! for the ones in flight and asks for a pass of its own, which ends by telling
//! the provider to leave its files alone ([`WorldProvider::hold_files`]). Then
//! nothing changes them until `/save resume`, which starts a pass at once. A
//! hold nobody resumes is warned about, and ends by itself when
//! [`MAX_WAITING_CHUNKS`] chunks wait in memory to be written.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::pin::Pin;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use crate::command::exec::SaveState;
use crate::config::AutosaveConfig;
use crate::dimension::{self, ActorRef, Dimension};
use crate::entity::components::{PlayerUuid, Position};
use crate::entity::mob::persistence::loose::kept::Ages;
use crate::entity::mob::persistence::{
    ChunkSnapshot, Exchanged, ListsWritten, MobUniqueId, Unsaved, actors_to_encode,
    chunks_awaiting_mob_writes, chunks_with_exchanges, encode_ahead, home_chunk, note_exchanges,
    note_waits, snapshot_in_passing, unsaved_chunks,
};
use crate::server::game::roster::OnlineRoster;
use crate::server::game::types::PlayerStores;
use crate::server::game::waits::Waits;
use crate::server::game::{maps, player_record};
use crate::storage::{ChunkColumn, PlayerData, WorldProvider};
use crate::world::ChunkPos;
use crate::world::chunk::ChunkRevision;
use crate::world::ecs::streaming::spawn_job;
use crate::world::ecs::{
    ChunkActorStore, ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags, ColumnLoads,
    SaveInFlight, UnloadWritesPaused,
};
use crate::world::inhabitants::FirstHome;
use crate::world::level_data;

const TICKS_PER_SECOND: u64 = 20;
/// Background writes at most. Each holds a copy of what it writes and a
/// thread of the blocking pool, which unload writes and storage reads share.
const MAX_WRITES_IN_FLIGHT: usize = 32;
/// Changed chunks copied in a pass's closing tick at most, next to every
/// player. Not measured, like the budget per tick.
const MAX_CLOSING_CHUNKS: usize = 64;
/// How often a pass copies what changed during it, within the budget per
/// tick, to get below [`MAX_CLOSING_CHUNKS`]. A world where more chunks than
/// that never stop changing closes its passes without the rest.
const MAX_CATCH_UPS: u32 = 8;
/// The wait before the pass `/save hold` or [`Autosave::ask`] asked for is tried
/// again when some of it could not be written.
const HOLD_RETRY_TICKS: u64 = 10 * TICKS_PER_SECOND;
/// Ticks between the warnings that a hold is still on.
const HOLD_WARNING_TICKS: u64 = 5 * 60 * TICKS_PER_SECOND;
/// Chunks a hold may keep in memory because they cannot be written, before it
/// ends by itself: running out of memory would lose all of them. Players who
/// left meanwhile count as well.
const MAX_WAITING_CHUNKS: usize = 4096;

/// Actors a tick encodes for a pass at most, next to its closing tick. An actor
/// takes a few microseconds, a mob more. A chunk with more items than that is
/// encoded bit by bit before it is copied; one with more mobs has a tick for
/// itself. Not measured, like the others.
const MAX_ENCODED: usize = 256;
/// Ticks a pass encodes ahead at most: whoever changes hundreds of items on
/// every tick does not keep it from ending.
const MAX_AHEAD: u32 = 400;
/// One pass in so many has the ages of what lies on the ground as they are. In
/// the others a chunk is not written because its items got older: after a crash
/// they are that much younger.
const PASSES_PER_AGE: u64 = 10;

/// More chunks than this that wait to unload, or more players who left, do not
/// wait for the next pass to be due. Not measured, like the others.
const MANY_WAITING: usize = 256;

/// The autosave of a world.
#[derive(Resource)]
pub struct Autosave {
    /// Ticks from the end of a pass to the start of the next; `None`: no
    /// periodic pass.
    interval: Option<u64>,
    saves_per_tick: usize,
    /// Ticks until the next pass starts; `None`: none is due.
    wait: Option<u64>,
    /// Somebody waits for a pass that starts after now ([`Self::ask`]).
    asked: bool,
    /// The `/save` state this last ran in.
    state: SaveState,
    /// Ticks since `/save hold`.
    held_for: u64,
    /// See [`MAX_WAITING_CHUNKS`].
    max_waiting: usize,
    /// Passes begun so far.
    passes: u64,
    pass: Option<Pass>,
    /// The provider was told to leave its files alone, and not yet that the
    /// hold is over ([`Self::release_files`]).
    files_held: bool,
    /// Untouched generated chunks to write until the next pass.
    untouched: VecDeque<ActorRef>,
    tx: mpsc::UnboundedSender<Finished>,
    rx: mpsc::UnboundedReceiver<Finished>,
    /// Writes that did not end yet, the ones in `queued` included.
    writes: usize,
    /// Copies whose write starts when one of the running ones ends. The lock
    /// is only there because futures are not `Sync`; nothing waits for it.
    queued: Mutex<VecDeque<Write>>,
    /// What storage holds of the chunks written here: a chunk whose mobs stood
    /// still is not written again, and one whose mobs moved without its ground.
    stored: HashMap<ActorRef, Copied>,
    /// Causes of failed writes logged since the last pass without one.
    reported: HashSet<String>,
    /// While [`Self::run`] runs: what waits in the dimensions it asked.
    waits: HashMap<Dimension, Arc<Waits>>,
}

/// One round of saving everything that changed.
struct Pass {
    /// Chunks still to copy.
    queue: VecDeque<ActorRef>,
    stage: Stage,
    /// See [`MAX_CATCH_UPS`].
    catch_ups: u32,
    /// The chunks in which something may have changed hands have their turn.
    /// Until then such a chunk is not copied.
    last: bool,
    /// Chunks to copy with those, because an actor went from them into one.
    later: Vec<ActorRef>,
    /// Ticks spent on [`encode_ahead`].
    ahead: u32,
    /// See [`PASSES_PER_AGE`].
    ages: Ages,
    /// Started for a `/save hold`, so it covers every change before the hold.
    hold: bool,
    saved: usize,
    failed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Chunks,
    /// The closing tick was copied.
    Closed,
    Level,
    Checkpoint,
    /// A hold's pass: the provider's files come to rest.
    Rest,
}

/// A copy and the job that writes it.
struct Write {
    written: Written,
    job: Pin<Box<dyn Future<Output = Result<(), String>> + Send>>,
}

/// What tells whether a chunk changed since it was copied.
#[derive(Debug, Clone, Copy)]
struct Copied {
    /// See [`actors_fingerprint`].
    actors: u64,
    /// Of its blocks, biomes and block entities.
    terrain: Option<ChunkRevision>,
}

/// What a background write wrote.
#[derive(Debug)]
enum Written {
    Chunk {
        chunk: ActorRef,
        pos: ChunkPos,
        /// Unique ids of the actors in the column, for [`ChunkActorStore`].
        actors: Vec<i64>,
        /// Those whose records the write deletes.
        removed: Vec<i64>,
        copied: Copied,
        /// The mobs in the column that are in the world.
        mobs: Vec<ActorRef>,
        /// Nothing had changed the chunk since it was generated.
        untouched: bool,
    },
    Player {
        uuid: Uuid,
        /// The record it left with, if it is not in the world.
        left: Option<Arc<PlayerData>>,
    },
    Level {
        deletes: Vec<Vec<u8>>,
    },
    Checkpoint,
    /// Nothing is written: the start or the end of a hold.
    Hold,
}

impl fmt::Display for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chunk { chunk, pos, .. } => {
                let dimension = chunk.dimension();
                write!(f, "chunk ({}, {}) of {dimension}", pos.x, pos.z)
            }
            Self::Player { uuid, .. } => write!(f, "player {uuid}"),
            Self::Level { .. } => f.write_str("the level data"),
            Self::Checkpoint => f.write_str("the world database's checkpoint"),
            Self::Hold => f.write_str("the last of the world database for a hold"),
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
/// it, in every dimension.
pub fn tick(world: &mut World) {
    dimension::each_world(world, note_exchanges);
    world.try_resource_scope(|world, mut autosave: Mut<Autosave>| autosave.run(world));
}

/// Whether passes save the players here, so that one who leaves has to wait for
/// the next ([`player_left`]).
pub(crate) fn saves_players(world: &World) -> bool {
    world.contains_resource::<Autosave>() && PlayerStores::of(world).is_some()
}

/// The player of `uuid` left with `record`. Written now, storage would have what
/// it put into a chest in neither place, and what it took in both, until a pass
/// saved the chest. So it waits for that pass, wherever the account goes
/// meanwhile, and as long as storage refuses it.
pub(crate) fn player_left(world: &mut World, uuid: Uuid, record: PlayerData) {
    let roster = world.resource::<OnlineRoster>();
    roster.leave_behind(uuid, record);
    let many = roster.left_behind_count() > MANY_WAITING;
    if let Some(mut autosave) = world.get_resource_mut::<Autosave>()
        && (many || autosave.interval.is_none())
    {
        autosave.ask();
    }
}

/// Those of the `expired` chunks that may unload only after the next pass:
/// something in them came from a player or went to one
/// ([`chunks_with_exchanges`]). Written on its own, the chunk would have it
/// while the player's record has it too, or neither, until that pass.
pub(crate) fn wait_for_pass(world: &mut World, expired: &[Entity]) -> HashSet<Entity> {
    if !world.contains_resource::<Autosave>() || world_provider(world).is_none() {
        return HashSet::new();
    }
    // Also what this tick did so far.
    note_exchanges(world);
    let waiting = chunks_with_exchanges(world, expired);
    let mut autosave = world.resource_mut::<Autosave>();
    // The pass under way may have them already.
    if autosave.pass.is_none()
        && (waiting.len() > MANY_WAITING || autosave.interval.is_none() && !waiting.is_empty())
    {
        autosave.ask();
    }
    waiting.into_iter().collect()
}

/// Makes the world ready for the save that ends the server: no older copy is
/// still being written, and no hold is on.
pub async fn before_final_save(world: &mut World) {
    dimension::each_world(world, note_exchanges);
    let busy = |autosave: &Autosave| autosave.writes > 0;
    settle(world, busy).await;
    world.try_resource_scope(|world, mut autosave: Mut<Autosave>| autosave.release_files(world));
    settle(world, busy).await;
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
            asked: false,
            state: SaveState::Running,
            held_for: 0,
            max_waiting: MAX_WAITING_CHUNKS,
            passes: 0,
            pass: None,
            files_held: false,
            untouched: VecDeque::new(),
            tx,
            rx,
            writes: 0,
            queued: Mutex::default(),
            stored: HashMap::new(),
            reported: HashSet::new(),
            waits: HashMap::new(),
        }
    }

    /// Starts a pass at once instead of when the next is due, or after the one
    /// that runs. While storage refuses writes that would only fail again, and
    /// during a hold nothing is written: the pass comes when they end.
    fn ask(&mut self) {
        self.asked = true;
        let able = self.state == SaveState::Running && self.reported.is_empty();
        if self.pass.is_none() && able {
            self.wait = Some(0);
        }
    }

    /// What waits in the current dimension. Nothing in a world changes while this
    /// runs, so each is asked once a tick.
    fn waits(&mut self, world: &World) -> Arc<Waits> {
        let waits = self.waits.entry(Dimension::of(world));
        waits
            .or_insert_with(|| Arc::new(Waits::reckon(world)))
            .clone()
    }

    /// The loaded chunks of every dimension with something to write; none when
    /// nothing stores them.
    fn unsaved(&mut self, world: &mut World) -> Vec<(ActorRef, Unsaved)> {
        if world_provider(world).is_none() {
            return Vec::new();
        }
        let mut all = Vec::new();
        for dimension in dimension::opened(world) {
            let chunks = dimension::within(world, dimension, |world| {
                let waits = self.waits(world);
                unsaved_chunks(world, &waits)
            });
            let chunks = chunks.unwrap_or_default().into_iter();
            all.extend(chunks.map(|(chunk, why)| (ActorRef::new(dimension, chunk), why)));
        }
        all
    }

    fn run(&mut self, world: &mut World) {
        self.waits.clear();
        self.run_pass(world);
        self.waits.clear();
    }

    fn run_pass(&mut self, world: &mut World) {
        while let Ok(finished) = self.rx.try_recv() {
            self.finished(world, finished);
        }
        self.follow_state(world);
        if self.state != SaveState::Running {
            self.watch_hold(world);
        }
        if self.state == SaveState::Held {
            return;
        }
        if self.pass.is_none() {
            match &mut self.wait {
                None => return,
                Some(0) if self.state == SaveState::Running || unloads_settled(world) => {
                    self.begin(world);
                }
                Some(ticks) => {
                    *ticks = ticks.saturating_sub(1);
                    self.save_untouched(world);
                    return;
                }
            }
        }
        self.advance(world);
    }

    /// `/save` ran: a hold and a resume both start a pass, at once or after
    /// the one that is running.
    fn follow_state(&mut self, world: &mut World) {
        let state = world
            .get_resource::<SaveState>()
            .copied()
            .unwrap_or_default();
        if state == self.state {
            return;
        }
        if state == SaveState::Running {
            world.remove_resource::<UnloadWritesPaused>();
        } else {
            world.init_resource::<UnloadWritesPaused>();
            self.held_for = 0;
        }
        self.state = state;
        match &mut self.pass {
            // Resumed before the hold's pass ended: it is an ordinary one, and
            // its end releases the files.
            Some(pass) => pass.hold = false,
            None => {
                self.wait = Some(0);
                self.release_files(world);
            }
        }
    }

    /// Reminds the operator of a hold that lasts, since nothing is saved
    /// meanwhile, and ends it before the chunks it keeps in memory use it up.
    fn watch_hold(&mut self, world: &mut World) {
        self.held_for += 1;
        let minutes = self.held_for / (60 * TICKS_PER_SECOND);
        let chunks = world
            .get_resource::<UnloadWritesPaused>()
            .map_or(0, |paused| paused.waiting);
        let players = world
            .get_resource::<OnlineRoster>()
            .map_or(0, OnlineRoster::left_behind_count);
        let waiting = chunks + players;
        if waiting >= self.max_waiting {
            error!(
                chunks,
                players,
                "`/save hold` ended by itself after {minutes} minutes: {chunks} chunks and \
                 {players} players who left were waiting in memory to be written. A copy of the world's files that is not \
                 finished may be damaged; make it again after a new `/save hold`"
            );
            world.insert_resource(SaveState::Running);
            self.follow_state(world);
        } else if self.held_for.is_multiple_of(HOLD_WARNING_TICKS) {
            warn!(
                waiting,
                "`/save hold` is on for {minutes} minutes: a crash now loses everything since \
                 then. Run `/save resume` once the backup is done"
            );
        }
    }

    fn begin(&mut self, world: &mut World) {
        self.asked = false;
        self.stored.retain(|chunk, _| chunk.get(world).is_some());
        self.untouched.clear();
        let (mut queue, mut with_actors) = (VecDeque::new(), Vec::new());
        for (chunk, why) in self.unsaved(world) {
            match why {
                Unsaved::Edited => queue.push_back(chunk),
                Unsaved::Actors => with_actors.push(chunk),
                // Exchanged ones have their turn right before the players
                // (`close`), whichever they are by then.
                // A backup goes on with what waited, too.
                Unsaved::Waiting if self.state == SaveState::Saving => queue.push_back(chunk),
                Unsaved::Exchanged | Unsaved::Waiting | Unsaved::Untouched => {}
            }
        }
        queue.extend(with_actors);
        self.passes += 1;
        // A backup is made of what a hold leaves.
        let hold = self.state == SaveState::Saving;
        let fresh = hold || self.passes.is_multiple_of(PASSES_PER_AGE);
        self.pass = Some(Pass {
            queue,
            stage: Stage::Chunks,
            catch_ups: 0,
            last: false,
            later: Vec::new(),
            ahead: 0,
            ages: if fresh { Ages::Fresh } else { Ages::Kept },
            hold,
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
            let mut queue = std::mem::take(&mut pass.queue);
            self.save_batch(world, &mut queue);
            if let Some(pass) = &mut self.pass {
                pass.queue = queue;
            }
            return;
        }
        if self.writes > 0 {
            return;
        }
        match pass.stage {
            Stage::Chunks => self.close(world),
            Stage::Closed => {
                pass.stage = Stage::Level;
                self.save_level(world);
            }
            Stage::Level => {
                pass.stage = Stage::Checkpoint;
                self.checkpoint(world);
            }
            Stage::Checkpoint if pass.hold && pass.failed == 0 => {
                pass.stage = Stage::Rest;
                self.hold_files(world);
            }
            Stage::Checkpoint | Stage::Rest => self.end(world),
        }
    }

    /// The pass has written every chunk it began with. First come the chunks in
    /// which something may have changed hands, then this copies in one tick all
    /// players and the chunks in which something may have changed hands since they
    /// were copied, so that what is stored of both is from one moment; or, if those
    /// are too many for one tick, sends them through the budget first. What only grew or flowed since is left to the next pass.
    fn close(&mut self, world: &mut World) {
        if self.pass.is_none() {
            return;
        }
        let mut changed: Vec<ActorRef> = self
            .unsaved(world)
            .into_iter()
            .filter(|&(_, why)| why == Unsaved::Exchanged)
            .map(|(chunk, _)| chunk)
            .collect();
        homes_first(world, &mut changed);
        let Some(pass) = &mut self.pass else {
            return;
        };
        if !std::mem::replace(&mut pass.last, true) {
            let mut later = std::mem::take(&mut pass.later);
            later.retain(|chunk| !changed.contains(chunk));
            later.extend(&changed);
            homes_first(world, &mut later);
            if !later.is_empty() {
                pass.queue = later.into();
                return;
            }
        }
        if changed.len() > MAX_CLOSING_CHUNKS {
            // Failed writes left theirs changed; copying them again now would
            // only fail again.
            if pass.catch_ups < MAX_CATCH_UPS && pass.failed == 0 {
                pass.catch_ups += 1;
                pass.queue = changed.into();
                return;
            }
            debug!(
                left = changed.len() - MAX_CLOSING_CHUNKS,
                "Autosave pass ends while more chunks change than its last tick copies"
            );
            changed.truncate(MAX_CLOSING_CHUNKS);
        }
        // Thousands of new items are not encoded in this tick either.
        if pass.ahead < MAX_AHEAD && encode_ahead_in(world, &changed, MAX_ENCODED) == MAX_ENCODED {
            pass.ahead += 1;
            return;
        }
        pass.stage = Stage::Closed;
        self.save_players(world);
        level_data::copy_closing(world);
        // No write is in flight, so none of these chunks has to wait. One a
        // mob crossed into is copied along; it was not copied this tick yet.
        let mut copied = HashSet::new();
        while !changed.is_empty() {
            copied.extend(changed.iter().copied());
            changed = self.save_chunks(world, &changed);
            changed.retain(|chunk| !copied.contains(chunk));
        }
    }

    /// Copies the next chunks of `queue` and starts writing them.
    fn save_batch(&mut self, world: &mut World, queue: &mut VecDeque<ActorRef>) {
        let mut left = self
            .saves_per_tick
            .min(MAX_WRITES_IN_FLIGHT.saturating_sub(self.writes));
        let mut awaiting = HashMap::new();
        dimension::each_world(world, |world| {
            awaiting.insert(Dimension::of(world), chunks_awaiting_mob_writes(world));
        });
        let mut chunks = Vec::new();
        let mut busy = Vec::new();
        while left > 0
            && let Some(chunk) = queue.pop_front()
        {
            // Unloaded since it was queued: saved then.
            let Some(entity) = chunk.get(world) else {
                continue;
            };
            let waits = entity.contains::<SaveInFlight>()
                || entity.get::<ChunkPosition>().is_some_and(|pos| {
                    awaiting
                        .get(&chunk.dimension())
                        .is_some_and(|awaiting| awaiting.contains(&pos.as_tuple()))
                });
            if waits {
                busy.push(chunk);
            } else {
                chunks.push(chunk);
                left -= 1;
            }
        }
        queue.extend(busy);
        if self.pass.as_ref().is_some_and(|pass| !pass.last) {
            let exchanged = with_exchanges(world, &chunks);
            chunks.retain(|chunk| !exchanged.contains(chunk));
        }
        // As many of them as a tick may encode, the first in any case.
        let (mut within, mut to_encode) = (0, 0);
        for actors in to_encode_in(world, &chunks) {
            if within > 0 && to_encode + actors > MAX_ENCODED {
                break;
            }
            within += 1;
            to_encode += actors;
        }
        for chunk in chunks.split_off(within).into_iter().rev() {
            queue.push_front(chunk);
        }
        let ahead = self.pass.as_ref().map_or(0, |pass| pass.ahead);
        if to_encode > MAX_ENCODED
            && ahead < MAX_AHEAD
            && encode_ahead_in(world, &chunks, MAX_ENCODED) == MAX_ENCODED
        {
            for chunk in chunks.into_iter().rev() {
                queue.push_front(chunk);
            }
            if let Some(pass) = &mut self.pass {
                pass.ahead += 1;
            }
            return;
        }
        let next = self.save_chunks(world, &chunks);
        queue.retain(|chunk| !next.contains(chunk));
        for chunk in next {
            queue.push_front(chunk);
        }
    }

    /// Between passes: writes the generated chunks nobody touched. One that
    /// was edited meanwhile, or into which a player threw something, is left to
    /// the next pass, which copies the players with it.
    fn save_untouched(&mut self, world: &mut World) {
        if self.state != SaveState::Running {
            return;
        }
        let mut batch = VecDeque::new();
        while batch.len() < self.saves_per_tick
            && let Some(chunk) = self.untouched.pop_front()
        {
            let flags = chunk
                .get(world)
                .and_then(|chunk| chunk.get::<ChunkStateFlags>());
            if flags.is_some_and(ChunkStateFlags::is_untouched) {
                batch.push_back(chunk);
            }
        }
        let exchanged = with_exchanges(world, batch.make_contiguous());
        batch.retain(|chunk| !exchanged.contains(chunk));
        if batch.is_empty() {
            return;
        }
        self.save_batch(world, &mut batch);
        for chunk in batch.into_iter().rev() {
            self.untouched.push_front(chunk);
        }
    }

    /// Copies every player, takes the records of those who left, and starts
    /// writing them to the configured stores.
    fn save_players(&mut self, world: &mut World) {
        let Some(stores) = PlayerStores::of(world) else {
            return;
        };
        let mut records = Vec::new();
        for dimension in dimension::opened(world) {
            dimension::within(world, dimension, |world| {
                let mut players = world.query_filtered::<Entity, With<PlayerUuid>>();
                records.extend(
                    players
                        .iter(world)
                        .filter_map(|player| player_record(world, player))
                        .map(|(uuid, data)| (uuid, Arc::new(data), None)),
                );
            });
        }
        // Who left is in no dimension.
        if let Some(roster) = world.get_resource::<OnlineRoster>() {
            let left = roster.left_behind().into_iter();
            records.extend(left.map(|(uuid, data)| (uuid, data.clone(), Some(data))));
        }
        for (uuid, data, left) in records {
            let stores = stores.clone();
            let maps = maps::without_record(world);
            self.start(world, Written::Player { uuid, left }, async move {
                maps.write_first().await;
                stores.save(uuid, &data).await
            });
        }
    }

    /// Copies `chunks` with their mobs and starts writing those that changed.
    /// Returns the chunks to write next (see [`crossed_into`]).
    fn save_chunks(&mut self, world: &mut World, chunks: &[ActorRef]) -> Vec<ActorRef> {
        let mut next = Vec::new();
        for dimension in Dimension::ALL {
            let here: Vec<Entity> = chunks
                .iter()
                .filter(|chunk| chunk.dimension() == dimension)
                .map(|chunk| chunk.entity())
                .collect();
            if here.is_empty() {
                continue;
            }
            let crossed = dimension::within(world, dimension, |world| {
                self.save_chunks_here(world, &here)
            });
            next.extend(crossed.unwrap_or_default());
        }
        next
    }

    /// [`Self::save_chunks`] for chunks of the current dimension.
    fn save_chunks_here(&mut self, world: &mut World, chunks: &[Entity]) -> Vec<ActorRef> {
        let Some((provider, dimension)) = world_provider(world) else {
            return Vec::new();
        };
        let here = Dimension::of(world);
        let ages = self.pass.as_ref().map_or(Ages::Fresh, |pass| pass.ages);
        let hold = self.pass.as_ref().is_some_and(|pass| pass.hold);
        let waits = self.waits(world);
        let snapshots = snapshot_in_passing(world, chunks, ages, &waits);
        let next = crossed_into(world, &snapshots);
        // One an actor went into would have to be written next, but it waits for
        // the players. Then the chunk the actor left waits with it.
        if let Some(pass) = &mut self.pass
            && !pass.last
            && !with_exchanges(world, &next).is_empty()
        {
            let waiting = chunks.iter().map(|&chunk| ActorRef::new(here, chunk));
            pass.later.extend(waiting);
            return Vec::new();
        }
        for ChunkSnapshot {
            chunk,
            pos,
            column,
            mobs,
            aged,
            stores_waits,
        } in snapshots
        {
            let Some(mut column) = column else {
                continue;
            };
            for &mob in &mobs {
                world.entity_mut(mob).remove::<Exchanged>();
            }
            let mut entity = world.entity_mut(chunk);
            let (mut dirty, mut untouched) = (false, false);
            if let Some(mut flags) = entity.get_mut::<ChunkStateFlags>() {
                (dirty, untouched) = (flags.is_dirty(), flags.is_untouched());
                flags.clear_dirty();
            }
            let saved = ActorRef::new(here, chunk);
            // The files a hold leaves have what waits as it is now.
            let old = dirty || hold && aged;
            let terrain = entity.get::<ChunkData>().map(|data| data.inner.revision());
            let copied = Copied {
                actors: actors_fingerprint(&column),
                terrain,
            };
            let stored = self.stored.get(&saved);
            let same = stored.is_some_and(|stored| stored.actors == copied.actors);
            if !old && same && column.removed_actors.is_empty() {
                continue;
            }
            column.terrain_stored =
                terrain.is_some() && stored.is_some_and(|stored| stored.terrain == terrain);
            note_waits(&mut entity, stores_waits);
            entity.insert(SaveInFlight);
            let actors: Vec<i64> = column.actors.iter().map(|actor| actor.unique_id).collect();
            if let Some(mut store) = entity.get_mut::<ChunkActorStore>() {
                store.writing = actors.clone();
            }
            for &mob in &mobs {
                world.entity_mut(mob).insert(SaveInFlight);
            }
            let mobs = mobs.into_iter().map(|mob| ActorRef::new(here, mob));
            let written = Written::Chunk {
                chunk: saved,
                pos,
                actors,
                removed: column.removed_actors.clone(),
                copied,
                mobs: mobs.collect(),
                untouched,
            };
            let provider = provider.clone();
            let maps = maps::without_record(world);
            self.start(world, written, async move {
                maps.write_first().await;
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

    /// Tells the provider to leave its files alone. Every way out of a hold
    /// leads through [`Self::release_files`].
    fn hold_files(&mut self, world: &World) {
        let Some((provider, _)) = world_provider(world) else {
            return;
        };
        self.files_held = true;
        self.start(world, Written::Hold, async move {
            provider.hold_files().await.map_err(|e| e.to_string())
        });
    }

    /// Ends what [`Self::hold_files`] began, which is no longer under way.
    fn release_files(&mut self, world: &World) {
        if std::mem::take(&mut self.files_held)
            && let Some((provider, _)) = world_provider(world)
        {
            self.start(world, Written::Hold, async move {
                provider.release_files().await.map_err(|e| e.to_string())
            });
        }
    }

    fn start(
        &mut self,
        world: &World,
        written: Written,
        write: impl Future<Output = Result<(), String>> + Send + 'static,
    ) {
        self.writes += 1;
        self.queued.get_mut().push_back(Write {
            written,
            job: Box::pin(write),
        });
        self.run_queued(world);
    }

    /// Starts queued writes while fewer than [`MAX_WRITES_IN_FLIGHT`] run.
    fn run_queued(&mut self, world: &World) {
        let queued = self.queued.get_mut();
        let runtime = world
            .get_resource::<ChunkManager>()
            .and_then(ChunkManager::runtime);
        while self.writes - queued.len() < MAX_WRITES_IN_FLIGHT
            && let Some(Write { written, job }) = queued.pop_front()
        {
            let mut report = Report {
                tx: self.tx.clone(),
                written: Some(written),
            };
            spawn_job(runtime, async move {
                let result = job.await;
                report.send(result);
            });
        }
    }

    /// A write ended: storage holds what was copied, or it stays unsaved.
    fn finished(&mut self, world: &mut World, Finished { written, result }: Finished) {
        self.writes -= 1;
        self.run_queued(world);
        let saved = result.is_ok();
        let what = written.to_string();
        match written {
            Written::Chunk {
                chunk,
                actors,
                removed,
                copied,
                mobs,
                untouched,
                ..
            } => {
                for mob in mobs {
                    if let Some(mut mob) = mob.get_mut(world) {
                        mob.remove::<SaveInFlight>();
                        if !saved {
                            mob.insert(Exchanged);
                        }
                    }
                }
                let mut lists = None;
                if let Some(mut entity) = chunk.get_mut(world) {
                    entity.remove::<SaveInFlight>();
                    if !saved && let Some(mut flags) = entity.get_mut::<ChunkStateFlags>() {
                        if untouched && !flags.is_dirty() {
                            flags.mark_untouched();
                        } else {
                            flags.mark_dirty();
                        }
                    }
                    if let Some(mut store) = entity.get_mut::<ChunkActorStore>() {
                        store.writing = Vec::new();
                        if saved {
                            let listed = actors.clone();
                            lists = Some(ListsWritten::from_lists(&store.stored, listed, removed));
                            store.stored = actors;
                        }
                    }
                }
                if let Some(lists) = lists {
                    lists.settle(world);
                }
                if saved {
                    self.stored.insert(chunk, copied);
                } else {
                    self.stored.remove(&chunk);
                }
            }
            Written::Player { uuid, left } => {
                if saved
                    && let Some(left) = left
                    && let Some(roster) = world.get_resource::<OnlineRoster>()
                {
                    roster.written(uuid, &left);
                }
            }
            Written::Level { deletes } => {
                if !saved {
                    level_data::restore_deletes(world, deletes);
                }
            }
            Written::Checkpoint | Written::Hold => {}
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
        // No unload is written during a hold's pass; were one, a file could
        // still change.
        let clean = pass.failed == 0 && (!pass.hold || unloads_settled(world));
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
            (SaveState::Running | SaveState::Held, _) if self.asked && clean => Some(0),
            // Without an interval somebody may still wait for what failed.
            (SaveState::Running | SaveState::Held, _) => self
                .interval
                .or((self.asked || !clean).then_some(HOLD_RETRY_TICKS)),
        };
        if self.state != SaveState::Held {
            self.release_files(world);
        }
        if self.interval.is_some() && self.state == SaveState::Running {
            self.untouched = self
                .unsaved(world)
                .into_iter()
                .filter(|&(_, why)| why == Unsaved::Untouched)
                .map(|(chunk, _)| chunk)
                .collect();
        }
    }
}

fn world_provider(world: &World) -> Option<(Arc<dyn WorldProvider>, i32)> {
    let manager = world.get_resource::<ChunkManager>()?;
    Some((manager.provider()?, manager.dimension()))
}

/// Runs `f` in each dimension some of `chunks` are in, with their places in
/// `chunks` and what they are there.
fn in_their_dimensions(
    world: &mut World,
    chunks: &[ActorRef],
    mut f: impl FnMut(&mut World, &[usize], &[Entity]),
) {
    for dimension in Dimension::ALL {
        let (places, here): (Vec<usize>, Vec<Entity>) = chunks
            .iter()
            .enumerate()
            .filter(|(_, chunk)| chunk.dimension() == dimension)
            .map(|(place, chunk)| (place, chunk.entity()))
            .unzip();
        if !here.is_empty() {
            dimension::within(world, dimension, |world| f(world, &places, &here));
        }
    }
}

/// Put the chunks somebody was generated with before all others of `chunks`, to
/// which these people may have walked: stored without the first home they would come
/// a second time after a crash ([`FirstHome`]).
fn homes_first(world: &World, chunks: &mut [ActorRef]) {
    chunks.sort_by_key(|chunk| {
        let chunk = chunk.get(world);
        !chunk.is_some_and(|chunk| chunk.contains::<FirstHome>())
    });
}

/// [`chunks_with_exchanges`] among chunks of any dimension.
fn with_exchanges(world: &mut World, chunks: &[ActorRef]) -> HashSet<ActorRef> {
    let mut found = HashSet::new();
    in_their_dimensions(world, chunks, |world, _, here| {
        let dimension = Dimension::of(world);
        let here = chunks_with_exchanges(world, here).into_iter();
        found.extend(here.map(|chunk| ActorRef::new(dimension, chunk)));
    });
    found
}

/// [`actors_to_encode`] for chunks of any dimension, in their order.
fn to_encode_in(world: &mut World, chunks: &[ActorRef]) -> Vec<usize> {
    let mut counts = vec![0; chunks.len()];
    in_their_dimensions(world, chunks, |world, places, here| {
        for (&place, count) in places.iter().zip(actors_to_encode(world, here)) {
            counts[place] = count;
        }
    });
    counts
}

/// [`encode_ahead`] for chunks of any dimension, `most` in all of them.
fn encode_ahead_in(world: &mut World, chunks: &[ActorRef], most: usize) -> usize {
    let mut encoded = 0;
    in_their_dimensions(world, chunks, |world, _, here| {
        if encoded < most {
            encoded += encode_ahead(world, here, most - encoded);
        }
    });
    encoded
}

/// Whether no write of an unloaded chunk is in flight or failed without its
/// chunk being back in its world.
fn unloads_settled(world: &World) -> bool {
    dimension::worlds(world).all(|world| {
        world
            .get_resource::<ColumnLoads>()
            .is_none_or(ColumnLoads::unloads_settled)
    })
}

/// Chunks that actors stored with the copied chunks have moved into and that
/// do not list them in storage. Writing a copied chunk takes the actor off its
/// list, so the chunk it is in now goes next: if it was written before the
/// actor came, a crash would otherwise lose one that was already saved. An
/// actor that went through a portal is in a chunk of another dimension.
pub(super) fn crossed_into(world: &World, snapshots: &[ChunkSnapshot]) -> Vec<ActorRef> {
    let mut left = HashSet::new();
    for snapshot in snapshots {
        let (Some(column), Some(store)) = (
            &snapshot.column,
            world.get::<ChunkActorStore>(snapshot.chunk),
        ) else {
            continue;
        };
        left.extend(store.stored.iter().copied().filter(|id| {
            !column.removed_actors.contains(id)
                && !column.actors.iter().any(|actor| actor.unique_id == *id)
        }));
    }
    if left.is_empty() {
        return Vec::new();
    }
    let here = Dimension::of(world);
    let mut next = Vec::new();
    for world in dimension::worlds(world) {
        let (Some(mut mobs), Some(manager)) = (
            world.try_query::<(&MobUniqueId, &Position)>(),
            world.get_resource::<ChunkManager>(),
        ) else {
            continue;
        };
        for (id, position) in mobs.iter(world).filter(|(id, _)| left.contains(&id.0)) {
            let (x, z) = home_chunk(Some(manager), position);
            let Some(chunk) = manager.get_by_coords(x, z) else {
                continue;
            };
            let listed = world
                .get::<ChunkActorStore>(chunk)
                .is_some_and(|store| store.stored.contains(&id.0));
            let copied = Dimension::of(world) == here
                && snapshots.iter().any(|snapshot| snapshot.chunk == chunk);
            let chunk = ActorRef::of(world, chunk);
            if !listed && !copied && !next.contains(&chunk) {
                next.push(chunk);
            }
        }
    }
    next
}

/// Tells whether two copies of a chunk hold the same actors in the same state,
/// in whatever order: saving one chunk's mobs reorders the others in the world.
fn actors_fingerprint(column: &ChunkColumn) -> u64 {
    let mut actors: Vec<_> = column
        .actors
        .iter()
        .map(|actor| (actor.unique_id, &actor.nbt))
        .collect();
    actors.sort_unstable();
    let mut hasher = DefaultHasher::new();
    actors.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests;
