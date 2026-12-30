//! Line of sight: whether a mob's eye sees a point (the check behind every
//! hit, `must_see` targets and item pickup).
//!
//! A block stops a line where the line meets its collision boxes, but no
//! higher than its own cell: BDS 1.26.51's spider hits over a single fence on
//! a line 1.2 to 1.4 up, below the 1.5 blocks that stop a body
//! (`testdata/bds-1.26.51-melee-sight.json`). An explosion keeps the whole
//! collision boxes (`server::game::explosion`), which nobody compared.

use glam::{DVec3, IVec3};

use crate::entity::systems::physics::{BlockSource, collect_block_boxes};
use crate::registry::collision::{Aabb, block_collision_aabbs, collision_reach, collision_state};

/// What a segment meets first along its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    /// No block in the way.
    Clear,
    /// The block at this position.
    Block(IVec3),
    /// An unloaded block, which blocks sight.
    Unloaded,
}

/// Whether no block stands in the segment `from`–`to`.
pub fn can_see(blocks: &impl BlockSource, from: DVec3, to: DVec3) -> bool {
    first_hit(blocks, from, to) == Sight::Clear
}

/// The first block the segment `from`–`to` meets: blocks are visited along
/// the segment (voxel traversal) and each block's boxes, cut off at the top
/// of its cell, are tested against it.
pub fn first_hit(blocks: &impl BlockSource, from: DVec3, to: DVec3) -> Sight {
    let delta = to - from;
    let registry = blocks.registry();
    let mut hit = Sight::Unloaded;
    let clear = segment_clear(from, to, |cell| {
        let Some(state) = blocks.block_at(cell) else {
            hit = Sight::Unloaded;
            return true;
        };
        if registry.get_by_runtime_id(state).is_none() {
            return false;
        }
        hit = Sight::Block(cell);
        let state = collision_state(registry, cell, state, |at| blocks.block_at(at));
        block_collision_aabbs(state).any(|mut part| {
            part.max.y = part.max.y.min(1.0);
            segment_hits(from, delta, &part.offset(cell.as_dvec3()))
        })
    });
    if clear { Sight::Clear } else { hit }
}

/// Possible blockers at, below and above a sight cell, before resolving connections.
#[derive(Clone, Copy)]
pub(crate) enum CellShapes {
    Column([Option<u32>; 3]),
    Neighbours,
}

impl CellShapes {
    /// Whether even the largest connected shape misses this cell.
    pub(crate) fn empty(self) -> bool {
        matches!(self, Self::Column([None, None, None]))
    }

    /// Resolve neighbours only when a ray actually reaches a possible blocker.
    pub(crate) fn append(self, blocks: &impl BlockSource, cell: IVec3, out: &mut Vec<Aabb>) {
        let min = cell.as_dvec3();
        let area = Aabb::new(min, min + DVec3::ONE);
        let Self::Column(states) = self else {
            return collect_block_boxes(blocks, area, out);
        };
        for (pos, state) in [
            cell,
            cell.saturating_sub(IVec3::Y),
            cell.saturating_add(IVec3::Y),
        ]
        .into_iter()
        .zip(states)
        {
            let Some(state) = state else { continue };
            let state = collision_state(blocks.registry(), pos, state, |p| blocks.block_at(p));
            out.extend(
                block_collision_aabbs(state)
                    .map(|part| part.offset(pos.as_dvec3()))
                    .filter(|part| part.intersects(&area)),
            );
        }
    }
}

/// Vanilla fences rise above their cells and pitcher crops dip below. Packs may reach farther.
pub(crate) fn cell_boxes(blocks: &impl BlockSource, cell: IVec3) -> Option<CellShapes> {
    let state = blocks.block_at(cell)?;
    let registry = blocks.registry();
    if registry.collision_overhangs {
        return Some(CellShapes::Neighbours);
    }
    Some(CellShapes::Column([
        collision_reach(registry, state)
            .has_collision_box
            .then_some(state),
        cell.checked_sub(IVec3::Y)
            .and_then(|pos| blocks.block_at(pos))
            .filter(|&s| collision_reach(registry, s).reaches_above_cell),
        cell.checked_add(IVec3::Y)
            .and_then(|pos| blocks.block_at(pos))
            .filter(|&s| collision_reach(registry, s).reaches_below_cell),
    ]))
}

