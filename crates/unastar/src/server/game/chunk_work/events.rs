//! The blocks that wait for a tick, by chunk: the two lists of BDS 1.26.51, each with a
//! bound of [`PER_TICK`] a tick ([`super::queue`]).
//!
//! - Everything that waits for a look of its own is in the first: sand, liquids, coral,
//!   buttons, plants without their ground and so on (`technical/event_queue.json`, the
//!   scenes `kind`). They take each other's places: where a machine asks for more than a
//!   hundred a tick, a button beside it stays pressed.
//! - Fire is in the second, and has its hundred to itself (`event_queue_fire.json`).
//! - A wait belongs to a kind of block. When its turn comes and another block is there it
//!   does nothing, but it had its place; the same block set there again answers to it.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::queue::{Held, PER_TICK, Queue};
use super::{Column, column_of};

/// Most waits kept in chunks that are not loaded, all together. Those of further ones go
/// on from what was saved with the chunk (a safety limit, about a megabyte).
const MAX_AWAY: u64 = 1 << 17;

/// What a wait is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Kind {
    /// A look at the block, which knows what it does then (`super::scheduled`).
    Look,
    /// The look for ground below (`super::falling`).
    Fall,
    Liquid,
    /// In the list of its own.
    Fire,
}

pub(crate) const KINDS: [Kind; 4] = [Kind::Look, Kind::Fall, Kind::Liquid, Kind::Fire];

/// Something that waits, or whose turn it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Event {
    pub(crate) pos: IVec3,
    pub(crate) kind: Kind,
    /// The type of block that waits (not its state).
    pub(crate) block: u32,
}

/// Bits of a wait's number for its place in the chunk: 4 each for x and z, 10 for y.
const PLACE_BITS: u32 = 18;
const LOWEST: i32 = -512;

fn place(pos: IVec3) -> Option<u32> {
    let y = u32::try_from(pos.y - LOWEST).ok().filter(|y| *y < 1024)?;
    Some((pos.x & 15) as u32 | ((pos.z & 15) as u32) << 4 | y << 8)
}

fn at((x, z): Column, place: u32) -> IVec3 {
    IVec3::new(
        x << 4 | (place & 15) as i32,
        (place >> 8 & 1023) as i32 + LOWEST,
        z << 4 | (place >> 4 & 15) as i32,
    )
}

/// The waits of one chunk.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChunkEvents {
    queued: Queue,
    fires: Queue,
    /// What waits, by the number above the place's.
    names: Vec<(Kind, u32)>,
    numbers: HashMap<(Kind, u32), u32>,
    /// How often each place waits for a look.
    looks: HashMap<u32, u64>,
}

impl ChunkEvents {
    pub(crate) fn queue(&self, fire: bool) -> &Queue {
        if fire { &self.fires } else { &self.queued }
    }

    fn queue_mut(&mut self, fire: bool) -> &mut Queue {
        if fire {
            &mut self.fires
        } else {
            &mut self.queued
        }
    }

