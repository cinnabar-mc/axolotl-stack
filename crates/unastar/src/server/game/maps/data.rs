//! The maps of a world: where each lies, how far it is zoomed out, and its
//! pixels.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use jolyne::valentine::types::EnumsMapDecorationType;
use parking_lot::Mutex;

use super::record::StoredMap;
use crate::storage::level::RawRecord;
use crate::storage::level::nbt::Compound;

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

/// The revision each map was last written in.
type Written = Arc<Mutex<HashMap<i64, u64>>>;

/// Every map of the world, by its id.
///
/// All of them stay in memory, 64 KB each once drawn on: the level records they
/// are saved with are read together when the world opens.
#[derive(Resource, Debug, Default)]
pub struct Maps {
    by_id: HashMap<i64, MapData>,
    /// Ids whose record could not be read. Nothing is drawn or saved under
    /// them, so the record stays as it is.
    unreadable: HashSet<i64>,
    /// Explorer maps whose destination is being looked for.
    pub(super) sought: HashSet<i64>,
    written: Written,
}

impl Maps {
    pub fn get(&self, id: i64) -> Option<&MapData> {
        self.by_id.get(&id)
    }

    pub fn get_mut(&mut self, id: i64) -> Option<&mut MapData> {
        self.by_id.get_mut(&id)
    }

    /// Whether a map could be started under `id`.
    pub fn is_free(&self, id: i64) -> bool {
        // -1 is the invalid actor id, which map ids share their type with.
        id != 0 && id != -1 && !self.by_id.contains_key(&id) && !self.unreadable.contains(&id)
    }

    /// An id for a new map. As for actors, it is drawn from the operating
    /// system's randomness, not from the seeded gameplay one.
    pub fn free_id(&self) -> i64 {
        loop {
            let id = rand::random();
            if self.is_free(id) {
                return id;
            }
        }
    }

    pub fn insert(&mut self, id: i64, map: MapData) {
        if self.is_free(id) {
            self.by_id.insert(id, map);
        }
    }

    pub fn count(&self) -> usize {
        self.by_id.len()
    }

    /// Take in the maps of a world that opens; each is saved already.
    pub fn load(&mut self, records: Vec<RawRecord>) {
        for (key, value) in records {
            let Some(id) = StoredMap::id(&key) else {
                tracing::warn!(key = %String::from_utf8_lossy(&key), "Map record without an id");
                continue;
            };
            match StoredMap::decode(id, &value) {
                Ok(map) => {
                    self.written.lock().insert(id, map.revision());
                    self.by_id.insert(id, map);
                }
                Err(error) => {
                    tracing::warn!(id, %error, "Map record is unreadable; leaving it as it is");
                    self.unreadable.insert(id);
                }
            }
        }
    }

    /// The maps that changed since they were last written.
    pub fn unsaved(&self) -> UnsavedMaps {
        let written = self.written.lock();
        let maps = self
            .by_id
            .iter()
            .filter(|(id, map)| written.get(*id) != Some(&map.revision()))
            .map(|(id, map)| StoredMap::of(*id, map))
            .collect();
        UnsavedMaps {
            maps,
            written: self.written.clone(),
        }
    }
}

/// Maps taken for a save. They count as written only once [`Self::saved`]
/// says so, so the next save takes them again when this one fails.
#[derive(Default)]
pub struct UnsavedMaps {
    maps: Vec<StoredMap>,
    written: Written,
}

impl UnsavedMaps {
    pub fn records(&self) -> Vec<RawRecord> {
        self.maps.iter().map(StoredMap::encode).collect()
    }

    pub fn saved(self) {
        let mut written = self.written.lock();
        written.extend(self.maps.iter().map(|map| (map.id, map.revision)));
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn a_save_that_fails_is_taken_again() {
        let mut maps = Maps::default();
        maps.insert(4, MapData::around(0, 0, 0, 0));
        assert_eq!(maps.unsaved().records().len(), 1);
        maps.unsaved().saved();
        assert!(maps.unsaved().records().is_empty());
        let save = maps.unsaved();
        maps.get_mut(4).unwrap().draw(0, &[Some(1); SIDE]);
        // Drawn on while an older state was written.
        save.saved();
        assert_eq!(maps.unsaved().records().len(), 1);
    }
}
