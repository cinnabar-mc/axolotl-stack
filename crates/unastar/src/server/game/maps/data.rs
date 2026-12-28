//! The maps of a world: where each lies, how far it is zoomed out, and its
//! pixels.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Weak};

use bevy_ecs::prelude::Resource;
use jolyne::valentine::types::EnumsMapDecorationType;
use parking_lot::Mutex;
use tokio::runtime::RuntimeFlavor;

use super::record::StoredMap;
use crate::storage::level::nbt::Compound;
use crate::storage::maps::MapStore;
use crate::storage::{StorageError, StorageResult};
use crate::world::ecs::manager::block_on_storage;

/// Pixels along each side of a map.
pub const SIDE: usize = 128;
pub const PIXELS: usize = SIDE * SIDE;
/// The furthest a map zooms out: a pixel is 16 blocks wide.
pub const MAX_SCALE: u8 = 4;
/// What a map at the closest scale shows before its middle.
const HALF: i32 = SIDE as i32 / 2;
/// How far from the origin a map may start.
const WORLD_EDGE: i32 = 30_000_000;
/// How far from the origin the middle of one can be: at the edge, further out.
pub(super) const FURTHEST: i32 = WORLD_EDGE + ((SIDE as i32) << MAX_SCALE);

/// The colours of one column of pixels; `None` leaves a pixel as it is.
pub type Column = [Option<u32>; SIDE];

/// The place an explorer map leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Destination {
    pub icon: EnumsMapDecorationType,
    /// The block column.
    pub block: [i32; 2],
}

/// One map.
#[derive(Debug, Clone)]
pub struct MapData {
    pub dimension: i32,
    /// The block in the middle, x and z.
    pub center: [i32; 2],
    /// A pixel is `1 << scale` blocks wide.
    pub scale: u8,
    /// A locked map is never drawn on again.
    pub locked: bool,
    /// The map this one was zoomed out or locked from.
    pub parent: Option<i64>,
    /// What an explorer map leads to.
    pub destination: Option<Destination>,
    /// The structure an explorer map is to lead to, as long as nobody has seen
    /// the map and nothing was looked for.
    pub leads_to: Option<String>,
    /// Row by row, as they go to the client and to disk ([`pixel`]); none as
    /// long as nothing was drawn. Shared with a save that is still being
    /// written.
    pixels: Arc<Vec<u32>>,
    /// The revision each column last changed in.
    columns: [u64; SIDE],
    /// Counts the changes since the map was made or loaded, from 1.
    revision: u64,
    /// Fields of its record this server does not use.
    pub(super) extra: Compound,
}

/// A map nothing was drawn on.
static BLANK: [u32; PIXELS] = [0; PIXELS];

/// A colour (`0xRRGGBB`) as a map's pixel: red in the lowest byte, opaque.
pub const fn pixel(rgb: u32) -> u32 {
    0xff00_0000 | ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)
}

impl MapData {
    /// A blank map of the part of the world around a block. Maps of one scale
    /// lie side by side, so that two started in one part are the same.
    pub fn around(x: i32, z: i32, scale: u8, dimension: i32) -> Self {
        let scale = scale.min(MAX_SCALE);
        let side = (SIDE as i32) << scale;
        let middle = |at: i32| {
            let at = at.clamp(-WORLD_EDGE, WORLD_EDGE) + HALF;
            at.div_euclid(side) * side + side / 2 - HALF
        };
        Self::with_pixels([middle(x), middle(z)], scale, dimension, Vec::new())
    }

    pub(super) fn with_pixels(
        center: [i32; 2],
        scale: u8,
        dimension: i32,
        pixels: Vec<u32>,
    ) -> Self {
        debug_assert!(pixels.is_empty() || pixels.len() == PIXELS);
        Self {
            dimension,
            center,
            scale,
            locked: false,
            parent: None,
            destination: None,
            leads_to: None,
            pixels: Arc::new(pixels),
            columns: [1; SIDE],
            revision: 1,
            extra: Compound::new(),
        }
    }

    /// The map one step further out that this one, called `id`, lies on: blank.
    pub fn zoomed_out(&self, id: i64) -> Self {
        let [x, z] = self.center;
        Self {
            parent: Some(id),
            ..Self::around(x, z, self.scale + 1, self.dimension)
        }
    }

