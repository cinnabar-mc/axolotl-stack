//! The work of the blocks, one chunk after the other (BDS 1.26.51,
//! `docs/research/technical-bds-1.26.51.md`, L1).
//!
//! A chunk does all of its work before the next one starts: its random ticks, then its
//! command blocks ([`operator_blocks`]), then
//! what waits for this tick (scheduled ticks, sand looking down, liquids, fire), then its
//! block actors, then what the last update of the circuit decided
//! ([`super::redstone`]). Entities follow, then the circuit decides again.
//!
//! - Furnaces, hoppers, brewing stands, campfires and pistons share one random order,
//!   drawn anew every tick (`technical/order_rest.json`, `order_campfire.json`,
//!   `races.json`). Moves of pistons that end come before all of them: whether BDS
//!   draws those too is not measured (`provisional` in the row `world.chunk_ticking`).
//! - Around a player the chunks take their turns in a random order, drawn anew
//!   every [`ORDER_KEPT`] ticks and whenever another set of chunks ticks
//!   (`technical/chunks_player.json`).
//! - With ticking areas alone they go by z, then by x, but for one tick of every
//!   [`ORDER_KEPT`], which has an order of its own (`technical/chunks.json`).
//! - Only chunks that tick work. What waits in another one keeps its time, and all
//!   that is overdue comes in the first tick the chunk is back (L2 there): a chunk
//!   that stayed loaded and one that was unloaded behave alike.
//!
//! - Of the waits that end in one chunk and tick, the one that began earlier comes
//!   first, whatever it is: coral (45 ticks) dies before the water (5) that comes
//!   beside it in that tick, and that water still finds the sand (2) that loses its
//!   ground (`technical/order_rest.json`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;

use super::utility::campfire;
use super::{
    containers, falling, fire, liquids, operator_blocks, random_ticks, redstone, scheduled,
};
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

    /// Whether `chunk` has its turn right now.
    pub(crate) fn works(&self, chunk: Column) -> bool {
        self.turn.is_some() && self.places.get(&chunk).copied() == self.turn
    }
}