    fn len(&self) -> u64 {
        self.queued.len() + self.fires.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn names(&self) -> &[(Kind, u32)] {
        &self.names
    }

    /// The number of a wait. `None`: outside of every world, or too many kinds of blocks.
    pub(crate) fn number(&mut self, event: Event) -> Option<u32> {
        let name = (event.kind, event.block);
        let number = match self.numbers.get(&name) {
            Some(number) => *number,
            None => {
                let number = u32::try_from(self.names.len()).ok()?;
                if number >> (32 - PLACE_BITS) != 0 {
                    return None;
                }
                self.names.push(name);
                self.numbers.insert(name, number);
                number
            }
        };
        Some(number << PLACE_BITS | place(event.pos)?)
    }

    /// The event `what` stands for in `chunk`.
    pub(crate) fn event(&self, chunk: Column, what: u32) -> Option<Event> {
        let (kind, block) = *self.names.get((what >> PLACE_BITS) as usize)?;
        let pos = at(chunk, what & ((1 << PLACE_BITS) - 1));
        Some(Event { pos, kind, block })
    }

    /// Nothing that waits, with numbers for `names` in their order.
    pub(crate) fn named(names: Vec<(Kind, u32)>) -> Self {
        let numbers = names.iter().copied().zip(0..).collect();
        Self {
            names,
            numbers,
            ..Self::default()
        }
    }

    /// The two lists of a chunk that loaded, whose waits have the numbers of `self`.
    pub(crate) fn with(mut self, queued: Queue, fires: Queue) -> Self {
        let mut looks: HashMap<u32, u64> = HashMap::new();
        for queue in [&queued, &fires] {
            queue.tally(|what, times| {
                let name = self.names.get((what >> PLACE_BITS) as usize);
                if name.is_some_and(|(kind, _)| *kind == Kind::Look) {
                    *looks.entry(what & ((1 << PLACE_BITS) - 1)).or_default() += times;
                }
            });
        }
        (self.queued, self.fires, self.looks) = (queued, fires, looks);
        self
    }

    /// The time of its chunk is `now`.
    pub(crate) fn begin_at(&mut self, now: u64) {
        self.queued.begin_at(now);
        self.fires.begin_at(now);
    }

    fn add(&mut self, event: Event, due: u64, held: &mut Held) -> bool {
        let Some(what) = self.number(event) else {
            return false;
        };
        let added = self
            .queue_mut(event.kind == Kind::Fire)
            .push(due, what, held);
        if added && event.kind == Kind::Look {
            let place = what & ((1 << PLACE_BITS) - 1);
            *self.looks.entry(place).or_default() += 1;
        }
        added
    }

    fn take(&mut self, chunk: Column, now: u64, fire: bool, held: &mut Held) -> Vec<Event> {
        let taken = self.queue_mut(fire).take(now, PER_TICK, held);
        let mut events = Vec::with_capacity(taken.len());
        for what in taken {
            let Some(event) = self.event(chunk, what) else {
                continue;
            };
            let place = what & ((1 << PLACE_BITS) - 1);
            if event.kind == Kind::Look
                && let Some(looks) = self.looks.get_mut(&place)
            {
                *looks -= 1;
                if *looks == 0 {
                    self.looks.remove(&place);
                }
            }
            events.push(event);
        }
        events
    }
}

/// Everything in a dimension that waits for a tick, each by the clock of its chunk.
#[derive(Resource, Debug, Default)]
pub(crate) struct BlockEvents {
    /// Shared with a save that is under way: the next change copies.
    chunks: HashMap<Column, Arc<ChunkEvents>>,
    held: Held,
    /// How many wait in each chunk that is not loaded, and in all of them.
    away: HashMap<Column, u64>,
    away_total: u64,
    /// The limit was reached, and the log has it.
    full: bool,
}

impl BlockEvents {
    /// `event` waits until its chunk's clock is at `due`.
    pub(crate) fn add(&mut self, event: Event, due: u64) {
        let chunk = column_of(event.pos);
        let events = Arc::make_mut(self.chunks.entry(chunk).or_default());
        if events.add(event, due, &mut self.held) {
            return;
        }
        if !self.full {
            self.full = true;
            tracing::warn!(
                ?chunk,
                waiting = events.len(),
                "too many blocks wait for a tick here: what is asked for beyond that is dropped until some are done"
            );
        }
    }

    /// Whether the block at `pos` waits for a look.
    pub(crate) fn is_waiting(&self, pos: IVec3) -> bool {
        let looks = self.chunks.get(&column_of(pos)).map(|events| &events.looks);
        looks
            .zip(place(pos))
            .is_some_and(|(looks, place)| looks.contains_key(&place))
    }

    pub(crate) fn of(&self, chunk: Column) -> Option<&Arc<ChunkEvents>> {
        self.chunks.get(&chunk).filter(|events| !events.is_empty())
    }

    /// The next events of `chunk` that are over by `now`, from the list of the fires or the
    /// other: a hundred at most.
    pub(crate) fn take(&mut self, chunk: Column, now: u64, fire: bool) -> Vec<Event> {
        let Some(events) = self.chunks.get_mut(&chunk) else {
            return Vec::new();
        };
        if !events.queue(fire).is_due(now) {
            return Vec::new();
        }
        let events = Arc::make_mut(events);
        let taken = events.take(chunk, now, fire, &mut self.held);
        if events.is_empty() {
            self.chunks.remove(&chunk);
        }
        if self.held.packed == 0 {
            self.full = false;
        }
        taken
    }

    /// What waits in a chunk that loaded, whose time is `now`. What still waits here from
    /// before is newer.
    pub(crate) fn resume(&mut self, chunk: Column, mut events: ChunkEvents, now: u64) {
        if self.of(chunk).is_some() || events.is_empty() {
            return;
        }
        events.begin_at(now);
        for fire in [false, true] {
            let queue = events.queue_mut(fire);
            if !queue.adopt(&mut self.held) {
                tracing::warn!(
                    ?chunk,
                    "no room for all the block ticks this chunk was saved with"
                );
            }
        }
        self.chunks.insert(chunk, Arc::new(events));
    }