    /// This map, called `id`, as it is now and stays.
    pub fn locked_copy(&self, id: i64) -> Self {
        Self {
            locked: true,
            parent: Some(id),
            columns: [1; SIDE],
            revision: 1,
            ..self.clone()
        }
    }

    pub fn pixels(&self) -> &[u32] {
        pixels_or_blank(&self.pixels)
    }

    pub(super) fn shared_pixels(&self) -> Arc<Vec<u32>> {
        self.pixels.clone()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether column `x` changed after `revision`.
    pub fn changed_since(&self, x: usize, revision: u64) -> bool {
        self.columns[x] > revision
    }

    /// Blocks per pixel.
    pub fn blocks_per_pixel(&self) -> i32 {
        1 << self.scale
    }

    /// Where a block lies on the map in pixels from its middle; beyond
    /// ±[`SIDE`]` / 2` it is off the map.
    pub fn offset(&self, x: f64, z: f64) -> [f64; 2] {
        let blocks = f64::from(self.blocks_per_pixel());
        [
            (x - f64::from(self.center[0])) / blocks,
            (z - f64::from(self.center[1])) / blocks,
        ]
    }

    /// Draw `colors` over column `x`. A map drawn on again as it is stays
    /// unchanged: nothing is sent or saved for it.
    pub fn draw(&mut self, x: usize, colors: &Column) {
        let differs = |y: usize, color: Option<u32>| {
            color.is_some_and(|color| self.pixels()[y * SIDE + x] != color)
        };
        if self.locked
            || !colors
                .iter()
                .enumerate()
                .any(|(y, color)| differs(y, *color))
        {
            return;
        }
        let pixels = Arc::make_mut(&mut self.pixels);
        pixels.resize(PIXELS, 0);
        for (y, color) in colors.iter().enumerate() {
            if let Some(color) = color {
                pixels[y * SIDE + x] = *color;
            }
        }
        self.revision += 1;
        self.columns[x] = self.revision;
    }
}

/// All pixels of a map that keeps none while it is blank.
pub(super) fn pixels_or_blank(pixels: &[u32]) -> &[u32] {
    if pixels.is_empty() { &BLANK } else { pixels }
}

/// The revision each map was last written in. It outlives the map in memory, so
/// that a map read again goes on from there and nobody is sent it anew.
type Written = Arc<Mutex<HashMap<i64, u64>>>;

/// What there is of a map someone uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Here,
    /// It is being read, or will be when fewer others are: ask again.
    Later,
    /// The id has no map.
    Nothing,
}

/// Ticks a map stays in memory after it was last wanted.
const KEPT_TICKS: u64 = 200;
/// Maps read from storage at once.
const MOST_LOADS: usize = 64;
/// Ids without a map that are remembered, so that an item that names one does
/// not have storage asked again and again.
const MOST_ABSENT: usize = 1024;
/// Maps encoded and written together: 1 MB.
const BATCH: usize = 16;

/// The storage of the maps, and what comes from it.
struct Shelf {
    store: Arc<dyn MapStore>,
    /// Reads run here; without one (tools, tests) they are waited for.
    runtime: Option<tokio::runtime::Handle>,
    sender: Sender<Read>,
    read: Mutex<Receiver<Read>>,
}

type Read = (i64, Result<Option<MapData>, String>);

impl Shelf {
    fn read(&self, id: i64) {
        let (store, sender) = (self.store.clone(), self.sender.clone());
        let work = async move {
            let map = match store.load_map(id).await {
                Ok(Some(record)) => StoredMap::decode(id, &record)
                    .map(Some)
                    .map_err(|error| error.to_string()),
                Ok(None) => Ok(None),
                Err(error) => Err(error.to_string()),
            };
            let _ = sender.send((id, map));
        };
        match &self.runtime {
            Some(runtime) => {
                runtime.spawn(work);
            }
            None => block_on_storage(work),
        }
    }
}

struct Kept {
    map: MapData,
    /// The tick it was last wanted in.
    wanted: u64,
}

