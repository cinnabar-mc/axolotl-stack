//! Independent replay has a finite set of consumers per position.
//! A repeated request for one slot cannot stand in for a different neighbour.

use std::ops::Deref;
use std::sync::{Arc, Mutex, OnceLock};

use lru::LruCache;

use super::ChunkPos;

type Cell<V> = Arc<OnceLock<(V, usize)>>;

struct Entry<V> {
    cell: Cell<V>,
    readers: usize,
    remaining: u16,
}

struct Entries<V> {
    by_pos: LruCache<ChunkPos, Entry<V>>,
    idle_bytes: usize,
}

/// Active readers pin a single build. Count and byte pressure apply to idle values.
pub(super) struct ReplayCache<V> {
    capacity: usize,
    byte_limit: usize,
    consumers: u16,
    weight: fn(&V) -> usize,
    entries: Mutex<Entries<V>>,
}

impl<V> ReplayCache<V> {
    /// Each set bit names one consumer of the finished value.
    pub(super) fn new(
        capacity: usize,
        byte_limit: usize,
        consumers: u16,
        weight: fn(&V) -> usize,
    ) -> Self {
        assert!(capacity > 0, "chunk cache capacity must be positive");
        Self {
            capacity,
            byte_limit,
            consumers,
            weight,
            entries: Mutex::new(Entries {
                by_pos: LruCache::unbounded(),
                idle_bytes: 0,
            }),
        }
    }

    /// Pin before releasing the map lock, including while waiting for another builder.
    pub(super) fn get(
        &self,
        pos: ChunkPos,
        consumer: u16,
        build: impl FnOnce() -> V,
    ) -> Lease<'_, V> {
        let cell = {
            let mut entries = self.entries.lock().expect("replay cache poisoned");
            let Entries { by_pos, idle_bytes } = &mut *entries;
            let entry = by_pos.get_or_insert_mut(pos, || Entry {
                cell: Arc::new(OnceLock::new()),
                readers: 0,
                remaining: self.consumers,
            });
            if entry.readers == 0
                && let Some((_, bytes)) = entry.cell.get()
            {
                *idle_bytes -= bytes;
            }
            entry.readers += 1;
            entry.cell.clone()
        };
        let lease = Lease {
            cache: self,
            pos,
            consumer,
            cell,
        };
        lease.cell.get_or_init(|| {
            let value = build();
            let bytes = (self.weight)(&value);
            (value, bytes)
        });
        lease
    }

    /// A warm-up can skip inputs even when another thread is still building.
    pub(super) fn contains(&self, pos: ChunkPos) -> bool {
        self.entries
            .lock()
            .expect("replay cache poisoned")
            .by_pos
            .contains(&pos)
    }

    /// Includes builds in progress.
    pub(super) fn len(&self) -> usize {
        self.entries
            .lock()
            .expect("replay cache poisoned")
            .by_pos
            .len()
    }
}

pub(super) struct Lease<'a, V> {
    cache: &'a ReplayCache<V>,
    pos: ChunkPos,
    consumer: u16,
    cell: Cell<V>,
}

impl<V> Deref for Lease<'_, V> {
    type Target = V;

    fn deref(&self) -> &V {
        &self.cell.get().expect("finished replay build").0
    }
}

impl<V> Drop for Lease<'_, V> {
    fn drop(&mut self) {
        // Keep evicted payloads alive until after unlocking.
        let mut evicted = Vec::new();
        let mut entries = self.cache.entries.lock().expect("replay cache poisoned");
        let entry = entries.by_pos.peek_mut(&self.pos).expect("pinned entry");
        entry.readers -= 1;
        if !std::thread::panicking() {
            entry.remaining &= !self.consumer;
        }
        if entry.readers != 0 {
            return;
        }
        if entry.remaining == 0 || self.cell.get().is_none() {
            // This lease still holds the last reference.
            entries.by_pos.pop(&self.pos);
            return;
        }
        entries.idle_bytes += self.cell.get().unwrap().1;
        while entries.by_pos.len() > self.cache.capacity
            || entries.idle_bytes > self.cache.byte_limit
        {
            let Some((&pos, _)) = entries.by_pos.iter().rev().find(|(_, e)| e.readers == 0) else {
                break;
            };
            let old = entries.by_pos.pop(&pos).expect("idle entry");
            entries.idle_bytes -= old.cell.get().expect("finished replay build").1;
            evicted.push(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_consumers_and_warmups_leave_other_slots_available() {
        let cache = ReplayCache::new(2, 16, 0b11, |_| 1);
        let pos = ChunkPos::new(2, 3);
        drop(cache.get(pos, 0, || 42));
        for _ in 0..12 {
            assert_eq!(*cache.get(pos, 1, || unreachable!()), 42);
        }
        assert_eq!(*cache.get(pos, 2, || unreachable!()), 42);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn pressure_spares_builders_and_readers_and_releases_oversized_values() {
        let cache = ReplayCache::new(1, 8, 0b11, |size| *size);
        let (a, b) = (ChunkPos::new(0, 0), ChunkPos::new(1, 0));
        let held = cache.get(a, 1, || {
            drop(cache.get(b, 0, || 1));
            8
        });
        drop(cache.get(b, 0, || 1));
        assert_eq!(*cache.get(a, 2, || unreachable!()), 8);
        assert_eq!(*held, 8);
        drop(held);
        assert_eq!(cache.len(), 0);
        drop(cache.get(b, 0, || 9));
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn idle_bytes_bound_the_frontier_even_below_capacity() {
        let cache = ReplayCache::new(100, 16, 1, |size| *size);
        for x in 0..10 {
            drop(cache.get(ChunkPos::new(x, 0), 0, || 8));
        }
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.entries.lock().unwrap().idle_bytes, 16);
    }
}
