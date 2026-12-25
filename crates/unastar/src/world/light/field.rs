//! The stored block light and the floods that keep it right.
//!
//! Light is kept per sub-chunk and only for the *lit* ones: those someone
//! has read near. Light spreads between lit sub-chunks only. Before a read,
//! [`LightField::level`] settles everything within the reach of light around
//! the position ([`REACH`] blocks): it takes out columns that left the world
//! or were replaced, follows the writes the chunks logged since the last
//! read, and lights the sub-chunks not lit yet. Whatever lies further away
//! cannot change the answer and stays as it is.
//!
//! Why that is enough: a cell's light is always backed by a chain of
//! neighbours, each at least one level brighter, that ends in an emitter or
//! in a cell whose write was not followed yet. The chain of a lit cell has
//! at most [`REACH`] steps, and every write within that distance has been
//! followed, so it ends in an emitter; and every cell on the way from an
//! emitter that can light the position is lit and up to date too.
//!
//! A change is followed in two steps. *Unlight*, brightest first: put out the
//! changed cells and every dimmer neighbour in turn, noting the cells that
//! touch light that stays. *Relight*: give those cells the best of their own
//! emission and their neighbours' light, then spread, brightest first, so
//! each cell is spread from once.

use std::collections::HashMap;

use glam::IVec3;
use unastar_data::light::BlockLight;

use super::writes::LogMark;
use super::{LoadedChunks, MAX_LIGHT};
use crate::world::chunk::{BLOCKS_PER_SUBCHUNK, Chunk, MIN_Y, SUBCHUNK_COUNT, SUBCHUNK_SIZE};

/// How far light reaches: an emitter of [`MAX_LIGHT`] lights a cell this many
/// blocks away with 1.
const REACH: i32 = MAX_LIGHT as i32 - 1;
/// The least light a cell takes from light entering it, also a cell that
/// dampens none.
const MIN_LOSS: u8 = 1;

const SECTIONS: usize = SUBCHUNK_COUNT as usize;
const SIDE: i32 = SUBCHUNK_SIZE as i32;
const HEIGHT: i32 = SECTIONS as i32 * SIDE;
/// Cells on one face of a sub-chunk.
const FACE_CELLS: u64 = (SUBCHUNK_SIZE * SUBCHUNK_SIZE) as u64;
const FACES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Chunk coordinates of a column.
type ColumnKey = (i32, i32);
/// Positions waiting at each light level.
type ByLevel = [Vec<IVec3>; MAX_LIGHT as usize + 1];

/// The light of one sub-chunk: a nibble per cell, `y << 8 | z << 4 | x`.
type Levels = [u8; BLOCKS_PER_SUBCHUNK / 2];

/// The stored light of one chunk column.
struct Column {
    /// How far the chunk's log was followed; also tells the chunk apart from
    /// one that replaces it.
    followed: LogMark,
    /// The lit sub-chunks, bit 0 the lowest.
    lit: u32,
    /// Allocated where light reached.
    levels: [Option<Box<Levels>>; SECTIONS],
}

impl Column {
    fn new(followed: LogMark) -> Self {
        Self {
            followed,
            lit: 0,
            levels: std::array::from_fn(|_| None),
        }
    }

    /// Whether this is the light of `chunk`, all of it followable.
    fn is_of(&self, chunk: &Chunk) -> bool {
        chunk.light_log().since(self.followed).is_some()
    }

    #[inline]
    fn level(&self, section: usize, cell: usize) -> u8 {
        self.levels[section]
            .as_ref()
            .map_or(0, |levels| levels[cell >> 1] >> ((cell & 1) * 4) & 15)
    }

    fn set_level(&mut self, section: usize, cell: usize, level: u8) {
        let levels = match &mut self.levels[section] {
            Some(levels) => levels,
            None if level == 0 => return,
            none => none.insert(Box::new([0; BLOCKS_PER_SUBCHUNK / 2])),
        };
        let shift = (cell & 1) * 4;
        let pair = &mut levels[cell >> 1];
        *pair = *pair & !(15 << shift) | level << shift;
    }
}