/// The maps of the world that someone uses, by id.
///
/// A map is read when an item that shows it is seen ([`Self::want`]) and leaves
/// memory when nobody wants it any more and it is saved ([`Self::tidy`]). In a
/// world without storage all of them stay.
#[derive(Resource, Default)]
pub struct Maps {
    by_id: HashMap<i64, Kept>,
    shelf: Option<Shelf>,
    /// Being read.
    awaited: HashSet<i64>,
    /// Ids storage has no map for.
    absent: HashSet<i64>,
    /// Ids whose record could not be read. Nothing is drawn or saved under
    /// them, so the record stays as it is.
    unreadable: HashSet<i64>,
    /// Explorer maps whose destination is being looked for.
    pub(super) sought: HashMap<i64, Sought>,
    /// Maps of items made where the maps could not be changed (loot).
    promised: Mutex<Vec<(i64, MapData)>>,
    written: Written,
    /// Maps that may have no record yet.
    fresh: HashSet<i64>,
    /// Whose turn it is to write.
    turn: Turn,
    /// Maps started since the server did.
    started: i32,
}

/// A search for the destination of an explorer map.
#[derive(Debug, Default)]
pub(super) struct Sought {
    /// Alive as long as the search may still answer. One that panics or is
    /// dropped with its world never does.
    pub search: Weak<()>,
    /// The tick it began in.
    pub since: u64,
}

/// Held while maps are written, so that no older state lands after a newer one.
type Turn = Arc<tokio::sync::Mutex<()>>;

impl Maps {
    /// Keep the maps in `store` from now on.
    pub fn keep_in(&mut self, store: Arc<dyn MapStore>) {
        let runtime = tokio::runtime::Handle::try_current()
            .ok()
            .filter(|runtime| runtime.runtime_flavor() == RuntimeFlavor::MultiThread);
        let (sender, read) = channel();
        self.shelf = Some(Shelf {
            store,
            runtime,
            sender,
            read: Mutex::new(read),
        });
    }

    pub fn get(&self, id: i64) -> Option<&MapData> {
        self.by_id.get(&id).map(|kept| &kept.map)
    }

    pub fn get_mut(&mut self, id: i64) -> Option<&mut MapData> {
        self.by_id.get_mut(&id).map(|kept| &mut kept.map)
    }

    /// Someone uses map `id` in tick `now`: whether it is here. It is read if
    /// storage may have it. An item that names an id without a map starts none.
    pub fn want(&mut self, id: i64, now: u64) -> Wanted {
        if let Some(kept) = self.by_id.get_mut(&id) {
            kept.wanted = now;
            return Wanted::Here;
        }
        if self
            .promised
            .lock()
            .iter()
            .any(|(promised, _)| *promised == id)
        {
            return Wanted::Later;
        }
        if !self.is_free(id) || self.absent.contains(&id) {
            return Wanted::Nothing;
        }
        let Some(shelf) = &self.shelf else {
            return Wanted::Nothing;
        };
        if self.awaited.len() < MOST_LOADS && self.awaited.insert(id) {
            shelf.read(id);
        }
        Wanted::Later
    }

    /// How many maps there are, those promised too.
    #[cfg(all(test, feature = "java-data"))]
    pub(crate) fn count_with_promised(&self) -> usize {
        self.by_id.len() + self.promised.lock().len()
    }

    /// Whether there is certainly no map `id`: none is here, promised or unreadable, and
    /// storage, if there is one, was asked and has none.
    pub fn has_none(&self, id: i64) -> bool {
        let promised = |maps: &[(i64, MapData)]| maps.iter().any(|(promised, _)| *promised == id);
        !self.by_id.contains_key(&id)
            && !self.unreadable.contains(&id)
            && !promised(&self.promised.lock())
            && (self.shelf.is_none() || self.absent.contains(&id))
    }

    /// The id `map` will have from the next tick on.
    pub fn promise(&self, map: MapData) -> i64 {
        let id = self.free_id();
        self.promised.lock().push((id, map));
        id
    }

    /// Put `map` in the place of map `id`, for everyone who has that.
    pub fn replace(&mut self, id: i64, mut map: MapData, now: u64) {
        let before = self.get(id).map_or(0, |map| map.revision);
        let written = self.written.lock().get(&id).copied().unwrap_or(0);
        map.revision = before.max(written) + 1;
        map.columns = [map.revision; SIDE];
        self.by_id.insert(id, Kept { map, wanted: now });
    }

