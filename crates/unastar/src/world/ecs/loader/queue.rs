//! Stable positions in the view's priority order. Reads, misses and sends advance independently.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::ChunkLoader;
use crate::world::ecs::ChunkManager;
use crate::world::ecs::streaming::{ColumnLoads, LoadState};

type Column = (i32, i32);

/// Nonempty words only, so an arbitrarily long gap takes one step.
#[derive(Debug, Default)]
struct Slots(BTreeMap<usize, u64>);

impl Slots {
    /// Start with every slot eligible for a first load.
    fn full(len: usize) -> Self {
        let words = (0..len).step_by(64).map(|start| {
            let bits = (len - start).min(64);
            (start / 64, u64::MAX >> (64 - bits))
        });
        Self(words.collect())
    }

    /// Empty words must leave the index when their last bit clears.
    fn set(&mut self, slot: usize, present: bool) {
        let word = slot / 64;
        let bit = 1 << (slot % 64);
        if present {
            *self.0.entry(word).or_default() |= bit;
        } else if let Some(bits) = self.0.get_mut(&word) {
            *bits &= !bit;
            if *bits == 0 {
                self.0.remove(&word);
            }
        }
    }

    /// Visit eligible slots in priority order, including `start`.
    fn from(&self, start: usize) -> impl Iterator<Item = usize> + '_ {
        self.0.range(start / 64..).flat_map(move |(&word, &bits)| {
            let mut bits = bits & (u64::MAX << start.saturating_sub(word * 64));
            std::iter::from_fn(move || {
                let bit = (bits != 0).then(|| bits.trailing_zeros() as usize)?;
                bits &= bits - 1;
                Some(word * 64 + bit)
            })
        })
    }
}

#[derive(Debug, Default)]
pub(in crate::world::ecs) struct LoadQueue {
    order: Vec<Column>,
    /// The same priority must order both this queue and the cross-player merge.
    pub(in crate::world::ecs) lookahead: (f32, f32),
    // One-based slots in the view square. Sent and failed columns have no slot.
    by_column: Vec<u32>,
    pub(super) len: usize,
    snapshot: OnceLock<Vec<Column>>,
    new: Slots,
    missing: Slots,
    resident: Slots,
    indexed: bool,
    #[cfg(test)]
    pub(in crate::world::ecs) probes: std::sync::atomic::AtomicUsize,
}

impl ChunkLoader {
    /// Limit synchronous snapshot copies and outstanding worker jobs per view.
    pub(in crate::world::ecs) const MAX_DEFERRED_ENCODINGS: usize = 16;

    /// Index relative to the current view, including for changes far outside it.
    fn cell(&self, (x, z): Column) -> Option<usize> {
        let r = i64::from(self.radius);
        let dx = i64::from(x) - i64::from(self.position.0);
        let dz = i64::from(z) - i64::from(self.position.1);
        (dx.abs() <= r && dz.abs() <= r).then(|| ((dz + r) * (2 * r + 1) + dx + r) as usize)
    }

    /// A retry gets a new slot at the tail, leaving the old slot vacant.
    fn slot(&self, pos: Column) -> Option<usize> {
        let slot = *self.load_queue.by_column.get(self.cell(pos)?)?;
        slot.checked_sub(1).map(|i| i as usize)
    }

    /// Reset the cursors whenever the view or its ordering changes.
    pub(super) fn reset_queue(&mut self, order: Vec<Column>, lookahead: (f32, f32)) {
        let len = order.len();
        if len == 0 {
            self.load_queue = LoadQueue::default();
            return;
        }
        let side = (2 * self.radius + 1) as usize;
        let mut by_column = vec![0; side * side];
        for (i, &pos) in order.iter().enumerate() {
            by_column[self.cell(pos).unwrap()] = (i + 1) as u32;
        }
        self.load_queue = LoadQueue {
            order,
            lookahead,
            by_column,
            len,
            new: Slots::full(len),
            ..Default::default()
        };
    }

    /// Materialize a contiguous snapshot only for callers inspecting the whole queue.
    pub fn queue(&self) -> &[Column] {
        let queue = &self.load_queue;
        #[cfg(test)]
        queue
            .probes
            .fetch_add(queue.len, std::sync::atomic::Ordering::Relaxed);
        if queue.len == queue.order.len() {
            return &queue.order;
        }
        queue.snapshot.get_or_init(|| {
            queue
                .order
                .iter()
                .copied()
                .enumerate()
                .filter_map(|(i, pos)| (self.slot(pos) == Some(i)).then_some(pos))
                .collect()
        })
    }

    /// Whether `pos` is still waiting to be sent.
    pub fn wants(&self, pos: Column) -> bool {
        self.slot(pos).is_some()
    }