/// The block light of a world (see the module docs).
#[derive(Default)]
pub struct LightField {
    columns: HashMap<ColumnKey, Column>,
    work: Work,
}

/// Queues reused between floods, and the work counter.
#[derive(Default)]
struct Work {
    /// Cells put out, by the level they had.
    out: ByLevel,
    /// Cells to give their light back.
    relit: Vec<IVec3>,
    /// Cells to spread from, by their level.
    spread: ByLevel,
    visited: u64,
}

impl LightField {
    /// The block light at `pos` as the blocks of `chunks` are now: 0 above and
    /// below the world and where no chunk is loaded.
    pub fn level(&mut self, chunks: &impl LoadedChunks, pos: IVec3) -> u8 {
        let height = pos.y - MIN_Y;
        if !(0..HEIGHT).contains(&height) {
            return 0;
        }
        self.settle(chunks, pos);
        self.columns
            .get(&(pos.x >> 4, pos.z >> 4))
            .map_or(0, |column| {
                column.level((height >> 4) as usize, cell_index(pos.with_y(height)))
            })
    }

    /// Cells looked at one by one since the field was made: written cells,
    /// cells light was taken from or spread from, and the cells searched for
    /// emitters and incoming light when a sub-chunk is lit.
    pub fn cells_visited(&self) -> u64 {
        self.work.visited
    }

    /// Bytes of stored light.
    pub fn stored_bytes(&self) -> usize {
        let sections = self
            .columns
            .values()
            .flat_map(|column| &column.levels)
            .flatten()
            .count();
        sections * size_of::<Levels>() + self.columns.len() * size_of::<Column>()
    }

    /// Drop the columns that left the world, with the light they gave others.
    /// Reads are right without this; it frees their memory.
    pub fn forget_unloaded(&mut self, chunks: &impl LoadedChunks) {
        let gone: Vec<ColumnKey> = self
            .columns
            .iter()
            .filter(|&(&key, column)| !chunks.chunk(key).is_some_and(|chunk| column.is_of(chunk)))
            .map(|(&key, _)| key)
            .collect();
        self.forget(chunks, &gone);
    }

    /// Take `gone` out, then the light that entered the others from them.
    fn forget(&mut self, chunks: &impl LoadedChunks, gone: &[ColumnKey]) {
        // All of them first: light is only followed into columns that stay.
        let taken: Vec<(ColumnKey, Column)> = gone
            .iter()
            .filter_map(|&key| Some((key, self.columns.remove(&key)?)))
            .collect();
        for (key, column) in taken {
            Window::open(&mut self.columns, &mut self.work, chunks, key).withdraw(&column);
        }
    }

    /// Bring everything within reach of `pos` up to date.
    fn settle(&mut self, chunks: &impl LoadedChunks, pos: IVec3) {
        let near: [Option<(ColumnKey, u32, Option<&Chunk>)>; 9] = std::array::from_fn(|slot| {
            let (key, sections) = reached(pos, slot as i32)?;
            Some((key, sections, chunks.chunk(key)))
        });
        let near = || near.iter().flatten().copied();
        let settled = near().all(
            |(key, sections, chunk)| match (self.columns.get(&key), chunk) {
                (Some(column), Some(chunk)) => {
                    sections & !column.lit == 0
                        && chunk
                            .light_log()
                            .since(column.followed)
                            .is_some_and(<[u32]>::is_empty)
                }
                (None, None) => true,
                _ => false,
            },
        );
        if settled {
            return;
        }
        let gone: Vec<ColumnKey> = near()
            .filter(|(key, _, chunk)| {
                self.columns
                    .get(key)
                    .is_some_and(|column| !chunk.is_some_and(|chunk| column.is_of(chunk)))
            })
            .map(|(key, ..)| key)
            .collect();
        self.forget(chunks, &gone);
        for (key, sections, chunk) in near() {
            let Some(chunk) = chunk else {
                continue;
            };
            let now = chunk.light_log().mark();
            let column = self.columns.entry(key).or_insert_with(|| Column::new(now));
            let written = column.followed != now;
            let unlit = sections & !column.lit;
            if !written && unlit == 0 {
                continue;
            }
            let mut window = Window::open(&mut self.columns, &mut self.work, chunks, key);
            if written {
                window.follow_writes();
            }
            if unlit != 0 {
                window.light(unlit);
            }
        }
    }
}