    /// `chunk` is unloaded: its waits stay, unless too many wait in such chunks. Then the
    /// record it was saved with has them.
    pub(crate) fn unloaded(&mut self, chunk: Column) {
        self.back(chunk);
        let Some(count) = self.of(chunk).map(|events| events.len()) else {
            return;
        };
        if self.away_total + count > MAX_AWAY {
            self.forget(chunk);
            return;
        }
        self.away.insert(chunk, count);
        self.away_total += count;
    }

    /// `chunk` is loaded again.
    pub(crate) fn back(&mut self, chunk: Column) {
        self.away_total -= self.away.remove(&chunk).unwrap_or(0);
    }

    pub(crate) fn forget(&mut self, chunk: Column) {
        if let Some(mut events) = self.chunks.remove(&chunk) {
            let events = Arc::make_mut(&mut events);
            events.queued.clear(&mut self.held);
            events.fires.clear(&mut self.held);
        }
    }

    /// The chunks something waits in.
    #[cfg(test)]
    pub(crate) fn chunks(&self) -> Vec<Column> {
        let mut chunks: Vec<_> = self.chunks.keys().copied().collect();
        chunks.sort_unstable();
        chunks
    }

    /// What waits one by one in `chunk` and until when, in the order of its lists.
    #[cfg(test)]
    pub(crate) fn listed(&self, chunk: Column) -> Vec<(Event, i64)> {
        let Some(events) = self.of(chunk) else {
            return Vec::new();
        };
        [false, true]
            .into_iter()
            .flat_map(|fire| events.queue(fire).heap())
            .filter_map(|(due, what)| Some((events.event(chunk, what)?, due)))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> &Held {
        &self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(pos: IVec3) -> Event {
        let kind = Kind::Look;
        Event {
            pos,
            kind,
            block: 7,
        }
    }

    #[test]
    fn a_place_in_a_chunk_has_a_number() {
        for pos in [
            IVec3::new(-1, -64, -16),
            IVec3::new(31, 319, 15),
            IVec3::new(-33, -512, 100),
            IVec3::new(5, 511, 0),
        ] {
            assert_eq!(at(column_of(pos), place(pos).unwrap()), pos);
        }
        assert_eq!(place(IVec3::Y * 512), None);
        assert_eq!(place(IVec3::Y * -513), None);
    }

    /// Fires have their own hundred, and each request of a block waits.
    #[test]
    fn the_two_lists_have_a_hundred_each() {
        let mut events = BlockEvents::default();
        for n in 0..150 {
            let pos = IVec3::new(n % 3, 60, 2);
            events.add(look(pos), 5);
            let kind = Kind::Fire;
            events.add(
                Event {
                    pos,
                    kind,
                    block: 9,
                },
                5,
            );
        }
        assert!(events.take((0, 0), 4, false).is_empty());
        assert_eq!(events.take((0, 0), 5, false).len(), 100);
        assert_eq!(events.take((0, 0), 5, true).len(), 100);
        assert!(events.is_waiting(IVec3::new(1, 60, 2)));
        assert_eq!(events.take((0, 0), 6, false).len(), 50);
        assert!(!events.is_waiting(IVec3::new(1, 60, 2)));
        assert_eq!(events.take((0, 0), 6, true).len(), 50);
        assert!(events.chunks().is_empty());
        assert_eq!(*events.held(), Held::default());
    }

    #[test]
    fn chunks_that_are_not_loaded_keep_only_so_many_waits() {
        let mut events = BlockEvents::default();
        for n in 0..=MAX_AWAY as i32 {
            events.add(look(IVec3::new(n & 15, n >> 8 & 255, n >> 4 & 15)), 1);
        }
        events.add(look(IVec3::X * 16), 1);
        events.unloaded((0, 0));
        assert_eq!(events.chunks(), [(1, 0)], "the first held too many");
        events.unloaded((1, 0));
        events.unloaded((1, 0));
        assert_eq!(events.away_total, 1, "counted once");
        events.back((1, 0));
        assert_eq!(events.away_total, 0);
        assert_eq!(events.take((1, 0), 1, false), [look(IVec3::X * 16)]);
        assert_eq!(*events.held(), Held::default());
    }
}
