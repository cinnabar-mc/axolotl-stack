//! What the server owes a client that keeps a blob cache.
//!
//! A client that claims a cache (`ClientCacheStatus`) is sent the ids of
//! blobs in place of the terrain: the biomes of a `LevelChunk` and each
//! sub-chunk of a `SubChunk` answer. An id is the XXH64 (seed 0) of the blob.
//! The client answers with the ids it has and the ones it is missing
//! (`ClientCacheBlobStatus`), and gets the missing ones
//! (`ClientCacheMissResponse`). Measured on BDS 1.26.51 for `LevelChunk`
//! (`docs/solutions/protocol/client-blob-cache.md`); that a sub-chunk is one
//! blob with its block actors, and its height maps are sent beside it, is in
//! Mojang's sub-chunk notes.
//!
//! [`BlobCache`] holds the blobs a client was told of until it answered. It is
//! bounded: while it is full, the client is sent the terrain itself, as one
//! without a cache.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use bytes::Bytes;
use jolyne::valentine::MissingBlobData;
use twox_hash::XxHash64;

/// A piece of terrain and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub id: u64,
    pub data: Bytes,
}

impl Blob {
    pub fn new(data: Bytes) -> Self {
        Self {
            id: XxHash64::oneshot(0, &data),
            data,
        }
    }
}

/// Bytes of blobs one client may owe an answer for. It may ask for all of
/// them at once, beside the terrain already queued for it
/// ([`SendWindow::BYTE_BUDGET`](super::SendWindow::BYTE_BUDGET)), and the
/// transport drops a client with twice that budget queued: blobs compress to
/// about a quarter. They share the memory of the columns' encodings while
/// those are current.
pub const MAX_WAITING_BYTES: usize = 1024 * 1024;
/// Blobs one client may owe an answer for.
pub const MAX_WAITING_BLOBS: usize = 4096;
/// How long a blob waits before a full cache forgets it: a client that turned
/// away from a chunk never answers for it.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct Waiting {
    data: Bytes,
    since: Instant,
}

/// The blobs a client with a cache was told of and has not answered for.
#[derive(Component, Debug, Default)]
#[component(storage = "SparseSet")]
pub struct BlobCache {
    waiting: HashMap<u64, Waiting>,
    bytes: usize,
    /// When a full cache last looked for blobs to forget.
    swept: Option<Instant>,
}

impl BlobCache {
    /// Remember `blobs`, which the client is about to be told of. `false`,
    /// with nothing remembered, when they do not all fit: then it has to be
    /// sent the data.
    pub fn offer(&mut self, blobs: &[Blob], now: Instant) -> bool {
        if !self.fits(blobs) {
            self.sweep(now);
            if !self.fits(blobs) {
                return false;
            }
        }
        for blob in blobs {
            match self.waiting.entry(blob.id) {
                Entry::Occupied(mut waiting) => waiting.get_mut().since = now,
                Entry::Vacant(slot) => {
                    self.bytes += blob.data.len();
                    slot.insert(Waiting {
                        data: blob.data.clone(),
                        since: now,
                    });
                }
            }
        }
        true
    }

    fn fits(&self, blobs: &[Blob]) -> bool {
        let new = || {
            blobs
                .iter()
                .filter(|blob| !self.waiting.contains_key(&blob.id))
        };
        self.waiting.len() + new().count() <= MAX_WAITING_BLOBS
            && self.bytes + new().map(|blob| blob.data.len()).sum::<usize>() <= MAX_WAITING_BYTES
    }

    /// Forget what waits too long, at most once a second.
    fn sweep(&mut self, now: Instant) {
        let lately = |swept: Instant| now.duration_since(swept) < Duration::from_secs(1);
        if self.swept.is_some_and(lately) {
            return;
        }
        self.swept = Some(now);
        self.waiting
            .retain(|_, blob| now.duration_since(blob.since) < FORGOTTEN_AFTER);
        self.bytes = self.waiting.values().map(|blob| blob.data.len()).sum();
    }

    fn settle(&mut self, id: u64) -> Option<Bytes> {
        let blob = self.waiting.remove(&id)?;
        self.bytes -= blob.data.len();
        Some(blob.data)
    }

    /// The client has the blobs `found` and lacks those of `missing`: the
    /// missing ones it was told of, in its order. An id the server did not
    /// name, or that was answered already, gets nothing.
    pub fn answered(&mut self, found: &[u64], missing: &[u64]) -> Vec<MissingBlobData> {
        for id in found.iter().take(MAX_WAITING_BLOBS) {
            self.settle(*id);
        }
        missing
            .iter()
            .take(MAX_WAITING_BLOBS)
            .filter_map(|&blob_id| {
                let blob_data = self.settle(blob_id)?;
                Some(MissingBlobData { blob_id, blob_data })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(id: u64, len: usize) -> Blob {
        Blob {
            id,
            data: vec![0; len].into(),
        }
    }

    #[test]
    fn a_full_cache_takes_nothing_until_it_is_answered() {
        let now = Instant::now();
        let mut cache = BlobCache::default();
        let quarter = MAX_WAITING_BYTES / 4;
        for id in 0..4 {
            assert!(cache.offer(&[blob(id, quarter)], now));
        }
        // Known ids cost nothing more; half of an offer is no offer.
        assert!(cache.offer(&[blob(2, quarter)], now));
        assert!(!cache.offer(&[blob(3, quarter), blob(9, 1)], now));
        assert!(cache.answered(&[], &[9]).is_empty(), "never told of 9");
        let sent = cache.answered(&[0], &[2, 7, 2]);
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].blob_id, sent[0].blob_data.len()), (2, quarter));
        assert!(cache.offer(&[blob(9, 2 * quarter)], now));
        assert!(!cache.offer(&[blob(10, 1)], now));
    }

    #[test]
    fn many_small_blobs_fill_it_too() {
        let now = Instant::now();
        let mut cache = BlobCache::default();
        for id in 0..MAX_WAITING_BLOBS as u64 {
            assert!(cache.offer(&[blob(id, 1)], now));
        }
        assert!(!cache.offer(&[blob(u64::MAX, 1)], now));
        // A client that never answers is not refused for good.
        let later = now + FORGOTTEN_AFTER;
        assert!(cache.offer(&[blob(u64::MAX, 1)], later));
        assert_eq!((cache.waiting.len(), cache.bytes), (1, 1));
    }
}