/// The column in `slot` (0..9) of the 3 x 3 around `pos` and those of its
/// sub-chunks light can reach `pos` from; `None` if it is too far.
fn reached(pos: IVec3, slot: i32) -> Option<(ColumnKey, u32)> {
    let away = |step: i32, local: i32| match step {
        -1 => local + 1,
        1 => SIDE - local,
        _ => 0,
    };
    let (dx, dz) = (slot / 3 - 1, slot % 3 - 1);
    let left = REACH - away(dx, pos.x & 15) - away(dz, pos.z & 15);
    if left < 0 {
        return None;
    }
    let bottom = (pos.y - left - MIN_Y).max(0) >> 4;
    let top = (pos.y + left - MIN_Y).min(HEIGHT - 1) >> 4;
    let sections = (bottom..=top).fold(0, |bits, section| bits | 1 << section);
    Some((((pos.x >> 4) + dx, (pos.z >> 4) + dz), sections))
}

/// The index of a position in its sub-chunk, its y counted from the bottom of
/// the world.
#[inline]
fn cell_index(at: IVec3) -> usize {
    ((at.y & 15) << 8 | (at.z & 15) << 4 | at.x & 15) as usize
}

/// The position of a cell index in its sub-chunk, or in its column for the
/// heights above 15 that a [`super::writes::LightLog`] stores.
fn cell_offset(cell: u32) -> IVec3 {
    let cell = cell as i32;
    IVec3::new(cell & 15, cell >> 8, cell >> 4 & 15)
}

