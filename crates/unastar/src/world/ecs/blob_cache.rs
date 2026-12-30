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
//! [`BlobCache`] holds the blobs a client was told of until it answered, and
//! those it asked for until they were sent. It is bounded: while it is full,
//! the client is sent the terrain itself, as one without a cache.
//!
//! A blob is terrain as it was when it was offered. Block changes sent since
//! reach the client before it, so they are sent again after it ([`Late`]).

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, VecDeque};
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

#[cfg(test)]
thread_local! {
    pub(super) static HASHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Blob {
    pub fn new(data: Bytes) -> Self {
        #[cfg(test)]
        HASHES.set(HASHES.get() + 1);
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
/// Blobs one client may owe an answer for, and sub-chunks they stand for.
pub const MAX_WAITING_BLOBS: usize = 4096;
/// How long a blob waits before a full cache forgets it: a client that turned
/// away from a chunk never answers for it.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(60);

/// Sub-chunk coordinates.
pub type Place = [i32; 3];

#[derive(Debug)]
struct Waiting {
    data: Bytes,
    since: Instant,
    /// The sub-chunks the client was told are this blob; none for biomes.
    places: BTreeSet<Place>,
    /// The client is missing it, and it has not been sent.
    owed: bool,
}

/// A sub-chunk whose terrain reached the client after it was offered: what
/// changed there in between has to be sent again.
#[derive(Debug, Clone)]
pub struct Late {
    pub place: Place,
    pub blob: Blob,
    since: Instant,
    /// How many packets of the changes were sent, and of how many.
    sent: (usize, usize),
}

impl Late {
    /// How many of its `total` packets the client was sent before. None when
    /// their number is another one by now: then they are not the same.
    pub fn sent_of(&self, total: usize) -> usize {
        let (sent, of) = self.sent;
        if of == total { sent } else { 0 }
    }

    /// Whether the client had its time to take the changes.
    pub fn is_over(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= FORGOTTEN_AFTER
    }
}

/// The blobs a client with a cache was told of and has not answered for, and
/// those it asked for and was not sent yet.
#[derive(Component, Debug, Default)]
#[component(storage = "SparseSet")]
pub struct BlobCache {
    waiting: HashMap<u64, Waiting>,
    bytes: usize,
    /// The places of all waiting blobs.
    places: usize,
    /// The blobs to send, in the order the client asked.
    owed: VecDeque<u64>,
    late: Vec<Late>,
    /// When a full cache last looked for blobs to forget.
    swept: Option<Instant>,
}

impl BlobCache {
    /// Remember `blob`, biomes the client is about to be told of. `false`,
    /// with nothing remembered, when it does not fit: then the client has to
    /// be sent the data.
    pub fn offer(&mut self, blob: &Blob, now: Instant) -> bool {
        self.remember(&[(blob, None)], now)
    }

    /// The client goes to another dimension. It is still given the blobs it asks
    /// for, but what changes in their old sub-chunks is nothing to it now.
    pub fn leave_places(&mut self) {
        for blob in self.waiting.values_mut() {
            blob.places.clear();
        }
        self.places = 0;
        self.late.clear();
    }

    /// [`Self::offer`] for sub-chunks, all or none of them.
    pub fn offer_sub_chunks(&mut self, blobs: &[(Blob, Place)], now: Instant) -> bool {
        let blobs: Vec<_> = blobs
            .iter()
            .map(|(blob, place)| (blob, Some(*place)))
            .collect();
        self.remember(&blobs, now)
    }

    fn remember(&mut self, blobs: &[(&Blob, Option<Place>)], now: Instant) -> bool {
        if !self.fits(blobs) {
            self.sweep(now);
            if !self.fits(blobs) {
                return false;
            }
        }
        for (blob, place) in blobs {
            let waiting = match self.waiting.entry(blob.id) {
                Entry::Occupied(waiting) => {
                    let waiting = waiting.into_mut();
                    waiting.since = now;
                    waiting
                }
                Entry::Vacant(slot) => {
                    self.bytes += blob.data.len();
                    slot.insert(Waiting {
                        data: blob.data.clone(),
                        since: now,
                        places: BTreeSet::new(),
                        owed: false,
                    })
                }
            };
            if place.is_some_and(|place| waiting.places.insert(place)) {
                self.places += 1;
            }
        }
        true
    }

    fn fits(&self, blobs: &[(&Blob, Option<Place>)]) -> bool {
        let new = || {
            blobs
                .iter()
                .filter(|(blob, _)| !self.waiting.contains_key(&blob.id))
        };
        self.waiting.len() + new().count() <= MAX_WAITING_BLOBS
            && self.places + blobs.len() <= MAX_WAITING_BLOBS
            && self.bytes + new().map(|(blob, _)| blob.data.len()).sum::<usize>()
                <= MAX_WAITING_BYTES
    }

    /// Forget what waits too long, at most once a second.
    fn sweep(&mut self, now: Instant) {
        let lately = |swept: Instant| now.duration_since(swept) < Duration::from_secs(1);
        if self.swept.is_some_and(lately) {
            return;
        }
        self.swept = Some(now);
        self.waiting
            .retain(|_, blob| blob.owed || now.duration_since(blob.since) < FORGOTTEN_AFTER);
        self.bytes = self.waiting.values().map(|blob| blob.data.len()).sum();
        self.places = self.waiting.values().map(|blob| blob.places.len()).sum();
    }

    fn settle(&mut self, id: u64) -> Option<Waiting> {
        let blob = self.waiting.remove(&id)?;
        self.bytes -= blob.data.len();
        self.places -= blob.places.len();
        Some(blob)
    }

    /// The client has the blobs `found` and lacks those of `missing`, which
    /// it is owed from now on. Whether any are new: an id the server did not
    /// name, or that was sent or asked for already, is nothing.
    pub fn answered(&mut self, found: &[u64], missing: &[u64]) -> bool {
        for id in found.iter().take(MAX_WAITING_BLOBS) {
            self.settle(*id);
        }
        // Found after all: no longer owed.
        self.owed.retain(|id| self.waiting.contains_key(id));
        let before = self.owed.len();
        for id in missing.iter().take(MAX_WAITING_BLOBS) {
            if let Some(blob) = self.waiting.get_mut(id)
                && !std::mem::replace(&mut blob.owed, true)
            {
                self.owed.push_back(*id);
            }
        }
        self.owed.len() > before
    }

    /// The next blobs to send: up to `max_bytes` of them, at least one while
    /// any is owed. They stay owed until [`Self::sent`].
    pub fn owed(&self, max_bytes: usize) -> Vec<MissingBlobData> {
        let mut bytes = 0;
        self.owed
            .iter()
            .filter_map(|id| Some((*id, &self.waiting.get(id)?.data)))
            .take_while(|(_, data)| {
                let first = bytes == 0;
                bytes += data.len();
                first || bytes <= max_bytes
            })
            .map(|(blob_id, data)| MissingBlobData {
                blob_id,
                blob_data: data.clone(),
            })
            .collect()
    }

    /// The first `count` blobs of [`Self::owed`] are on their way. Their
    /// sub-chunks are [`Self::late`] now.
    pub fn sent(&mut self, count: usize, now: Instant) {
        for _ in 0..count {
            let Some(id) = self.owed.pop_front() else {
                return;
            };
            let Some(blob) = self.settle(id) else {
                continue;
            };
            self.late.extend(blob.places.iter().map(|&place| Late {
                place,
                blob: Blob {
                    id,
                    data: blob.data.clone(),
                },
                since: now,
                sent: (0, 0),
            }));
        }
    }

    /// A sub-chunk whose changes the client is still owed.
    pub fn late(&self) -> Option<&Late> {
        self.late.last()
    }

    /// The client was sent the first `sent` of the `total` packets with the
    /// changes of [`Self::late`]; the rest did not fit its queue.
    pub fn partly_caught_up(&mut self, sent: usize, total: usize) {
        if let Some(late) = self.late.last_mut() {
            late.sent = (sent, total);
        }
    }

    /// The client was sent the changes of [`Self::late`].
    pub fn caught_up(&mut self) {
        self.late.pop();
    }

    /// Whether the client waits for anything.
    pub fn is_behind(&self) -> bool {
        !self.owed.is_empty() || !self.late.is_empty()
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

    fn ids(cache: &BlobCache, max_bytes: usize) -> Vec<u64> {
        let owed = cache.owed(max_bytes);
        owed.iter().map(|blob| blob.blob_id).collect()
    }

    #[test]
    fn a_full_cache_takes_nothing_until_it_is_answered() {
        let now = Instant::now();
        let mut cache = BlobCache::default();
        let quarter = MAX_WAITING_BYTES / 4;
        for id in 0..4 {
            assert!(cache.offer(&blob(id, quarter), now));
        }
        // Known ids cost nothing more; half of an offer is no offer.
        assert!(cache.offer(&blob(2, quarter), now));
        let half = [(blob(3, quarter), [0; 3]), (blob(9, 1), [1; 3])];
        assert!(!cache.offer_sub_chunks(&half, now));
        assert!(!cache.answered(&[], &[9]), "never told of 9");
        assert!(cache.answered(&[0], &[2, 7, 2]));
        assert_eq!(ids(&cache, MAX_WAITING_BYTES), [2]);
        cache.sent(1, now);
        assert!(!cache.is_behind());
        assert!(cache.offer(&blob(9, 2 * quarter), now));
        assert!(!cache.offer(&blob(10, 1), now));
    }

    #[test]
    fn many_small_blobs_fill_it_too() {
        let now = Instant::now();
        let mut cache = BlobCache::default();
        for id in 0..MAX_WAITING_BLOBS as u64 {
            assert!(cache.offer(&blob(id, 1), now));
        }
        assert!(!cache.offer(&blob(u64::MAX, 1), now));
        // A client that never answers is not refused for good; what it asked
        // for is not forgotten.
        assert!(cache.answered(&[], &[5]));
        let later = now + FORGOTTEN_AFTER;
        assert!(cache.offer(&blob(u64::MAX, 1), later));
        assert_eq!((cache.waiting.len(), cache.bytes), (2, 2));
        assert_eq!(ids(&cache, 1), [5]);
    }

    /// One blob may stand for any number of sub-chunks, so those count too.
    #[test]
    fn many_places_of_one_blob_fill_it_too() {
        let now = Instant::now();
        let mut cache = BlobCache::default();
        let at = |x: usize| [(blob(1, 1), [x as i32, 0, 0])];
        for x in 0..MAX_WAITING_BLOBS {
            assert!(cache.offer_sub_chunks(&at(x), now));
        }
        assert!(!cache.offer_sub_chunks(&at(MAX_WAITING_BLOBS), now));
        assert!(!cache.answered(&[1], &[]));
        assert_eq!(cache.places, 0);
        assert!(cache.offer_sub_chunks(&at(0), now));
    }

    #[test]
    fn a_blob_is_owed_until_it_is_sent() {
        let now = Instant::now();
        let mut cache = BlobCache::default();
        let blobs = [(blob(1, 10), [1; 3]), (blob(1, 10), [2; 3])];
        assert!(cache.offer_sub_chunks(&blobs, now));
        assert!(cache.offer(&blob(2, 10), now));
        assert!(cache.answered(&[], &[2, 1]));
        assert_eq!(ids(&cache, 10), [2]);
        assert_eq!(ids(&cache, 20), [2, 1]);
        assert_eq!(ids(&cache, 5), [2], "one is more than that");
        // Asking again makes it no second one.
        assert!(!cache.answered(&[], &[1]));
        assert!(cache.late().is_none());
        cache.sent(2, now);
        assert!(cache.owed(20).is_empty());
        // Both sub-chunks of the one blob may have changed meanwhile.
        let mut places = Vec::new();
        while let Some(late) = cache.late() {
            assert_eq!(late.blob, blob(1, 10));
            places.push(late.place);
            cache.caught_up();
        }
        assert_eq!(places, [[2; 3], [1; 3]]);
        assert!(!cache.is_behind());
        assert_eq!((cache.bytes, cache.places), (0, 0));
    }
}