    /// Take in the maps that were promised or read since the last tick.
    pub fn arrive(&mut self, now: u64) {
        for (id, map) in std::mem::take(self.promised.get_mut()) {
            self.insert(id, map, now);
        }
        let Some(shelf) = &mut self.shelf else {
            return;
        };
        let read: Vec<Read> = shelf.read.get_mut().try_iter().collect();
        for (id, map) in read {
            self.awaited.remove(&id);
            match map {
                Ok(Some(mut map)) => {
                    let written = *self.written.lock().entry(id).or_insert(map.revision);
                    map.revision = written;
                    map.columns = [written; SIDE];
                    self.by_id.insert(id, Kept { map, wanted: now });
                }
                Ok(None) => {
                    if self.absent.len() >= MOST_ABSENT {
                        self.absent.clear();
                    }
                    self.absent.insert(id);
                }
                Err(error) => {
                    tracing::warn!(id, %error, "Map record is unreadable; leaving it as it is");
                    self.unreadable.insert(id);
                }
            }
        }
    }

    /// Forget the maps nobody wanted lately that storage has as they are.
    pub fn tidy(&mut self, now: u64) {
        if self.shelf.is_none() {
            return;
        }
        let written = self.written.lock();
        self.fresh.retain(|id| !written.contains_key(id));
        self.by_id.retain(|id, kept| {
            now.saturating_sub(kept.wanted) < KEPT_TICKS
                || written.get(id) != Some(&kept.map.revision)
        });
    }

    /// Whether a map could be started under `id`.
    fn is_free(&self, id: i64) -> bool {
        // -1 is the invalid actor id, which map ids share their type with.
        id != 0 && id != -1 && !self.by_id.contains_key(&id) && !self.unreadable.contains(&id)
    }

    /// An id for a new map. As for actors, it is drawn from the operating
    /// system's randomness, not from the seeded gameplay one, so it does not
    /// meet the id of a map that is not in memory.
    pub fn free_id(&self) -> i64 {
        loop {
            let id = rand::random();
            if self.is_free(id) {
                return id;
            }
        }
    }

    /// Start a map under an id of [`Self::free_id`]. Which one it is since the
    /// server started.
    pub fn insert(&mut self, id: i64, map: MapData, now: u64) -> i32 {
        if self.is_free(id) {
            self.absent.remove(&id);
            self.by_id.insert(id, Kept { map, wanted: now });
            if self.shelf.is_some() {
                self.fresh.insert(id);
            }
            self.started = self.started.saturating_add(1);
        }
        self.started
    }

    /// Maps in memory.
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.by_id.len()
    }

    /// The maps that changed since they were last written.
    pub fn unsaved(&self) -> UnsavedMaps {
        let written = self.written.lock();
        let changed = self
            .by_id
            .iter()
            .filter(|(id, kept)| written.get(*id) != Some(&kept.map.revision))
            .map(|(id, kept)| StoredMap::of(*id, &kept.map));
        self.to_save(changed.collect())
    }

    /// The maps without a record yet. They are written before any player or
    /// chunk, whose items may name them ([`UnsavedMaps::write_first`]).
    pub fn without_record(&self) -> UnsavedMaps {
        let written = self.written.lock();
        let new = self.fresh.iter().filter(|id| !written.contains_key(*id));
        let new = new.filter_map(|id| Some(StoredMap::of(*id, self.get(*id)?)));
        self.to_save(new.collect())
    }

    /// `maps` and those promised since the last tick, whose items may be in a
    /// chest already.
    fn to_save(&self, mut maps: Vec<StoredMap>) -> UnsavedMaps {
        let Some(shelf) = &self.shelf else {
            return UnsavedMaps::default();
        };
        let promised = self.promised.lock();
        maps.extend(promised.iter().map(|(id, map)| StoredMap::of(*id, map)));
        UnsavedMaps {
            maps,
            store: Some(shelf.store.clone()),
            written: self.written.clone(),
            turn: self.turn.clone(),
        }
    }
}

/// Maps taken for a save. They count as written only once they are, so the next
/// save takes them again when this one fails.
#[derive(Default)]
pub struct UnsavedMaps {
    maps: Vec<StoredMap>,
    store: Option<Arc<dyn MapStore>>,
    written: Written,
    turn: Turn,
}

