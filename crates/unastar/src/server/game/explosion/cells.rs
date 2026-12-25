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
pub(super) struct CellCache<T> {
    min: IVec3,
    side: i32,
    cells: Vec<Option<T>>,
}

impl<T: Copy> CellCache<T> {
    /// The cells up to `radius` from `centre` (at most [`MOST_RADIUS`]).
    pub(super) fn around(centre: DVec3, radius: f64) -> Self {
        let radius = (radius.ceil() as i32).clamp(0, MOST_RADIUS);
        let side = 2 * radius + 1;
        Self {
            min: centre.floor().as_ivec3() - IVec3::splat(radius),
            side,
            cells: vec![None; (side * side * side) as usize],
        }
    }

    fn index(&self, cell: IVec3) -> Option<usize> {
        let at = cell - self.min;
        (at.min_element() >= 0 && at.max_element() < self.side)
            .then(|| ((at.y * self.side + at.z) * self.side + at.x) as usize)
    }

    /// The value of `cell`, from `read` the first time.
    pub(super) fn get_or_read(&mut self, cell: IVec3, read: impl FnOnce() -> T) -> T {
        match self.index(cell) {
            Some(index) => *self.cells[index].get_or_insert_with(read),
            None => read(),
        }
    }
}

/// The boxes of one cell: a range of [`Sight::boxes`].
#[derive(Clone, Copy)]
enum CellBoxes {
    /// Not loaded: blocks every line.
    Unloaded,
    Loaded {
        first: usize,
        end: usize,
    },
}

/// The lines of sight of one explosion.
pub(crate) struct Sight<'a, B> {
    blocks: &'a B,
    cells: CellCache<CellBoxes>,
    boxes: Vec<Aabb>,
}

impl<'a, B: BlockSource> Sight<'a, B> {
    /// Lines between `centre` and the bodies of actors up to `reach` away.
    pub(crate) fn around(blocks: &'a B, centre: DVec3, reach: f64) -> Self {
        Self {
            blocks,
            cells: CellCache::around(centre, reach + BODY),
            boxes: Vec::new(),
        }
    }

    /// Whether the segment `from`–`to` passes no block collision box. Unlike
    /// a mob's sight ([`can_see`](crate::entity::mob::ai::sensing::can_see))
    /// it stops at a fence's whole box, 1.5 blocks tall.
    pub(crate) fn clear(&mut self, from: DVec3, to: DVec3) -> bool {
        let delta = to - from;
        segment_clear(from, to, |cell| self.blocks_line(cell, from, delta))
    }

    fn blocks_line(&mut self, cell: IVec3, from: DVec3, delta: DVec3) -> bool {
        let Self {
            blocks,
            cells,
            boxes,
        } = self;
        let kept = cells.index(cell).is_some();
        let found = cells.get_or_read(cell, || {
            let first = boxes.len();
            if cell_boxes(*blocks, cell, boxes) {
                CellBoxes::Loaded {
                    first,
                    end: boxes.len(),
                }
            } else {
                CellBoxes::Unloaded
            }
        });
        let CellBoxes::Loaded { first, end } = found else {
            return true;
        };
        let hit = boxes[first..end]
            .iter()
            .any(|aabb| segment_hits(from, delta, aabb));
        if !kept {
            boxes.truncate(first);
        }
        hit
    }
}