/// The 3 x 3 columns around the one a flood starts in. Light from the middle
/// column never leaves them, since it falls by one a block.
///
/// Positions count from the lowest corner of the window.
struct Window<'a> {
    chunks: [Option<&'a Chunk>; 9],
    /// `None` where no light is stored or it is not that of the loaded chunk.
    columns: [Option<&'a mut Column>; 9],
    work: &'a mut Work,
}

/// A cell of a lit sub-chunk.
#[derive(Clone, Copy)]
struct Place {
    slot: usize,
    section: usize,
    cell: usize,
}

impl<'a> Window<'a> {
    /// The slot of the middle column.
    const MIDDLE: usize = 4;
    /// The lowest corner of the middle column.
    const MIDDLE_CORNER: IVec3 = IVec3::new(SIDE, 0, SIDE);

    fn open(
        columns: &'a mut HashMap<ColumnKey, Column>,
        work: &'a mut Work,
        chunks: &'a impl LoadedChunks,
        middle: ColumnKey,
    ) -> Self {
        let keys: [ColumnKey; 9] = std::array::from_fn(|slot| {
            let slot = slot as i32;
            (middle.0 - 1 + slot / 3, middle.1 - 1 + slot % 3)
        });
        let chunks = keys.map(|key| chunks.chunk(key));
        let mut columns = columns.get_disjoint_mut(keys.each_ref());
        for (column, chunk) in columns.iter_mut().zip(chunks) {
            let current = matches!(
                (&*column, chunk),
                (Some(column), Some(chunk)) if chunk.light_log().continues(column.followed)
            );
            // Floods pass it by, so it cannot be followed any more, not even if
            // its chunk comes back: the next read near it lights it again.
            if !current && let Some(column) = column.take() {
                column.followed = LogMark::default();
            }
        }
        Self {
            chunks,
            columns,
            work,
        }
    }

    /// The place of a position, if its sub-chunk is lit.
    #[inline]
    fn find(&self, at: IVec3) -> Option<Place> {
        let inside = |along: i32, len: i32| (0..len).contains(&along);
        if !inside(at.x, 3 * SIDE) || !inside(at.z, 3 * SIDE) || !inside(at.y, HEIGHT) {
            return None;
        }
        let slot = ((at.x >> 4) * 3 + (at.z >> 4)) as usize;
        let section = (at.y >> 4) as usize;
        let lit = self.columns[slot].as_ref()?.lit >> section & 1 == 1;
        lit.then(|| Place {
            slot,
            section,
            cell: cell_index(at),
        })
    }

    #[inline]
    fn level(&self, place: Place) -> u8 {
        self.columns[place.slot]
            .as_ref()
            .map_or(0, |column| column.level(place.section, place.cell))
    }

    fn set_level(&mut self, place: Place, level: u8) {
        if let Some(column) = &mut self.columns[place.slot] {
            column.set_level(place.section, place.cell, level);
        }
    }

    #[inline]
    fn block(&self, place: Place) -> BlockLight {
        let local = cell_offset(place.cell as u32).as_u8vec3();
        self.chunks[place.slot].map_or_else(BlockLight::default, |chunk| {
            chunk
                .sub_chunk(place.section)
                .light(local.x, local.y, local.z)
        })
    }

    /// Follow what the middle chunk logged since it was last followed.
    fn follow_writes(&mut self) {
        let (Some(chunk), Some(column)) =
            (self.chunks[Self::MIDDLE], &mut self.columns[Self::MIDDLE])
        else {
            return;
        };
        let log = chunk.light_log();
        let Some(written) = log.since(column.followed) else {
            return;
        };
        column.followed = log.mark();
        let mut written = written.to_vec();
        written.sort_unstable();
        written.dedup();
        for cell in written {
            let at = Self::MIDDLE_CORNER + cell_offset(cell);
            // A sub-chunk not lit yet reads its blocks when it is.
            if let Some(place) = self.find(at) {
                self.put_out(at, place);
                self.work.relit.push(at);
            }
        }
        self.unlight();
        self.relight();
    }

    /// Light the sub-chunks `sections` of the middle column, which hold no
    /// light yet: their emitters, and the light around them.
    fn light(&mut self, sections: u32) {
        let (Some(chunk), Some(column)) =
            (self.chunks[Self::MIDDLE], &mut self.columns[Self::MIDDLE])
        else {
            return;
        };
        column.lit |= sections;
        for section in (0..SECTIONS).filter(|section| sections >> section & 1 == 1) {
            let corner = Self::MIDDLE_CORNER + IVec3::Y * (section as i32 * SIDE);
            let blocks = chunk.sub_chunk(section);
            if blocks.may_emit_light() {
                self.work.visited += BLOCKS_PER_SUBCHUNK as u64;
                for cell in 0..BLOCKS_PER_SUBCHUNK {
                    let offset = cell_offset(cell as u32);
                    let local = offset.as_u8vec3();
                    let emission = blocks.light(local.x, local.y, local.z).emission;
                    if emission > 0 {
                        let place = Place {
                            slot: Self::MIDDLE,
                            section,
                            cell,
                        };
                        self.raise(corner + offset, place, emission);
                    }
                }
            }
            for face in FACES {
                self.take_light_across(corner, face);
            }
        }
        self.relight();
    }

    /// Queue the cells on the `face` side of the sub-chunk at `corner` that
    /// light enters from the sub-chunk beyond it.
    fn take_light_across(&mut self, corner: IVec3, face: IVec3) {
        let beyond = self.find(corner + face * SIDE);
        let holds_light = beyond.is_some_and(|place| {
            self.columns[place.slot]
                .as_ref()
                .is_some_and(|column| column.levels[place.section].is_some())
        });
        if !holds_light {
            return;
        }
        self.work.visited += FACE_CELLS;
        for at in side_cells(face).map(|offset| corner + offset) {
            if self
                .find(at + face)
                .is_some_and(|place| self.level(place) > MIN_LOSS)
            {
                self.work.relit.push(at);
            }
        }
    }

    /// Put out the light that entered this window's columns from `column`,
    /// which was taken out of its middle.
    fn withdraw(&mut self, column: &Column) {
        for (section, levels) in column.levels.iter().enumerate() {
            if levels.is_none() {
                continue;
            }
            let corner = Self::MIDDLE_CORNER + IVec3::Y * (section as i32 * SIDE);
            for face in FACES.into_iter().filter(|face| face.y == 0) {
                self.work.visited += FACE_CELLS;
                for offset in side_cells(face) {
                    let gone = column.level(section, cell_index(offset));
                    let at = corner + offset + face;
                    if let Some(place) = self.find(at)
                        && self.level(place) < gone
                    {
                        self.put_out(at, place);
                    }
                }
            }
        }
        self.unlight();
        self.relight();
    }

    /// Put out one cell and queue the cells it lit.
    fn put_out(&mut self, at: IVec3, place: Place) {
        let level = self.level(place);
        if level > 0 {
            self.set_level(place, 0);
            self.work.out[usize::from(level)].push(at);
        }
    }

    /// Put out everything the queued cells may have lit.
    fn unlight(&mut self) {
        for level in (1..=MAX_LIGHT).rev() {
            while let Some(at) = self.work.out[usize::from(level)].pop() {
                self.work.visited += 1;
                let mut beside_light = false;
                for face in FACES {
                    let next = at + face;
                    let Some(place) = self.find(next) else {
                        continue;
                    };
                    if self.level(place) < level {
                        self.put_out(next, place);
                    } else {
                        beside_light = true;
                    }
                }
                let emits = || {
                    self.find(at)
                        .is_some_and(|place| self.block(place).emission > 0)
                };
                if beside_light || emits() {
                    self.work.relit.push(at);
                }
            }
        }
    }

    /// Give the queued cells the light they get now, then spread it.
    fn relight(&mut self) {
        while let Some(at) = self.work.relit.pop() {
            let Some(place) = self.find(at) else {
                continue;
            };
            self.work.visited += 1;
            let block = self.block(place);
            let around = FACES
                .into_iter()
                .filter_map(|face| Some(self.level(self.find(at + face)?)))
                .max()
                .unwrap_or(0);
            let entering = around.saturating_sub(block.dampening.max(MIN_LOSS));
            self.raise(at, place, block.emission.max(entering));
        }
        for level in (MIN_LOSS + 1..=MAX_LIGHT).rev() {
            while let Some(at) = self.work.spread[usize::from(level)].pop() {
                // Raised again since it was queued: it spread already.
                let Some(from) = self.find(at).filter(|&place| self.level(place) == level) else {
                    continue;
                };
                debug_assert!(self.level(from) > MIN_LOSS);
                self.work.visited += 1;
                for face in FACES {
                    let next = at + face;
                    let Some(place) = self.find(next) else {
                        continue;
                    };
                    // Nothing to gain even through air: skip the block.
                    if self.level(place) + MIN_LOSS >= level {
                        continue;
                    }
                    let loss = self.block(place).dampening.max(MIN_LOSS);
                    self.raise(next, place, level.saturating_sub(loss));
                }
            }
        }
    }

    /// Raise a cell to `level`, if that is brighter, and queue it to spread.
    fn raise(&mut self, at: IVec3, place: Place, level: u8) {
        if level > self.level(place) {
            self.set_level(place, level);
            if level > MIN_LOSS {
                self.work.spread[usize::from(level)].push(at);
            }
        }
    }
}

/// The cells of a sub-chunk on its `face` side, counted from its lowest
/// corner.
fn side_cells(face: IVec3) -> impl Iterator<Item = IVec3> {
    // Every offset along the two other axes, moved to the far side for a
    // face that points up its axis.
    let (u, v) = match (face.x != 0, face.y != 0) {
        (true, _) => (IVec3::Y, IVec3::Z),
        (_, true) => (IVec3::X, IVec3::Z),
        _ => (IVec3::X, IVec3::Y),
    };
    let side = face.max(IVec3::ZERO) * (SIDE - 1);
    (0..SIDE).flat_map(move |i| (0..SIDE).map(move |j| side + u * i + v * j))
}