/// Of the six blocks around `pos`, on the sides `sides`, those whose chunk has yet to
/// have its turn in the running tick: a bit each.
pub(crate) fn sides_to_come<const N: usize>(world: &World, pos: IVec3, sides: [IVec3; N]) -> u8 {
    let Some(clock) = world.get_resource::<ChunkOrder>().map(ChunkOrder::clock) else {
        return 0;
    };
    let to_come = |side: IVec3| clock.of(column_of(pos + side)) < clock.ticks;
    (0..)
        .zip(sides)
        .fold(0, |bits, (bit, side)| bits | u8::from(to_come(side)) << bit)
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

/// When a wait ends, and its place among all waits that began: of two that end in one
/// tick the one that began earlier comes first, whatever waits (BDS 1.26.51,
/// `technical/order_rest.json`).
pub(crate) type Due = (u64, u64);

/// Later than every wait.
const NEVER: Due = (u64::MAX, u64::MAX);

/// Positions waiting for a tick, by the chunk whose turn they come in.
#[derive(Debug, Default)]
pub(crate) struct ChunkWaits {
    due: HashMap<Column, BTreeMap<Due, IVec3>>,
    /// How many wait in each chunk that is not loaded, and in all of them.
    away: HashMap<Column, usize>,
    away_total: usize,
}

impl ChunkWaits {
    pub(crate) fn add(&mut self, pos: IVec3, at: u64) {
        /// How many waits began, of every kind.
        static BEGAN: AtomicU64 = AtomicU64::new(0);
        let due = (at, BEGAN.fetch_add(1, Ordering::Relaxed));
        let chunk = self.due.entry(column_of(pos)).or_default();
        chunk.insert(due, pos);
    }

    /// The first wait in `chunk`, if it is over by `now`.
    pub(crate) fn first(&self, chunk: Column, now: u64) -> Option<Due> {
        let (due, _) = self.due.get(&chunk)?.first_key_value()?;
        (due.0 <= now).then_some(*due)
    }

    /// Take the first position in `chunk` whose wait is over by `now` and ends before
    /// `until`.
    pub(crate) fn pop(&mut self, chunk: Column, now: u64, until: Due) -> Option<IVec3> {
        self.first(chunk, now).filter(|due| *due < until)?;
        let waits = self.due.get_mut(&chunk)?;
        let (_, pos) = waits.pop_first()?;
        if waits.is_empty() {
            self.due.remove(&chunk);
        }
        Some(pos)
    }

    /// Take all of `chunk` that is over by `now` and ends before `until`.
    pub(crate) fn take(&mut self, chunk: Column, now: u64, until: Due) -> Vec<IVec3> {
        std::iter::from_fn(|| self.pop(chunk, now, until)).collect()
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
            left.extend(
                waits
                    .iter()
                    .map(|((at, _), pos)| (*pos, at.saturating_sub(now))),
            );
        }
        left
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
        let count = waits.len();
        if self.away_total + count > MAX_AWAY {
            let forgotten = self.due.remove(&chunk).unwrap_or_default();
            return forgotten.into_values().collect();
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

/// Turns new terrain waits for its neighbours at most (ours: a ticking area can end
/// beside chunks nobody loads).
const MOST_TURNS: u32 = 200;

/// New chunks with something to do that have not begun: the turns they had meanwhile.
/// BDS 1.26.51 begins in the tick the last of the eight neighbours comes in, or up to 5
/// later (`liquids_settling.json`); so water does not stop at an edge that is not there
/// yet.
#[derive(Resource, Debug, Default)]
pub(crate) struct NewTerrain(HashMap<Column, u32>);

/// The chunk at `chunk` was just made, and not read from storage. `waits`: whether the
/// generator left it something to do.
pub(crate) fn made(world: &mut World, chunk: Column, waits: bool) {
    if waits {
        world
            .get_resource_or_init::<NewTerrain>()
            .0
            .insert(chunk, 0);
    }
}

/// Whether what waits in `chunk`, which has its turn, may end.
fn has_begun(world: &mut World, chunk: Column) -> bool {
    let waiting = world.get_resource::<NewTerrain>();
    if waiting.is_none_or(|new| !new.0.contains_key(&chunk)) {
        return true;
    }
    let (x, z) = chunk;
    let complete = world.get_resource::<ChunkManager>().is_none_or(|chunks| {
        (x - 1..=x + 1).all(|x| (z - 1..=z + 1).all(|z| chunks.contains_coords(x, z)))
    });
    let new = &mut world.resource_mut::<NewTerrain>().0;
    let turns = new.get(&chunk).copied().unwrap_or(0);
    if complete || turns >= MOST_TURNS {
        new.remove(&chunk);
        return true;
    }
    new.insert(chunk, turns + 1);
    false
}

/// Observer: what waits in a chunk that is back counts as loaded again.
fn chunk_loaded(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    gravity: Option<ResMut<falling::GravityChecks>>,
    scheduled: Option<ResMut<scheduled::ScheduledBlocks>>,
    liquids: Option<ResMut<liquids::Liquids>>,
    fires: Option<ResMut<fire::FireTicks>>,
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
    if let Some(mut fires) = fires {
        fires.waits.loaded(at);
    }
}

/// Observer: a chunk that is unloaded keeps what waits in it, up to a limit.
fn chunk_unloaded(
    removed: On<Remove, ChunkData>,
    chunks: Query<&ChunkData>,
    gravity: Option<ResMut<falling::GravityChecks>>,
    scheduled: Option<ResMut<scheduled::ScheduledBlocks>>,
    liquids: Option<ResMut<liquids::Liquids>>,
    fires: Option<ResMut<fire::FireTicks>>,
    new: Option<ResMut<NewTerrain>>,
) {
    let Ok(chunk) = chunks.get(removed.entity) else {
        return;
    };
    let at = (chunk.inner.x, chunk.inner.z);
    if let Some(mut new) = new.filter(|new| !new.0.is_empty()) {
        new.0.remove(&at);
    }
    if let Some(mut gravity) = gravity {
        gravity.unloaded(at);
    }
    if let Some(mut scheduled) = scheduled {
        scheduled.unloaded(at);
    }
    if let Some(mut liquids) = liquids {
        liquids.unloaded(at);
    }
    if let Some(mut fires) = fires {
        fires.unloaded(at);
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
            let flags = world.get::<ChunkStateFlags>(*chunk);
            world.get::<ChunkData>(*chunk).is_some()
                && flags.is_none_or(ChunkStateFlags::is_ticking)
        })
        .map(|(at, _)| at)
        .collect()
}

/// What waits in a chunk: sand that looks down, scheduled ticks, liquids, fire. How to
/// find its first wait that is over, and how to act on those that end before another.
type Kind = (
    fn(&World, Column, u64) -> Option<Due>,
    fn(&mut World, Column, u64, Due),
);
const KINDS: [Kind; 4] = [
    (falling::first, falling::check_chunk),
    (scheduled::first, scheduled::tick_chunk),
    (liquids::first, liquids::tick_chunk),
    (fire::first, fire::tick_chunk),
];

/// Act on every wait of `chunk` that is over, in the order they began.
fn end_waits(world: &mut World, chunk: Column) {
    let now = world.resource::<ChunkOrder>().clock.of(chunk);
    loop {
        // What begins to wait now ends a tick later at the earliest, so the others'
        // first waits stay the limit while one kind goes on.
        let mut firsts: Vec<(Due, usize)> = KINDS
            .iter()
            .enumerate()
            .filter_map(|(kind, (first, _))| Some((first(world, chunk, now)?, kind)))
            .collect();
        firsts.sort_unstable();
        let Some(&(_, kind)) = firsts.first() else {
            return;
        };
        if !has_begun(world, chunk) {
            return;
        }
        let until = firsts.get(1).map_or(NEVER, |(due, _)| *due);
        KINDS[kind].1(world, chunk, now, until);
    }
}

/// The block actors of a chunk that do something by themselves.
#[derive(Default)]
struct Actors {
    /// Furnaces, hoppers and brewing stands.
    containers: Vec<IVec3>,
    campfires: Vec<IVec3>,
}

enum Actor {
    Container(IVec3),
    Campfire(IVec3),
    /// A piston that starts to move, and whether out.
    Piston((IVec3, bool)),
}

/// The block actors of `chunk` have their turns, in an order drawn anew each time.
fn act(world: &mut World, chunk: Column, actors: Actors, hoppers_move: bool) {
    let mut all: Vec<Actor> = (actors.containers.into_iter().map(Actor::Container))
        .chain(actors.campfires.into_iter().map(Actor::Campfire))
        .chain(
            redstone::starting_pistons(world, chunk)
                .into_iter()
                .map(Actor::Piston),
        )
        .collect();
    if all.len() > 1 {
        all.shuffle(&mut world.resource_mut::<ChunkOrder>().rng);
    }
    for actor in all {
        match actor {
            Actor::Container(pos) => containers::tick_one(world, pos, hoppers_move),
            Actor::Campfire(pos) => campfire::cook(world, pos),
            Actor::Piston(piston) => redstone::start_piston(world, piston),
        }
    }
}

/// System (exclusive: edits chunks), once a server tick: every chunk that ticks
/// does its work, one after the other.
pub(crate) fn tick_chunks(world: &mut World) {
    // What the circuit changed in the last tick is heard before any chunk's clock goes
    // on: water beside a block that a piston took waits from the tick it was taken.
    redstone::begin(world);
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
    let hoppers_move = redstone::hopper_tick(world);
    operator_blocks::begin(world, &chunks);
    let mut containers = containers::ticking_by_chunk(world);
    let mut campfires = campfire::cooking_by_chunk(world);
    liquids::hold(world);
    for (chunk, place) in chunks.into_iter().zip(0..) {
        world.resource_mut::<ChunkOrder>().turn(Some(place));
        if let Some(speed) = random_ticks {
            random_ticks::tick_chunk(world, chunk, speed);
        }
        operator_blocks::tick_chunk(world, chunk);
        #[cfg(test)]
        if let Some(meddle) = world.get_resource::<Meddling>().map(|with| with.0.clone()) {
            meddle(world, chunk);
        }
        // From here on nothing may count on what was before: a command can have changed
        // any block and queue, or the chunk is gone. Each step looks for its blocks
        // when it comes to them.
        end_waits(world, chunk);
        let actors = Actors {
            containers: containers.remove(&chunk).unwrap_or_default(),
            campfires: campfires.remove(&chunk).unwrap_or_default(),
        };
        if redstone::is_busy(world, chunk) {
            // The circuit's changes of a chunk are told together, in order.
            super::blocks::together::in_order(world, |world| {
                redstone::land_pistons(world, chunk);
                act(world, chunk, actors, hoppers_move);
                redstone::carry_out(world, chunk);
            });
        } else {
            act(world, chunk, actors, hoppers_move);
        }
    }
    redstone::finish(world);
    world.resource_mut::<ChunkOrder>().turn(None);
    liquids::send(world);
}

/// What a test does to the world in the turn of a chunk, where its commands run.
#[cfg(test)]
#[derive(Resource)]
pub(crate) struct Meddling(pub(crate) Meddle);

#[cfg(test)]
type Meddle = Arc<dyn Fn(&mut World, Column) + Send + Sync>;

/// A tick in which every chunk that ticks does nothing but `work` on what is due.
#[cfg(test)]
pub(crate) fn tick_alone(world: &mut World, work: fn(&mut World, Column, u64, Due)) {
    let ticking = ticking_chunks(world);
    let mut order = world.get_resource_or_init::<ChunkOrder>();
    order.next(ticking, false);
    let chunks = order.order().to_vec();
    for (chunk, place) in chunks.into_iter().zip(0..) {
        let mut order = world.resource_mut::<ChunkOrder>();
        order.turn(Some(place));
        let now = order.clock.of(chunk);
        work(world, chunk, now, NEVER);
    }
    world.resource_mut::<ChunkOrder>().turn(None);
}

#[cfg(test)]
mod tests;
