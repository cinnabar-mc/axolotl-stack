//! What waits in a chunk, as BDS 1.26.51 keeps it (`technical/event_queue.json`,
//! `docs/research/block-event-queue.md`): a binary heap by the time a wait ends, and by
//! nothing else, of which a tick takes [`PER_TICK`] at most. Every request waits, also a
//! second one for the same block. Of waits that end in one tick the order is that of the
//! heap's array, so the array is kept as BDS keeps it.
//!
//! **Memory.** BDS keeps every wait for good. Here the first [`EXACT`] waits of a server
//! are kept so, 8 bytes each, and the first [`EXACT_IN_CHUNK`] of every chunk whatever the
//! others hold. Further ones are packed: none is lost and each comes in its time, a hundred
//! a tick, but those of one tick come in the order of their places. A machine asks for the
//! same places again and again, and a list that was there before costs 4 bytes. At
//! [`PACKED_IN_CHUNK`] or [`PACKED`] bytes a chunk takes no more waits until some are done.
//! No step here costs more for a longer queue, but for the logarithm of the heap.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

/// Most waits a chunk works off in a tick, from each of its two lists.
pub(crate) const PER_TICK: usize = 100;
/// Waits kept one by one: of all chunks together, and of each chunk in any case.
pub(crate) const EXACT: usize = 1_000_000;
pub(crate) const EXACT_IN_CHUNK: usize = 4096;
/// Bytes of packed waits (a safety limit): of a chunk, and of all together.
pub(crate) const PACKED_IN_CHUNK: usize = 4 << 20;
pub(crate) const PACKED: usize = 64 << 20;
/// Waits for one tick that are packed at the latest.
const PART: usize = 1 << 16;
/// What a list costs besides its bytes, about.
const LIST_COST: usize = 96;
const SEGMENT_COST: usize = size_of::<Segment>();

/// What the queues of a server hold together.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) exact: usize,
    pub(crate) packed: usize,
}

/// A list of waits: sorted, the distance to the one before and how often each is there.
#[derive(Debug, Clone)]
struct List {
    bytes: Arc<[u8]>,
    segments: u32,
}

/// The waits of one list, `after` ticks behind those before them.
#[derive(Debug, Clone, Copy)]
struct Segment {
    list: u16,
    after: u16,
}

/// Waits for one tick that is still to come.
#[derive(Debug, Clone, Default)]
struct Bucket {
    parts: Vec<u16>,
    loose: Vec<u32>,
}

/// Where the first segment is read.
#[derive(Debug, Clone, Default)]
struct Cursor {
    at: usize,
    what: u32,
    again: u32,
}

/// The waits of one list of a chunk. What waits is a number its owner gives a meaning.
#[derive(Debug, Clone, Default)]
pub(crate) struct Queue {
    /// Times are kept as ticks since this one.
    since: i64,
    heap: Vec<(u32, u32)>,
    /// Those over the exact ones, by the tick they wait for while it is to come...
    later: BTreeMap<u32, Bucket>,
    /// ... and packed one behind the other once it is there.
    segments: VecDeque<Segment>,
    /// The tick of the first segment, and of the last.
    first: u32,
    last: u32,
    cursor: Cursor,
    lists: Vec<Option<List>>,
    known: HashMap<Arc<[u8]>, u16>,
    free: Vec<u16>,
    /// How many wait in `later` and `segments`, and the bytes they take.
    packed: u64,
    bytes: usize,
}