    /// Remove one sent or failed column without moving the remaining entries.
    pub(in crate::world::ecs) fn dequeue(&mut self, pos: Column) {
        let Some(i) = self.slot(pos) else { return };
        let cell = self.cell(pos).unwrap();
        let queue = &mut self.load_queue;
        queue.by_column[cell] = 0;
        queue.len -= 1;
        if queue.len == 0 {
            *queue = LoadQueue::default();
            return;
        }
        queue.snapshot.take();
        queue.new.set(i, false);
        queue.missing.set(i, false);
        queue.resident.set(i, false);
    }

    /// Pending snapshots share the space left by unacknowledged columns.
    pub(in crate::world::ecs) fn has_encoding_room(&self) -> bool {
        self.encoding.len() < Self::MAX_DEFERRED_ENCODINGS
            && self.encoding.len() + self.window.in_flight() < self.window.limit()
    }

    /// Installation of the background encoding makes the column eligible again.
    pub(in crate::world::ecs) fn wait_for_encoding(&mut self, pos: Column) {
        if let Some(i) = self.slot(pos) {
            self.encoding.insert(pos);
            self.load_queue.resident.set(i, false);
        }
    }

    /// Queue a failed column behind the others if it is still missing.
    pub(in crate::world::ecs) fn requeue(&mut self, pos: Column) {
        if !self.in_view(pos) || self.loaded.contains(&pos) || self.wants(pos) {
            return;
        }
        let cell = self.cell(pos).unwrap();
        if self.load_queue.by_column.is_empty() {
            self.reset_queue(vec![pos], self.lookahead());
            return;
        }
        let queue = &mut self.load_queue;
        queue.order.push(pos);
        queue.by_column[cell] = queue.order.len() as u32;
        queue.len += 1;
        queue.snapshot.take();
        queue.new.set(queue.order.len() - 1, true);
    }

    /// On a new view classify existing terrain once. Then follow only changed columns.
    pub(in crate::world::ecs) fn index_work(
        &mut self,
        manager: &ChunkManager,
        loads: &ColumnLoads,
    ) {
        // Completion, failure and removal all wake a column through this list.
        if !self.encoding.is_empty() {
            for pos in &manager.changed {
                self.encoding.remove(pos);
            }
        }
        if !self.has_pending() {
            return;
        }
        let update = |loader: &mut Self, pos: Column| {
            #[cfg(test)]
            loader
                .load_queue
                .probes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(i) = loader.slot(pos) else { return };
            let resident = manager.contains_coords(pos.0, pos.1);
            let state = loads.state(pos);
            let queue = &mut loader.load_queue;
            queue.resident.set(i, resident);
            queue.new.set(i, !resident && state.is_none());
            queue
                .missing
                .set(i, !resident && state == Some(LoadState::Missing));
        };
        if self.load_queue.indexed {
            for &pos in manager.changed.iter().chain(&loads.changed) {
                update(self, pos);
            }
        } else {
            self.load_queue.indexed = true;
            if manager.len() + loads.positions().len() < self.queue_len() {
                for pos in manager.positions().chain(loads.positions()) {
                    update(self, pos);
                }
            } else {
                for i in 0..self.load_queue.order.len() {
                    let pos = self.load_queue.order[i];
                    update(self, pos);
                }
            }
        }
    }
}

impl LoadQueue {
    /// Resolve a selected slot without materializing the backlog.
    fn column(&self, i: usize) -> Column {
        #[cfg(test)]
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.order[i]
    }

    /// First send candidate at or beyond the cursor.
    pub(in crate::world::ecs) fn next_resident(&self, cursor: &mut usize) -> Option<Column> {
        let i = self.resident.from(*cursor).next()?;
        *cursor = i + 1;
        Some(self.column(i))
    }

    /// Resident columns whose sends are still pending.
    pub(in crate::world::ecs) fn unsent(&self) -> impl Iterator<Item = Column> + '_ {
        self.resident.from(0).map(|i| self.order[i])
    }

    /// Unscheduled columns in the order the view was built.
    pub(in crate::world::ecs) fn unasked(&self) -> impl Iterator<Item = Column> + '_ {
        self.new.from(0).map(|i| self.column(i))
    }

    /// Without storage, new columns and reads that missed share one generation budget.
    pub(in crate::world::ecs) fn unasked_or_missing(&self) -> impl Iterator<Item = Column> + '_ {
        let mut new = self.new.from(0).peekable();
        let mut missing = self.missing.from(0).peekable();
        std::iter::from_fn(move || {
            let slot = match (new.peek(), missing.peek()) {
                (Some(a), Some(b)) if b < a => missing.next(),
                (Some(_), _) => new.next(),
                (None, _) => missing.next(),
            }?;
            Some(self.column(slot))
        })
    }

    /// Storage misses waiting for generation.
    pub(in crate::world::ecs) fn misses(&self) -> impl Iterator<Item = Column> + '_ {
        self.missing.from(0).map(|i| self.column(i))
    }
}
