//! What one explosion reads of the blocks around it, each cell once.
//!
//! Its 1352 rays, and the lines of sight to every actor in reach, cross the
//! same few hundred cells thousands of times; in a chain of TNT every primed
//! TNT is a target of every explosion too.

use glam::{DVec3, IVec3};

use crate::entity::mob::ai::sensing::{cell_boxes, segment_clear, segment_hits};
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;

/// Cells farther than this from the centre are read each time they are
/// asked for: a bound on the memory of an explosion of any power (a TNT's
/// actors are within 8 blocks, a charged creeper's within 12).
const MOST_RADIUS: i32 = 16;
/// How far past an explosion's reach the bodies of the actors in reach are
/// kept too.
const BODY: f64 = 2.0;

/// A value per cell of the cube around an explosion, worked out when first
/// asked for.
#[derive(Default)]
pub(super) struct CellCache<T> {
    min: IVec3,
    side: i32,
    generation: u32,
    cells: Vec<(u32, T)>,
}

impl<T: Copy + Default> CellCache<T> {
    /// Old values stay in place until the first visit of the new blast.
    pub(super) fn reset(&mut self, centre: DVec3, radius: f64) {
        let radius = (radius.ceil() as i32).clamp(0, MOST_RADIUS);
        self.side = 2 * radius + 1;
        self.min = centre.floor().as_ivec3() - IVec3::splat(radius);
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.cells.clear();
            self.generation = 1;
        }
        let count = self.side.pow(3) as usize;
        if count > self.cells.len() {
            self.cells.resize(count, (0, T::default()));
        }
    }

    fn index(&self, cell: IVec3) -> Option<usize> {
        let at = cell - self.min;
        (at.min_element() >= 0 && at.max_element() < self.side)
            .then(|| ((at.y * self.side + at.z) * self.side + at.x) as usize)
    }

    /// Out-of-cube reads use the caller's temporary value and are never retained.
    pub(super) fn entry(&mut self, cell: IVec3, read: impl FnOnce() -> T) -> Option<&mut T> {
        let index = self.index(cell)?;
        let (stamp, value) = &mut self.cells[index];
        if *stamp != self.generation {
            *stamp = self.generation;
            *value = read();
        }
        Some(value)
    }
}

/// The boxes of one cell: a range of [`Sight::boxes`].
#[derive(Clone, Copy, Default)]
enum CellBoxes {
    /// Not loaded: blocks every line.
    #[default]
    Unloaded,
    Loaded {
        first: usize,
        end: usize,
    },
}

#[derive(Default)]
pub(super) struct SightScratch {
    cells: CellCache<CellBoxes>,
    boxes: Vec<Aabb>,
}

/// The lines of sight of one explosion.
pub(crate) struct Sight<'a, B> {
    blocks: &'a B,
    pub(super) scratch: SightScratch,
}

impl<'a, B: BlockSource> Sight<'a, B> {
    /// Lines between `centre` and the bodies of actors up to `reach` away.
    pub(crate) fn around(blocks: &'a B, centre: DVec3, reach: f64) -> Self {
        Self::reuse(blocks, centre, reach, SightScratch::default())
    }

    /// Start fresh even when two explosions share a centre.
    pub(super) fn reuse(
        blocks: &'a B,
        centre: DVec3,
        reach: f64,
        mut scratch: SightScratch,
    ) -> Self {
        scratch.cells.reset(centre, reach + BODY);
        scratch.boxes.clear();
        Self { blocks, scratch }
    }

    /// Whether the segment `from`–`to` passes no block collision box. Unlike
    /// a mob's sight ([`can_see`](crate::entity::mob::ai::sensing::can_see))
    /// it stops at a fence's whole box, 1.5 blocks tall.
    pub(crate) fn clear(&mut self, from: DVec3, to: DVec3) -> bool {
        let delta = to - from;
        segment_clear(from, to, |cell| self.blocks_line(cell, from, delta))
    }

    fn blocks_line(&mut self, cell: IVec3, from: DVec3, delta: DVec3) -> bool {
        let SightScratch { cells, boxes } = &mut self.scratch;
        let mut read = || {
            let first = boxes.len();
            if cell_boxes(self.blocks, cell, boxes) {
                CellBoxes::Loaded {
                    first,
                    end: boxes.len(),
                }
            } else {
                CellBoxes::Unloaded
            }
        };
        let cached = cells.entry(cell, &mut read).copied();
        let found = cached.unwrap_or_else(read);
        let CellBoxes::Loaded { first, end } = found else {
            return true;
        };
        let hit = boxes[first..end]
            .iter()
            .any(|aabb| segment_hits(from, delta, aabb));
        if cached.is_none() {
            boxes.truncate(first);
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_cells_survive_resize_and_forget_old_generations() {
        let mut cells = CellCache::<u32>::default();
        cells.reset(DVec3::ZERO, 10.0);
        let storage = cells.cells.as_ptr();
        assert_eq!(cells.entry(IVec3::ZERO, || 7).copied(), Some(7));
        assert_eq!(
            cells.entry(IVec3::ZERO, || panic!("double read")).copied(),
            Some(7)
        );
        cells.reset(DVec3::ZERO, 10.0);
        assert_eq!(cells.entry(IVec3::ZERO, || 8).copied(), Some(8));
        cells.reset(DVec3::ZERO, 1.0);
        assert!(cells.entry(IVec3::splat(2), || 0).is_none());
        cells.generation = u32::MAX;
        cells.reset(DVec3::ZERO, 10.0);
        assert_eq!(cells.entry(IVec3::ZERO, || 9).copied(), Some(9));
        assert_eq!(cells.cells.as_ptr(), storage);
    }
}