/// Whether `blocked` holds for none of the cells the segment `from`–`to`
/// passes, asked in order from `from`.
pub(crate) fn segment_clear(
    from: DVec3,
    to: DVec3,
    mut blocked: impl FnMut(IVec3) -> bool,
) -> bool {
    let delta = to - from;
    let length = delta.length();
    if !length.is_finite() {
        return false;
    }
    let mut cell = from.floor().as_ivec3();
    let end = to.floor().as_ivec3();
    let step = IVec3::new(
        delta.x.signum() as i32,
        delta.y.signum() as i32,
        delta.z.signum() as i32,
    );
    // Segment parameter at which the ray crosses the next cell boundary on
    // each axis, and the parameter width of one cell.
    let boundary = |origin: f64, cell: i32, dir: f64| {
        if dir > 0.0 {
            (f64::from(cell + 1) - origin) / dir
        } else if dir < 0.0 {
            (f64::from(cell) - origin) / dir
        } else {
            f64::INFINITY
        }
    };
    let mut next = DVec3::new(
        boundary(from.x, cell.x, delta.x),
        boundary(from.y, cell.y, delta.y),
        boundary(from.z, cell.z, delta.z),
    );
    let width = DVec3::new(
        (1.0 / delta.x).abs(),
        (1.0 / delta.y).abs(),
        (1.0 / delta.z).abs(),
    );
    loop {
        if blocked(cell) {
            return false;
        }
        if cell == end {
            return true;
        }
        if next.x <= next.y && next.x <= next.z {
            if next.x > 1.0 {
                return true;
            }
            cell.x += step.x;
            next.x += width.x;
        } else if next.y <= next.z {
            if next.y > 1.0 {
                return true;
            }
            cell.y += step.y;
            next.y += width.y;
        } else {
            if next.z > 1.0 {
                return true;
            }
            cell.z += step.z;
            next.z += width.z;
        }
    }
}

/// Whether `from + t·delta`, `t ∈ [0, 1]`, enters `aabb` (slab test).
pub(crate) fn segment_hits(from: DVec3, delta: DVec3, aabb: &Aabb) -> bool {
    let mut enter = 0.0f64;
    let mut exit = 1.0f64;
    for axis in 0..3 {
        let (origin, dir, min, max) = (from[axis], delta[axis], aabb.min[axis], aabb.max[axis]);
        if dir.abs() < 1.0e-12 {
            if origin <= min || origin >= max {
                return false;
            }
            continue;
        }
        let (a, b) = ((min - origin) / dir, (max - origin) / dir);
        let (near, far) = if a < b { (a, b) } else { (b, a) };
        enter = enter.max(near);
        exit = exit.min(far);
        if enter >= exit {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::BlockRegistry;

    struct Wall;

    impl BlockSource for Wall {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            let registry = BlockRegistry::vanilla();
            // Ground below y = 64 and a wall at x = 5.
            let name = if pos.y < 64 || pos.x == 5 {
                "minecraft:stone"
            } else {
                "minecraft:air"
            };
            Some(registry.get_by_name(name).unwrap().default_state_id)
        }

        fn registry(&self) -> &BlockRegistry {
            BlockRegistry::vanilla()
        }
    }

    #[test]
    fn a_wall_blocks_sight_and_open_air_does_not() {
        let eye = DVec3::new(0.5, 65.5, 0.5);
        assert!(!can_see(&Wall, eye, DVec3::new(9.5, 65.5, 0.5)));
        assert!(can_see(&Wall, eye, DVec3::new(4.5, 65.5, 3.5)));
        assert!(can_see(&Wall, eye, DVec3::new(0.5, 65.5, -8.5)));
        // Grazing the floor top from above does not count as a hit.
        assert!(can_see(&Wall, eye, DVec3::new(-3.5, 64.0, 0.5)));
    }
}