impl UnsavedMaps {
    /// Write them before a record whose items may name them is written, so that
    /// a crash leaves no item without its map. When that fails the record is
    /// written all the same, and the next save takes the maps again.
    pub async fn write_first(self) {
        if let Err(error) = self.write().await {
            tracing::warn!(%error, "Failed to save new maps");
        }
    }

    /// Encode and write them, [`BATCH`] at a time.
    pub async fn write(mut self) -> StorageResult<()> {
        let Some(store) = self.store else {
            return Ok(());
        };
        while !self.maps.is_empty() {
            let rest = self.maps.len().saturating_sub(BATCH);
            let mut batch = self.maps.split_off(rest);
            let _turn = self.turn.lock().await;
            {
                // Another save may have written this state or a later one.
                let written = self.written.lock();
                batch.retain(|map| written.get(&map.id).is_none_or(|at| *at < map.revision));
            }
            if batch.is_empty() {
                continue;
            }
            let revisions: Vec<_> = batch.iter().map(|map| (map.id, map.revision)).collect();
            let records: Vec<(i64, Vec<u8>)> = tokio::task::spawn_blocking(move || {
                batch.iter().map(|map| (map.id, map.encode())).collect()
            })
            .await
            .map_err(|error| StorageError::Database(format!("Join error: {error}")))?;
            store.save_maps(records).await?;
            self.written.lock().extend(revisions);
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.maps.len()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn maps_of_a_scale_lie_side_by_side_and_inside_the_next() {
        let center = |x, z, scale| MapData::around(x, z, scale, 0).center;
        assert_eq!(center(0, 0, 0), [0, 0]);
        assert_eq!(center(63, -64, 0), [0, 0]);
        assert_eq!(center(64, -65, 0), [128, -128]);
        assert_eq!(center(0, 0, 1), [64, 64]);
        let mut map = MapData::around(-1000, 700, 0, 0);
        for _ in 0..MAX_SCALE {
            let out = map.zoomed_out(5);
            let reach = SIDE as i32 / 2 * out.blocks_per_pixel();
            for axis in 0..2 {
                let off = (map.center[axis] - out.center[axis]).abs();
                assert!(
                    off + reach / 2 <= reach,
                    "{:?} on {:?}",
                    map.center,
                    out.center
                );
            }
            map = out;
        }
        // A claimed position far outside the world does not overflow.
        MapData::around(i32::MAX, i32::MIN, MAX_SCALE, 0);
    }

    #[test]
    fn only_a_column_that_changed_gets_a_new_revision() {
        let mut map = MapData::around(0, 0, 0, 0);
        let mut column: Column = [None; SIDE];
        column[3] = Some(pixel(0x112233));
        map.draw(7, &column);
        assert_eq!(map.pixels()[3 * SIDE + 7], 0xff33_2211);
        assert!(map.changed_since(7, 1) && !map.changed_since(6, 1));
        let revision = map.revision();
        map.draw(7, &column);
        assert_eq!(map.revision(), revision);

        let mut locked = map.locked_copy(1);
        column[3] = Some(pixel(0));
        locked.draw(7, &column);
        assert_eq!(locked.pixels(), map.pixels());
    }

    /// Storage that can be told to fail.
    #[derive(Default)]
    pub struct Drawer {
        pub maps: Mutex<HashMap<i64, Vec<u8>>>,
        fails: AtomicBool,
    }

    #[async_trait::async_trait]
    impl MapStore for Drawer {
        async fn load_map(&self, id: i64) -> StorageResult<Option<Vec<u8>>> {
            Ok(self.maps.lock().get(&id).cloned())
        }

        async fn save_maps(&self, maps: Vec<(i64, Vec<u8>)>) -> StorageResult<()> {
            if self.fails.load(Ordering::Relaxed) {
                return Err(StorageError::Database("full".into()));
            }
            assert!(maps.len() <= BATCH);
            self.maps.lock().extend(maps);
            Ok(())
        }
    }

    fn stored() -> (Maps, Arc<Drawer>) {
        let (mut maps, drawer) = (Maps::default(), Arc::new(Drawer::default()));
        maps.keep_in(drawer.clone());
        (maps, drawer)
    }

    #[tokio::test]
    async fn a_save_that_fails_is_taken_again() {
        let (mut maps, drawer) = stored();
        for id in 1..=40 {
            maps.insert(id, MapData::around(0, 0, 0, 0), 0);
        }
        drawer.fails.store(true, Ordering::Relaxed);
        assert!(maps.unsaved().write().await.is_err());
        assert_eq!(maps.unsaved().len(), 40);
        drawer.fails.store(false, Ordering::Relaxed);
        maps.unsaved().write().await.unwrap();
        assert_eq!(maps.unsaved().len(), 0);
        assert_eq!(drawer.maps.lock().len(), 40);
        // Drawn on while an older state is written.
        let map = maps.get_mut(4).unwrap();
        map.draw(0, &[Some(1); SIDE]);
        let save = maps.unsaved();
        maps.get_mut(4).unwrap().draw(1, &[Some(1); SIDE]);
        save.write().await.unwrap();
        assert_eq!(maps.unsaved().len(), 1);
    }

    #[tokio::test]
    async fn an_older_state_never_lands_after_a_newer_one() {
        let (mut maps, drawer) = stored();
        maps.insert(4, MapData::around(0, 0, 0, 0), 0);
        let older = maps.without_record();
        assert_eq!(older.len(), 1);
        maps.get_mut(4).unwrap().draw(0, &[Some(1); SIDE]);
        maps.unsaved().write().await.unwrap();
        assert_eq!(maps.without_record().len(), 0);
        let newer = drawer.maps.lock()[&4].clone();
        older.write().await.unwrap();
        assert!(drawer.maps.lock()[&4] == newer);
        assert_eq!(maps.unsaved().len(), 0);
    }

    #[tokio::test]
    async fn a_promised_map_is_saved_before_it_arrives() {
        let (mut maps, drawer) = stored();
        let id = maps.promise(MapData::around(0, 0, 0, 0));
        assert_eq!(maps.want(id, 0), Wanted::Later);
        assert_eq!(maps.unsaved().len(), 1);
        maps.without_record().write().await.unwrap();
        assert!(drawer.maps.lock().contains_key(&id));
        maps.arrive(0);
        assert_eq!(maps.want(id, 0), Wanted::Here);
        assert_eq!(maps.unsaved().len(), 0);
    }

    #[tokio::test]
    async fn a_map_nobody_wants_leaves_memory_and_comes_back_as_it_was() {
        let (mut maps, _drawer) = stored();
        maps.insert(4, MapData::around(0, 0, 0, 0), 0);
        maps.get_mut(4).unwrap().draw(7, &[Some(1); SIDE]);
        let drawn = maps.get(4).unwrap().clone();
        maps.tidy(1000);
        assert_eq!(maps.count(), 1, "not saved yet");
        maps.unsaved().write().await.unwrap();
        maps.tidy(KEPT_TICKS - 1);
        assert_eq!(maps.count(), 1, "wanted lately");
        maps.tidy(1000);
        assert_eq!(maps.count(), 0);

        assert_eq!(maps.want(4, 1000), Wanted::Later);
        maps.arrive(1000);
        let back = maps.get(4).expect("read again");
        assert!(back.pixels() == drawn.pixels());
        // Whoever was sent all of it needs nothing more.
        assert_eq!(back.revision(), drawn.revision());
        assert_eq!(maps.unsaved().len(), 0);
    }

    #[tokio::test]
    async fn an_id_without_a_map_starts_none_and_is_asked_for_once() {
        let (mut maps, drawer) = stored();
        drawer.maps.lock().insert(9, vec![1, 2, 3]);
        for id in [5, 9] {
            assert_eq!(maps.want(id, 0), Wanted::Later, "it may be there");
            maps.arrive(0);
            assert_eq!(maps.want(id, 0), Wanted::Nothing, "{id}");
        }
        assert_eq!(maps.count(), 0);
        assert!(!maps.is_free(9), "the damaged record is left alone");
        assert_eq!(maps.unsaved().len(), 0);
        // One client cannot have all of storage read.
        for id in 100..1000 {
            assert_eq!(maps.want(id, 0), Wanted::Later);
        }
        assert_eq!(maps.awaited.len(), MOST_LOADS);
        maps.arrive(0);
        assert_eq!(maps.want(100 + MOST_LOADS as i64, 0), Wanted::Later);
        assert_eq!(maps.want(100, 0), Wanted::Nothing);
    }
}