fn put(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push(value as u8 | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

/// The number at `at`; `None` behind the end or when it is none.
fn get(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

fn pack(mut waits: Vec<u32>) -> Vec<u8> {
    waits.sort_unstable();
    let mut bytes = Vec::with_capacity(waits.len() * 2);
    let mut before = 0;
    for same in waits.chunk_by(|a, b| a == b) {
        let more = same.len() as u64 - 1;
        put(
            &mut bytes,
            u64::from(same[0] - before) << 1 | u64::from(more > 0),
        );
        if more > 0 {
            put(&mut bytes, more);
        }
        before = same[0];
    }
    bytes
}

impl Cursor {
    /// The next wait of the list `bytes`.
    fn next(&mut self, bytes: &[u8]) -> Option<u32> {
        if self.again > 0 {
            self.again -= 1;
            return Some(self.what);
        }
        let step = get(bytes, &mut self.at)?;
        self.what = self.what.wrapping_add((step >> 1) as u32);
        if step & 1 == 1 {
            self.again = get(bytes, &mut self.at)? as u32;
        }
        Some(self.what)
    }

    fn done(&self, bytes: &[u8]) -> bool {
        self.again == 0 && self.at >= bytes.len()
    }
}

impl Queue {
    pub(crate) fn len(&self) -> u64 {
        self.heap.len() as u64 + self.packed
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes of the packed waits.
    #[cfg(test)]
    pub(crate) fn packed_bytes(&self) -> usize {
        self.bytes
    }

    /// The waits kept one by one, `(tick, what)`, in the order of the heap's array.
    pub(crate) fn heap(&self) -> impl ExactSizeIterator<Item = (i64, u32)> + '_ {
        (self.heap.iter()).map(|(due, what)| (self.time(*due), *what))
    }

    fn time(&self, due: u32) -> i64 {
        self.since + i64::from(due)
    }

    fn sift_up(&mut self, mut at: usize) {
        let wait = self.heap[at];
        while at > 0 {
            let above = (at - 1) / 2;
            if self.heap[above].0 <= wait.0 {
                break;
            }
            self.heap[at] = self.heap[above];
            at = above;
        }
        self.heap[at] = wait;
    }

    /// Take the top: the hole goes down to the bottom, always to the sooner of two (the
    /// right one of equals), and the last wait goes up from there.
    fn pop_heap(&mut self) -> Option<(u32, u32)> {
        let last = self.heap.pop()?;
        let len = self.heap.len();
        let Some(top) = self.heap.first().copied() else {
            return Some(last);
        };
        let mut hole = 0;
        loop {
            let right = 2 * hole + 2;
            let next = match (self.heap.get(right - 1), self.heap.get(right)) {
                (Some(a), Some(b)) if a.0 < b.0 => right - 1,
                (Some(_), Some(_)) => right,
                (Some(_), None) => right - 1,
                (None, _) => break,
            };
            self.heap[hole] = self.heap[next];
            hole = next;
        }
        debug_assert!(hole < len);
        self.heap[hole] = last;
        self.sift_up(hole);
        // What a machine needed once is not kept for good.
        if self.heap.capacity() > 1024 && len * 4 < self.heap.capacity() {
            self.heap.shrink_to(len * 2);
        }
        Some(top)
    }

    /// `what` waits until the tick `due`. `false`: the chunk or the server holds too much.
    #[must_use]
    pub(crate) fn push(&mut self, due: u64, what: u32, held: &mut Held) -> bool {
        if self.is_empty() {
            self.since = due as i64 - (1 << 20);
        }
        let due = (due as i64 - self.since).clamp(0, i64::from(u32::MAX)) as u32;
        if self.heap.len() < EXACT_IN_CHUNK || held.exact < EXACT {
            if self.heap.len() == self.heap.capacity() {
                self.heap.reserve_exact((self.heap.len() / 4).max(8));
            }
            self.heap.push((due, what));
            self.sift_up(self.heap.len() - 1);
            held.exact += 1;
            return true;
        }
        if self.bytes + 4 > PACKED_IN_CHUNK || held.packed + 4 > PACKED {
            return false;
        }
        let bucket = self.later.entry(due).or_default();
        bucket.loose.push(what);
        self.packed += 1;
        self.bytes += 4;
        held.packed += 4;
        if bucket.loose.len() >= PART {
            let loose = std::mem::take(&mut bucket.loose);
            let part = self.keep(loose, held);
            if let (Some(part), Some(bucket)) = (part, self.later.get_mut(&due)) {
                bucket.parts.push(part);
            }
        }
        true
    }

    /// Keep `loose` as a list. `None`: there are too many different ones, and it is lost.
    fn keep(&mut self, loose: Vec<u32>, held: &mut Held) -> Option<u16> {
        let count = loose.len();
        self.bytes -= 4 * count;
        held.packed -= 4 * count;
        let bytes = pack(loose);
        if let Some(&list) = self.known.get(&bytes[..])
            && let Some(kept) = &mut self.lists[usize::from(list)]
        {
            kept.segments += 1;
            return Some(list);
        }
        let list = match self.free.pop() {
            Some(list) => list,
            None => match u16::try_from(self.lists.len()) {
                Ok(list) => {
                    self.lists.push(None);
                    list
                }
                Err(_) => {
                    self.packed -= count as u64;
                    return None;
                }
            },
        };
        let bytes: Arc<[u8]> = bytes.into();
        self.bytes += bytes.len() + LIST_COST;
        held.packed += bytes.len() + LIST_COST;
        self.known.insert(bytes.clone(), list);
        self.lists[usize::from(list)] = Some(List { bytes, segments: 1 });
        Some(list)
    }

    /// Put what waited for a tick up to `now` behind the segments.
    fn close(&mut self, now: u32, held: &mut Held) {
        while let Some(entry) = self.later.first_entry()
            && *entry.key() <= now
        {
            let (due, bucket) = entry.remove_entry();
            let mut parts = bucket.parts;
            if !bucket.loose.is_empty() {
                parts.extend(self.keep(bucket.loose, held));
            }
            for list in parts {
                if self.segments.is_empty() {
                    (self.first, self.last) = (due, due);
                }
                // A longer pause counts as one of 65,535 ticks: all of it is over.
                let after = (due - self.last).min(u32::from(u16::MAX));
                self.last += after;
                let after = after as u16;
                self.segments.push_back(Segment { list, after });
                self.bytes += SEGMENT_COST;
                held.packed += SEGMENT_COST;
            }
        }
    }

    /// The next wait of the segments.
    fn unpack(&mut self, held: &mut Held) -> Option<u32> {
        let list = self.segments.front()?.list;
        let bytes = self.lists[usize::from(list)].as_ref()?.bytes.clone();
        let what = self.cursor.next(&bytes)?;
        self.packed -= 1;
        if self.cursor.done(&bytes) {
            self.cursor = Cursor::default();
            self.segments.pop_front();
            self.first += self
                .segments
                .front()
                .map_or(0, |next| u32::from(next.after));
            let mut freed = SEGMENT_COST;
            let kept = &mut self.lists[usize::from(list)];
            if let Some(kept) = kept {
                kept.segments -= 1;
            }
            if kept.as_ref().is_some_and(|kept| kept.segments == 0) {
                *kept = None;
                self.known.remove(&bytes);
                self.free.push(list);
                freed += bytes.len() + LIST_COST;
            }
            self.bytes -= freed;
            held.packed -= freed;
        }
        Some(what)
    }

    /// Take what is due at `now`, at most `most`. What this makes wait anew comes in after
    /// all of it, as on BDS.
    pub(crate) fn take(&mut self, now: u64, most: usize, held: &mut Held) -> Vec<u32> {
        if !self.is_due(now) {
            return Vec::new();
        }
        let now = (now as i64 - self.since).clamp(0, i64::from(u32::MAX)) as u32;
        self.close(now, held);
        let mut taken = Vec::new();
        while taken.len() < most {
            let exact = self
                .heap
                .first()
                .map(|wait| wait.0)
                .filter(|due| *due <= now);
            let packed = (!self.segments.is_empty()).then_some(self.first);
            let what = match (exact, packed) {
                (Some(exact), packed) if packed.is_none_or(|packed| exact <= packed) => {
                    held.exact -= 1;
                    self.pop_heap().map(|(_, what)| what)
                }
                (_, Some(_)) => self.unpack(held),
                (_, None) => break,
            };
            let Some(what) = what else { break };
            taken.push(what);
        }
        if self.is_empty() {
            self.reset();
        }
        taken
    }

    /// Everything that waits, by no order, and how often. Each list is read once, however
    /// often it is there.
    pub(crate) fn tally(&self, mut count: impl FnMut(u32, u64)) {
        for (_, what) in &self.heap {
            count(*what, 1);
        }
        for what in self.later.values().flat_map(|bucket| &bucket.loose) {
            count(*what, 1);
        }
        let mut read = |bytes: &[u8], mut cursor: Cursor, times: u64| {
            while !cursor.done(bytes) {
                let Some(what) = cursor.next(bytes) else {
                    return;
                };
                let again = std::mem::take(&mut cursor.again);
                count(what, times * (1 + u64::from(again)));
            }
        };
        let first = self.segments.front().map(|segment| segment.list);
        for (number, list) in self.lists.iter().enumerate() {
            let Some(list) = list else { continue };
            let started = first.is_some_and(|first| usize::from(first) == number);
            if started {
                read(&list.bytes, self.cursor.clone(), 1);
            }
            let whole = u64::from(list.segments) - u64::from(started);
            if whole > 0 {
                read(&list.bytes, Cursor::default(), whole);
            }
        }
    }

    /// Whether something is due at `now`.
    pub(crate) fn is_due(&self, now: u64) -> bool {
        let over = |due: u32| self.time(due) <= now as i64;
        self.heap.first().is_some_and(|(due, _)| over(*due))
            || !self.segments.is_empty()
            || self.later.keys().next().is_some_and(|due| over(*due))
    }

    fn reset(&mut self) {
        debug_assert_eq!(self.bytes, 0);
        *self = Self::default();
    }

    /// Forget everything.
    pub(crate) fn clear(&mut self, held: &mut Held) {
        held.exact -= self.heap.len();
        held.packed -= self.bytes;
        *self = Self::default();
    }

    /// Whether the server has room for what this queue brings, which then counts. The packed
    /// waits of one that would be too much are forgotten: `false`.
    pub(crate) fn adopt(&mut self, held: &mut Held) -> bool {
        let fits = held.packed + self.bytes <= PACKED;
        if !fits {
            let heap = std::mem::take(&mut self.heap);
            *self = Self {
                since: self.since,
                heap,
                ..Self::default()
            };
        }
        held.exact += self.heap.len();
        held.packed += self.bytes;
        fits
    }

    /// Everything but the first `skip` waits of the heap, for a record of ours. Times are
    /// ticks from `now` on.
    pub(crate) fn encode_rest(&self, skip: usize, now: u64) -> Vec<u8> {
        let left = |due: u32| zigzag(self.time(due) - now as i64);
        let heap = self.heap.get(skip..).unwrap_or_default();
        let mut out = Vec::with_capacity(heap.len() * 5 + self.bytes);
        put(&mut out, heap.len() as u64);
        for (due, what) in heap {
            put(&mut out, left(*due));
            put(&mut out, u64::from(*what));
        }
        let mut names = HashMap::new();
        let kept = |list: &u16| self.lists[usize::from(*list)].as_ref();
        let named: Vec<&List> = (0..self.lists.len())
            .filter_map(|list| {
                let list = u16::try_from(list).ok()?;
                let kept = kept(&list)?;
                names.insert(list, names.len() as u64);
                Some(kept)
            })
            .collect();
        put(&mut out, named.len() as u64);
        for list in named {
            put(&mut out, list.bytes.len() as u64);
            out.extend_from_slice(&list.bytes);
        }
        for value in [
            self.cursor.at as u64,
            u64::from(self.cursor.what),
            u64::from(self.cursor.again),
            self.segments.len() as u64,
            left(self.first),
        ] {
            put(&mut out, value);
        }
        for segment in &self.segments {
            put(&mut out, u64::from(segment.after));
            put(&mut out, names[&segment.list]);
        }
        put(&mut out, self.later.len() as u64);
        for (due, bucket) in &self.later {
            put(&mut out, left(*due));
            put(&mut out, bucket.parts.len() as u64);
            for part in &bucket.parts {
                put(&mut out, names[part]);
            }
            let loose = pack(bucket.loose.clone());
            put(&mut out, loose.len() as u64);
            out.extend_from_slice(&loose);
        }
        out
    }

    /// The queue of a chunk whose time is [`LOADED_AT`]: `first`, the waits of BDS's record
    /// in its order with the ticks they have left, and what [`Self::encode_rest`] wrote.
    /// `None` when that is no such record or holds more than a chunk may.
    pub(crate) fn decode(first: &[(i64, u32)], rest: Option<&[u8]>) -> Option<Self> {
        let mut queue = Self::default();
        let time = |left: i64| {
            let left = left.clamp(-(LOADED_AT as i64) / 2, LOADED_AT as i64 / 2);
            (LOADED_AT as i64 + left) as u32
        };
        for (left, what) in first {
            queue.heap.push((time(*left), *what));
            // Nothing moves in a list that is a heap already.
            queue.sift_up(queue.heap.len() - 1);
        }
        let Some(bytes) = rest else {
            return Some(queue);
        };
        let at = &mut 0;
        let more = usize::try_from(get(bytes, at)?).ok()?;
        if more > EXACT {
            return None;
        }
        for _ in 0..more {
            let due = time(unzigzag(get(bytes, at)?));
            let what = u32::try_from(get(bytes, at)?).ok()?;
            queue.heap.push((due, what));
            queue.sift_up(queue.heap.len() - 1);
        }
        let slice = |at: &mut usize| {
            let from = *at;
            let mut start = from;
            let len = usize::try_from(get(bytes, &mut start)?).ok()?;
            *at = start.checked_add(len)?;
            bytes.get(start..*at)
        };
        // How many wait in a list, all of it readable.
        let count = |list: &[u8], mut cursor: Cursor| {
            let mut waits = 0u64;
            while !cursor.done(list) {
                cursor.next(list)?;
                waits += 1 + u64::from(std::mem::take(&mut cursor.again));
            }
            Some(waits)
        };
        let mut waits = Vec::new();
        for list in 0..get(bytes, at)? {
            let list = u16::try_from(list).ok()?;
            let bytes: Arc<[u8]> = slice(at)?.into();
            waits.push(count(&bytes, Cursor::default()).filter(|waits| *waits > 0)?);
            queue.bytes += bytes.len() + LIST_COST;
            queue.known.insert(bytes.clone(), list);
            queue.lists.push(Some(List { bytes, segments: 0 }));
        }
        let use_list = |queue: &mut Self, list: u64| {
            let list = usize::try_from(list).ok()?;
            queue.lists.get_mut(list)?.as_mut()?.segments += 1;
            queue.packed = queue.packed.checked_add(*waits.get(list)?)?;
            u16::try_from(list).ok()
        };
        queue.cursor = Cursor {
            at: usize::try_from(get(bytes, at)?).ok()?,
            what: u32::try_from(get(bytes, at)?).ok()?,
            again: u32::try_from(get(bytes, at)?).ok()?,
        };
        let segments = get(bytes, at)?;
        queue.first = time(unzigzag(get(bytes, at)?));
        queue.last = queue.first;
        for n in 0..segments {
            let after = u16::try_from(get(bytes, at)?).ok()?;
            let list = get(bytes, at)?;
            let list = use_list(&mut queue, list)?;
            if n > 0 {
                queue.last = queue.last.checked_add(u32::from(after))?;
            }
            queue.segments.push_back(Segment { list, after });
            queue.bytes += SEGMENT_COST;
        }
        match queue.segments.front() {
            Some(front) => {
                let list = &queue.lists[usize::from(front.list)].as_ref()?.bytes;
                let whole = count(list, Cursor::default())?;
                let left =
                    count(list, queue.cursor.clone()).filter(|left| (1..=whole).contains(left))?;
                queue.packed -= whole - left;
            }
            None => queue.cursor = Cursor::default(),
        }
        for _ in 0..get(bytes, at)? {
            let due = time(unzigzag(get(bytes, at)?));
            let mut bucket = Bucket::default();
            for _ in 0..get(bytes, at)? {
                let list = get(bytes, at)?;
                bucket.parts.push(use_list(&mut queue, list)?);
            }
            let loose = slice(at)?;
            if count(loose, Cursor::default())? > PART as u64 {
                return None;
            }
            let mut cursor = Cursor::default();
            while !cursor.done(loose) {
                bucket.loose.push(cursor.next(loose)?);
            }
            queue.packed += bucket.loose.len() as u64;
            queue.bytes += 4 * bucket.loose.len();
            if queue.bytes > 2 * PACKED_IN_CHUNK || queue.later.insert(due, bucket).is_some() {
                return None;
            }
        }
        let used = |list: &Option<List>| list.as_ref().is_some_and(|list| list.segments > 0);
        let whole = *at == bytes.len() && queue.lists.iter().all(used);
        // A part may have been kept over the limit when it was packed.
        (whole && queue.bytes <= 2 * PACKED_IN_CHUNK).then_some(queue)
    }

    /// Have a decoded queue go on in a chunk whose time is `now`.
    pub(crate) fn begin_at(&mut self, now: u64) {
        self.since = now as i64 - LOADED_AT as i64;
    }
}

/// The time a decoded queue counts from.
const LOADED_AT: u64 = 1 << 24;

fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

fn unzigzag(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

#[cfg(test)]
mod tests;
