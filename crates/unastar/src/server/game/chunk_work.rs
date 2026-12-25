//! The work of the blocks, one chunk after the other (BDS 1.26.51,
//! `docs/research/technical-bds-1.26.51.md`, L1).
//!
//! A chunk does all of its work before the next one starts: its random ticks,
//! then what waits for this tick (scheduled ticks, sand looking down, liquids).
//! Block actors, pistons and the circuit still run over the whole world, after
//! all chunks (decision 0151).
//!
//! - Around a player the chunks take their turns in a random order, drawn anew
//!   every [`ORDER_KEPT`] ticks and whenever another set of chunks ticks
//!   (`technical/chunks_player.json`).
//! - With ticking areas alone they go by z, then by x, but for one tick of every
//!   [`ORDER_KEPT`], which has an order of its own (`technical/chunks.json`).
//! - Only chunks that tick work. What waits in another one keeps its time, and all
//!   that is overdue comes in the first tick the chunk is back (L2 there): a chunk
//!   that stayed loaded and one that was unloaded behave alike.
//!
//! How sand, scheduled ticks and liquids of one chunk and tick stand among
//! themselves is not measured: here sand comes first, liquids last.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;

use super::{falling, liquids, random_ticks, scheduled};
use crate::entity::components::Player;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkStateFlags};

/// A chunk's coordinates.
pub(crate) type Column = (i32, i32);

/// Game ticks for which the chunks keep the order they tick in.
const ORDER_KEPT: u64 = 20;
/// Most waiting blocks kept, for each kind of wait, in chunks that are not loaded;
/// what waits in further ones is forgotten (a safety limit, some megabytes).
const MAX_AWAY: usize = 1 << 17;

pub(crate) fn column_of(pos: IVec3) -> Column {
    (pos.x >> 4, pos.z >> 4)
}

/// The time of each chunk. A chunk's clock goes on when its turn comes, so while the
/// chunks work, those still to come are a tick behind: a wait that starts in one of
/// them ends a tick sooner, whoever started it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Clock {
    ticks: u64,
    /// Each ticking chunk's place in the order of the tick.
    places: Arc<HashMap<Column, u32>>,
    /// The place of the chunk that works now.
    turn: Option<u32>,
}

impl Clock {
    /// The time in `chunk`. One that does not tick is behind while others work.
    pub(crate) fn of(&self, chunk: Column) -> u64 {
        let had_its_turn = |turn| self.places.get(&chunk).is_some_and(|place| *place <= turn);
        if self.turn.is_none_or(had_its_turn) {
            self.ticks
        } else {
            self.ticks - 1
        }
    }
}

/// The time in the chunk of `pos`, which its waits count from.
pub(crate) fn time_at(world: &World, pos: IVec3) -> u64 {
    world
        .get_resource::<ChunkOrder>()
        .map_or(0, |order| order.clock.of(column_of(pos)))
}

/// The order the chunks take their turns in.
#[derive(Resource)]
pub(crate) struct ChunkOrder {
    clock: Clock,
    /// The chunks in the order they tick.
    order: Vec<Column>,
    /// `order` goes by z, then x.
    sorted: bool,
    rng: StdRng,
}

impl Default for ChunkOrder {
    fn default() -> Self {
        Self::seeded(rand::random())
    }
}

impl ChunkOrder {
    pub(crate) fn seeded(seed: u64) -> Self {
        Self {
            clock: Clock::default(),
            order: Vec::new(),
            sorted: true,
            rng: StdRng::seed_from_u64(seed),
        }
    }

    /// Begin the next tick, in which the chunks `ticking` (each once) take turns,
    /// `beside_players` or of ticking areas alone.
    pub(crate) fn next(&mut self, mut ticking: Vec<Column>, beside_players: bool) {
        self.clock.ticks += 1;
        let redraw = self.clock.ticks.is_multiple_of(ORDER_KEPT);
        let same = ticking.len() == self.order.len()
            && ticking
                .iter()
                .all(|chunk| self.clock.places.contains_key(chunk));
        let sorted = !beside_players && !redraw;
        if same && !redraw && sorted == self.sorted {
            return;
        }
        ticking.sort_unstable_by_key(|(x, z)| (*z, *x));
        if !sorted {
            ticking.shuffle(&mut self.rng);
        }
        self.sorted = sorted;
        self.clock.places = Arc::new(ticking.iter().copied().zip(0..).collect());
        self.order = ticking;
    }

    pub(crate) fn order(&self) -> &[Column] {
        &self.order
    }

    /// The turn of the chunk at `place` in the order begins; `None`: all are done.
    pub(crate) fn turn(&mut self, place: Option<u32>) {
        self.clock.turn = place;
    }

    pub(crate) fn clock(&self) -> &Clock {
        &self.clock
    }
}

/// Positions waiting for a tick, by the chunk whose turn they come in.
#[derive(Debug, Default)]
pub(crate) struct Waits {
    due: HashMap<Column, BTreeMap<u64, VecDeque<IVec3>>>,
    /// How many wait in each chunk that is not loaded, and in all of them.
    away: HashMap<Column, usize>,
    away_total: usize,
}

impl Waits {
    pub(crate) fn add(&mut self, pos: IVec3, at: u64) {
        let chunk = self.due.entry(column_of(pos)).or_default();
        chunk.entry(at).or_default().push_back(pos);
    }

    /// Take the next position of `chunk` due by `now`, the longest due first, in
    /// the order they were added.
    pub(crate) fn pop(&mut self, chunk: Column, now: u64) -> Option<IVec3> {
        let waits = self.due.get_mut(&chunk)?;
        let mut first = waits.first_entry().filter(|first| *first.key() <= now)?;
        let pos = first.get_mut().pop_front();
        if first.get().is_empty() {
            first.remove();
        }
        if waits.is_empty() {
            self.due.remove(&chunk);
        }
        pos
    }

