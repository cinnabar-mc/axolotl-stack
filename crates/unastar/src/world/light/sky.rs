//! Sky light that comes in from the side: under a roof, a tree or the mouth of
//! a cave (decision 0140).
//!
//! Straight down, sky light is the column's ([`column_light`]): full above
//! everything and less by what each block below dampens. From there it spreads
//! like block light: a cell gets the light of its brightest neighbour, less the
//! cell's own dampening and at least 1. Nothing of that is stored. A read
//! searches from its position outwards, nearest first, until no cell further
//! away can be brighter.
//!
//! What keeps this cheap:
//!
//! - A cell that sees nearly the whole sky needs no search.
//! - Of each loaded column the lowest lit height is kept ([`Floors`], 512 bytes a
//!   chunk, worked out again after a change of the chunk). They say how near the
//!   nearest light can be: in a deep cave there is none in reach, and a read
//!   ends after a few hundred comparisons.
//! - The answer for a position is kept until a chunk around it changes, for mobs
//!   that stand still and crops.

use std::collections::HashMap;

use glam::IVec3;

use super::writes::LogMark;
use super::{LoadedChunks, MAX_LIGHT};
use crate::world::chunk::{Chunk, MIN_Y, SUBCHUNK_COUNT, SUBCHUNK_SIZE};

/// The farthest a cell with full light still lights another.
const REACH: i32 = MAX_LIGHT as i32 - 1;
/// Cells on a side of the cube a search stays in.
const SIDE: i32 = 2 * REACH + 1;
const TOP: i32 = MIN_Y + SUBCHUNK_COUNT as i32 * SUBCHUNK_SIZE as i32;
/// Answers kept at most; past that all are forgotten (a safety limit).
const MAX_KNOWN: usize = 1 << 13;
const FACES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// The sky light at height `y` of a column of `chunk`, from straight above.
pub(crate) fn column_light(chunk: &Chunk, x: u8, y: i32, z: u8) -> u8 {
    let mut sky = MAX_LIGHT;
    for y in (y..i32::from(chunk.height_map().at(x, z))).rev() {
        let block = unastar_data::light::of(chunk.get_block(x, y as i16, z));
        sky = sky.saturating_sub(block.dampening);
        if sky == 0 {
            break;
        }
    }
    sky
}

/// The lowest lit height of each column of a chunk.
struct Floors {
    /// The chunk's log when they were worked out.
    read: LogMark,
    lowest: Box<[i16; 256]>,
    /// The lowest of them.
    least: i32,
}

impl Floors {
    fn of(chunk: &Chunk) -> Self {
        let mut lowest = Box::new([0; 256]);
        for (index, lowest) in lowest.iter_mut().enumerate() {
            let (x, z) = ((index & 15) as u8, (index >> 4) as u8);
            let mut sky = MAX_LIGHT;
            let height = i32::from(chunk.height_map().at(x, z));
            let dark = (MIN_Y..height).rev().find(|&y| {
                let block = unastar_data::light::of(chunk.get_block(x, y as i16, z));
                sky = sky.saturating_sub(block.dampening);
                sky == 0
            });
            *lowest = dark.map_or(MIN_Y, |y| y + 1) as i16;
        }
        let least = lowest.iter().copied().min().map_or(MIN_Y, i32::from);
        Self {
            read: chunk.light_log().mark(),
            lowest,
            least,
        }
    }
}

/// The nine chunks around the one a read is in, by [`slot`].
type Around<'a> = [Option<&'a Chunk>; 9];

/// The place of a position in the chunks around the one at `middle`; `None`
/// outside them.
fn slot(middle: (i32, i32), at: IVec3) -> Option<usize> {
    let (x, z) = ((at.x >> 4) - middle.0 + 1, (at.z >> 4) - middle.1 + 1);
    ((0..3).contains(&x) && (0..3).contains(&z)).then_some((x * 3 + z) as usize)
}

/// What sky light reads take over from one another.
#[derive(Default)]
pub(super) struct SkyLight {
    floors: HashMap<(i32, i32), Floors>,
    known: HashMap<IVec3, ([Option<LogMark>; 9], u8)>,
    /// Cells to look at, by the light lost on the way from them.
    waiting: [Vec<IVec3>; MAX_LIGHT as usize],
    seen: Vec<u64>,
    /// Cells searched since the world began.
    pub(super) visited: u64,
}

