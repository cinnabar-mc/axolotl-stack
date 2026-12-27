//! Evict idle geometry. Keep the original biome choices and mutable placement state.

use super::{ChunkStarts, StructureContext};
use crate::features::{Heightmap, JavaState};
use crate::structures::piece::PlacementState;
use lru::LruCache;
use std::io;
use std::sync::{Arc, Mutex, OnceLock};

type Pos = (i32, i32);
pub(super) type Slot = Arc<OnceLock<Entry>>;

pub(super) struct Entry {
    pub(super) starts: ChunkStarts,
    pub(super) biomes: Vec<u8>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct History {
    pub(super) biomes: Vec<u8>,
    pub(super) pieces: Vec<(usize, PlacementState)>,
}

pub(super) struct Cache {
    pub(super) slots: LruCache<Pos, Slot>,
    directory: Option<tempfile::TempDir>,
}

/// Cover several simultaneous 17 × 17 reference scans.
pub(super) const CAPACITY: usize = 4096;

impl Cache {
    /// A directory is needed only after evicting a start that consulted the biome source.
    pub(super) fn new() -> Self {
        Self {
            slots: LruCache::unbounded(),
            directory: None,
        }
    }

    /// An outstanding reference pins the one shared instance of a mutable piece.
    pub(super) fn slot(&mut self, pos: Pos) -> io::Result<Slot> {
        if let Some(slot) = self.slots.get(&pos) {
            return Ok(slot.clone());
        }
        while self.slots.len() >= CAPACITY {
            let Some((&key, entry)) = self.slots.iter().rev().find_map(|(key, slot)| {
                let entry = slot.get()?;
                (Arc::strong_count(slot) == 1
                    && (entry.starts.is_empty() || Arc::strong_count(&entry.starts) == 1))
                    .then_some((key, entry))
            }) else {
                break;
            };
            if !entry.biomes.is_empty() {
                if self.directory.is_none() {
                    self.directory = Some(tempfile::tempdir()?);
                }
                let path = self.directory.as_ref().unwrap().path().join(filename(key));
                let pieces = entry
                    .starts
                    .iter()
                    .flat_map(|s| &s.pieces)
                    .enumerate()
                    .filter_map(|(i, piece)| piece.placement_state().map(|state| (i, state)))
                    .collect();
                let history = History {
                    biomes: entry.biomes.clone(),
                    pieces,
                };
                std::fs::write(path, serde_json::to_vec(&history)?)?;
            }
            self.slots.pop(&key);
        }
        let slot = Slot::default();
        self.slots.put(pos, slot.clone());
        Ok(slot)
    }

    /// An untouched position has no history.
    pub(super) fn load(&self, pos: Pos) -> io::Result<Option<History>> {
        let Some(directory) = &self.directory else {
            return Ok(None);
        };
        match std::fs::read(directory.path().join(filename(pos))) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Signed chunk coordinates within a single dimension.
fn filename((x, z): Pos) -> String {
    format!("{x}.{z}")
}

/// A replay must neither consume nor change the thread's climate tie breaker.
pub(super) struct Samples<'a> {
    pub(super) source: &'a dyn StructureContext,
    pub(super) replay: Option<&'a [u8]>,
    pub(super) seen: Mutex<Vec<u8>>,
}

impl StructureContext for Samples<'_> {
    fn seed(&self) -> i64 {
        self.source.seed()
    }
    fn min_y(&self) -> i32 {
        self.source.min_y()
    }
    fn height(&self) -> i32 {
        self.source.height()
    }
    fn level_min_y(&self) -> i32 {
        self.source.level_min_y()
    }
    fn level_height(&self) -> i32 {
        self.source.level_height()
    }
    fn sea_level(&self) -> i32 {
        self.source.sea_level()
    }
    fn base_height(&self, x: i32, z: i32, kind: Heightmap) -> i32 {
        self.source.base_height(x, z, kind)
    }
    fn base_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        self.source.base_column(x, z, out);
    }
    fn noise_biome(&self, x: i32, y: i32, z: i32) -> u8 {
        let mut seen = self.seen.lock().expect("structure biome samples");
        let biome = match self.replay {
            Some(previous) => previous[seen.len()],
            None => self.source.noise_biome(x, y, z),
        };
        seen.push(biome);
        biome
    }
}