    /// Take all of `chunk` that is due by `now`.
    pub(crate) fn take(&mut self, chunk: Column, now: u64) -> Vec<IVec3> {
        std::iter::from_fn(|| self.pop(chunk, now)).collect()
    }

    /// Every position that waits and the ticks it still does.
    pub(crate) fn left(&self, world: &World) -> Vec<(IVec3, u64)> {
        let clock = world
            .get_resource::<ChunkOrder>()
            .map(|order| order.clock.clone())
            .unwrap_or_default();
        let mut left = Vec::new();
        for (chunk, waits) in &self.due {
            let now = clock.of(*chunk);
            for (at, these) in waits {
                let ticks = at.saturating_sub(now);
                left.extend(these.iter().map(|pos| (*pos, ticks)));
            }
        }
        left
    }

    /// Whether something in `chunk` is due by `now`.
    pub(crate) fn is_due(&self, chunk: Column, now: u64) -> bool {
        let first = self.due.get(&chunk).and_then(BTreeMap::first_key_value);
        first.is_some_and(|(at, _)| *at <= now)
    }

    /// The chunks something waits in.
    #[cfg(test)]
    pub(crate) fn chunks(&self) -> Vec<Column> {
        let mut chunks: Vec<_> = self.due.keys().copied().collect();
        chunks.sort_unstable();
        chunks
    }

    /// `chunk` is unloaded: its waits stay, or are returned as forgotten when too
    /// many wait in such chunks.
    pub(crate) fn unloaded(&mut self, chunk: Column) -> Vec<IVec3> {
        self.loaded(chunk);
        let Some(waits) = self.due.get(&chunk) else {
            return Vec::new();
        };
        let count = waits.values().map(VecDeque::len).sum::<usize>();
        if self.away_total + count > MAX_AWAY {
            let forgotten = self.due.remove(&chunk).unwrap_or_default();
            return forgotten.into_values().flatten().collect();
        }
        self.away.insert(chunk, count);
        self.away_total += count;
        Vec::new()
    }

    pub(crate) fn loaded(&mut self, chunk: Column) {
        self.away_total -= self.away.remove(&chunk).unwrap_or(0);
    }
}

pub(crate) fn install(world: &mut World) {
    world.init_resource::<ChunkOrder>();
    world.init_resource::<falling::GravityChecks>();
    world.init_resource::<scheduled::ScheduledBlocks>();
    world.add_observer(chunk_loaded);
    world.add_observer(chunk_unloaded);
}

/// Observer: what waits in a chunk that is back counts as loaded again.
fn chunk_loaded(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    gravity: Option<ResMut<falling::GravityChecks>>,
    scheduled: Option<ResMut<scheduled::ScheduledBlocks>>,
    liquids: Option<ResMut<liquids::Liquids>>,
) {
    let Ok(chunk) = chunks.get(added.entity) else {
        return;
    };
    let at = (chunk.inner.x, chunk.inner.z);
    if let Some(mut gravity) = gravity {
        gravity.waits.loaded(at);
    }
    if let Some(mut scheduled) = scheduled {
        scheduled.waits.loaded(at);
    }
    if let Some(mut liquids) = liquids {
        liquids.waits.loaded(at);
    }
}

/// Observer: a chunk that is unloaded keeps what waits in it, up to a limit.
fn chunk_unloaded(
    removed: On<Remove, ChunkData>,
    chunks: Query<&ChunkData>,
    gravity: Option<ResMut<falling::GravityChecks>>,
    scheduled: Option<ResMut<scheduled::ScheduledBlocks>>,
    liquids: Option<ResMut<liquids::Liquids>>,
) {
    let Ok(chunk) = chunks.get(removed.entity) else {
        return;
    };
    let at = (chunk.inner.x, chunk.inner.z);
    if let Some(mut gravity) = gravity {
        gravity.unloaded(at);
    }
    if let Some(mut scheduled) = scheduled {
        scheduled.unloaded(at);
    }
    if let Some(mut liquids) = liquids {
        liquids.unloaded(at);
    }
}

/// The loaded chunks that tick. A chunk without flags, which only tests have, does.
fn ticking_chunks(world: &World) -> Vec<Column> {
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return Vec::new();
    };
    chunks
        .iter()
        .filter(|(_, chunk)| {
            world
                .get::<ChunkStateFlags>(*chunk)
                .is_none_or(ChunkStateFlags::is_ticking)
        })
        .map(|(at, _)| at)
        .collect()
}

/// System (exclusive: edits chunks), once a server tick: every chunk that ticks
/// does its work, one after the other.
pub(crate) fn tick_chunks(world: &mut World) {
    let ticking = ticking_chunks(world);
    let beside_players = world
        .query_filtered::<(), With<Player>>()
        .iter(world)
        .next()
        .is_some();
    let mut order = world.get_resource_or_init::<ChunkOrder>();
    order.next(ticking, beside_players);
    let chunks = order.order().to_vec();
    let random_ticks = random_ticks::begin(world);
    liquids::hold(world);
    for (chunk, place) in chunks.into_iter().zip(0..) {
        world.resource_mut::<ChunkOrder>().turn(Some(place));
        if let Some(speed) = random_ticks {
            random_ticks::tick_chunk(world, chunk, speed);
        }
        falling::check_chunk(world, chunk);
        scheduled::tick_chunk(world, chunk);
        liquids::tick_chunk(world, chunk);
    }
    world.resource_mut::<ChunkOrder>().turn(None);
    liquids::send(world);
}

#[cfg(test)]
mod tests;