impl SkyLight {
    /// The sky light at `pos`, not darkened by the time of day; 0 where no chunk
    /// is loaded. Chunks that are not loaded give no light.
    pub fn level(&mut self, chunks: &impl LoadedChunks, pos: IVec3) -> u8 {
        let middle = (pos.x >> 4, pos.z >> 4);
        if !(MIN_Y..TOP).contains(&pos.y) {
            return if pos.y < MIN_Y { 0 } else { MAX_LIGHT };
        }
        let Some(chunk) = chunks.chunk(middle) else {
            return 0;
        };
        let own = column_light(chunk, (pos.x & 15) as u8, pos.y, (pos.z & 15) as u8);
        if own >= MAX_LIGHT - 1 || dampening(chunk, pos) >= MAX_LIGHT {
            return own;
        }
        let around: Around<'_> = std::array::from_fn(|slot| {
            let slot = slot as i32;
            chunks.chunk((middle.0 + slot / 3 - 1, middle.1 + slot % 3 - 1))
        });
        let marks = around.map(|chunk| chunk.map(|chunk| chunk.light_log().mark()));
        if let Some((read, level)) = self.known.get(&pos)
            && *read == marks
        {
            return *level;
        }
        let nearest = self.nearest_light(&around, middle, pos);
        let level = if i32::from(own) + nearest >= i32::from(MAX_LIGHT) {
            own
        } else {
            self.search(&around, middle, pos, own, nearest as u8)
        };
        if self.known.len() >= MAX_KNOWN {
            self.known.clear();
        }
        self.known.insert(pos, (marks, level));
        level
    }

    /// Forget the chunks that are not loaded.
    pub fn forget_unloaded(&mut self, chunks: &impl LoadedChunks) {
        self.floors.retain(|&key, _| chunks.chunk(key).is_some());
    }

    /// The fewest steps from `pos` to a cell its column lights; more than
    /// [`REACH`] for none in reach.
    fn nearest_light(&mut self, around: &Around<'_>, middle: (i32, i32), pos: IVec3) -> i32 {
        for (slot, chunk) in around.iter().enumerate() {
            let Some(chunk) = chunk else {
                continue;
            };
            let slot = slot as i32;
            let key = (middle.0 + slot / 3 - 1, middle.1 + slot % 3 - 1);
            let mark = chunk.light_log().mark();
            if self
                .floors
                .get(&key)
                .is_none_or(|floors| floors.read != mark)
            {
                self.floors.insert(key, Floors::of(chunk));
            }
        }
        let floors: [Option<&Floors>; 9] = std::array::from_fn(|slot| {
            let at = slot as i32;
            around[slot]?;
            self.floors
                .get(&(middle.0 + at / 3 - 1, middle.1 + at % 3 - 1))
        });
        let none = REACH + 1;
        if floors
            .iter()
            .flatten()
            .all(|floors| floors.least - pos.y > REACH)
        {
            return none;
        }
        let mut nearest = none;
        for x in -REACH..=REACH {
            let left = REACH - x.abs();
            for z in -left..=left {
                let at = pos + IVec3::new(x, 0, z);
                let Some(floors) = slot(middle, at).and_then(|slot| floors[slot]) else {
                    continue;
                };
                let lowest = floors.lowest[((at.z & 15) << 4 | at.x & 15) as usize];
                let up = (i32::from(lowest) - pos.y).max(0);
                nearest = nearest.min(x.abs() + z.abs() + up);
            }
        }
        nearest
    }

    /// The best light that reaches `pos`, which has `own` from above; none comes
    /// from nearer than `nearest` steps.
    fn search(
        &mut self,
        around: &Around<'_>,
        middle: (i32, i32),
        pos: IVec3,
        own: u8,
        nearest: u8,
    ) -> u8 {
        let mut best = own;
        self.seen.clear();
        self.seen.resize((SIDE * SIDE * SIDE) as usize / 64 + 1, 0);
        for waiting in &mut self.waiting {
            waiting.clear();
        }
        self.waiting[0].push(pos);
        for spent in 0..MAX_LIGHT {
            // No cell from here on gives more.
            if best >= MAX_LIGHT - spent.max(nearest) {
                break;
            }
            while let Some(at) = self.waiting[usize::from(spent)].pop() {
                let from = at - pos + IVec3::splat(REACH);
                let index = ((from.y * SIDE + from.z) * SIDE + from.x) as usize;
                let (word, bit) = (index / 64, 1 << (index % 64));
                if self.seen[word] & bit != 0 {
                    continue;
                }
                self.seen[word] |= bit;
                self.visited += 1;
                let Some(chunk) = slot(middle, at).and_then(|slot| around[slot]) else {
                    continue;
                };
                let light = column_light(chunk, (at.x & 15) as u8, at.y, (at.z & 15) as u8);
                best = best.max(light.saturating_sub(spent));
                let next = spent + dampening(chunk, at).max(1);
                if next >= MAX_LIGHT {
                    continue;
                }
                let beside = FACES.map(|face| at + face);
                self.waiting[usize::from(next)]
                    .extend(beside.into_iter().filter(|at| (MIN_Y..TOP).contains(&at.y)));
            }
        }
        best
    }
}

/// What light entering the cell at `pos` of `chunk` loses to its blocks.
fn dampening(chunk: &Chunk, pos: IVec3) -> u8 {
    let height = pos.y - MIN_Y;
    chunk
        .sub_chunk((height >> 4) as usize)
        .light((pos.x & 15) as u8, (height & 15) as u8, (pos.z & 15) as u8)
        .dampening
}
