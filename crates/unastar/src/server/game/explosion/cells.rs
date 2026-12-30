//! Block reads shared by the rays and sight lines of nearby explosions.
//!
//! Each blast's 1352 rays and the lines of sight to actors in reach cross the
//! same few hundred cells thousands of times; in a chain of TNT every primed
//! TNT is a target of every explosion too.

use bevy_ecs::world::World;
use glam::{DVec3, IVec3};

use crate::entity::mob::ai::sensing::{CellShapes, cell_boxes, segment_clear, segment_hits};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::world_chunk;
use crate::registry::collision::Aabb;
use crate::world::chunk::{ChunkRevision, SUBCHUNK_SIZE};
use crate::world::ecs::world_to_chunk_coords;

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
    revisions: Vec<((i32, i32), Option<ChunkRevision>)>,
}

impl<T: Copy + Default> CellCache<T> {
    /// Old values stay in place until the first visit of the new blast.
    pub(super) fn reset(&mut self, centre: DVec3, radius: f64) {
        let radius = (radius.ceil() as i32).clamp(0, MOST_RADIUS);
        self.revisions.clear();
        self.side = 2 * radius + 1;
        self.min = centre
            .floor()
            .as_ivec3()
            .saturating_sub(IVec3::splat(radius));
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

    /// Reuse the cube only while its columns and all connected neighbours are unchanged.
    pub(super) fn reuse(&mut self, world: &World, centre: DVec3, radius: f64) -> bool {
        let revision =
            |column| world_chunk(world, origin(column)).map(|chunk| chunk.inner.revision());
        let extent = IVec3::splat((radius.ceil() as i32).clamp(0, MOST_RADIUS));
        let at = centre.floor().as_ivec3();
        if !self.revisions.is_empty()
            && self.index(at.saturating_sub(extent)).is_some()
            && self.index(at.saturating_add(extent)).is_some()
            && self
                .revisions
                .iter()
                .all(|&(column, old)| revision(column) == old)
        {
            return true;
        }
        self.reset(centre, f64::from(MOST_RADIUS));
        // The full physics scan includes the positive neighbour and its connections.
        let extra = world
            .get_resource::<crate::server::game::types::BlockRegistryResource>()
            .is_some_and(|registry| registry.0.collision_overhangs);
        let max = self
            .min
            .saturating_add(IVec3::splat(self.side + i32::from(extra)));
        for column in columns(self.min.saturating_sub(IVec3::ONE), max) {
            self.revisions.push((column, revision(column)));
        }
        false
    }

    fn index(&self, cell: IVec3) -> Option<usize> {
        let at = cell.checked_sub(self.min)?;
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

#[derive(Clone, Copy, Default)]
enum CellBoxes {
    #[default]
    Unloaded,
    Pending(CellShapes),
    Resolved {
        first: usize,
        end: usize,
    },
}

impl CellBoxes {
    /// Keep connected geometry lazy during an empty-space check.
    fn read(blocks: &impl BlockSource, cell: IVec3) -> Self {
        #[cfg(test)]
        COLD_CELLS.set(COLD_CELLS.get() + 1);
        match cell_boxes(blocks, cell) {
            None => Self::Unloaded,
            Some(parts) if parts.empty() => Self::Resolved { first: 0, end: 0 },
            Some(parts) => Self::Pending(parts),
        }
    }
}

/// Columns intersecting the closed horizontal interval.
fn columns(min: IVec3, max: IVec3) -> impl Iterator<Item = (i32, i32)> {
    let (west, north) = world_to_chunk_coords(min.x, min.z);
    let (east, south) = world_to_chunk_coords(max.x, max.z);
    (west..=east).flat_map(move |x| (north..=south).map(move |z| (x, z)))
}

/// One block in the column, at any height.
fn origin((x, z): (i32, i32)) -> IVec3 {
    IVec3::new(x, 0, z) * SUBCHUNK_SIZE as i32
}

#[derive(Default)]
pub(super) struct SightScratch {
    cells: CellCache<CellBoxes>,
    boxes: Vec<Aabb>,
    loaded: Vec<((i32, i32), bool)>,
}

/// The lines of sight of one explosion.
pub(crate) struct Sight<'a, B> {
    blocks: &'a B,
    pub(super) scratch: SightScratch,
}

impl<'a> Sight<'a, World> {
    /// A neighbouring column can change a fence arm without touching the fence.
    pub(super) fn reuse(
        blocks: &'a World,
        centre: DVec3,
        reach: f64,
        mut scratch: SightScratch,
    ) -> Self {
        if !scratch.cells.reuse(blocks, centre, reach + BODY) {
            scratch.boxes.clear();
            scratch.loaded.clear();
            scratch.loaded.extend(
                scratch
                    .cells
                    .revisions
                    .iter()
                    .map(|&(column, current)| (column, current.is_some())),
            );
        }
        Self { blocks, scratch }
    }
}

impl<'a, B: BlockSource> Sight<'a, B> {
    /// Lines between `centre` and the bodies of actors up to `reach` away.
    pub(crate) fn around(blocks: &'a B, centre: DVec3, reach: f64) -> Self {
        let mut scratch = SightScratch::default();
        scratch.cells.reset(centre, reach + BODY);
        Self { blocks, scratch }
    }

    /// A tie at the endpoint can step one cell too far. Only loading matters there.
    pub(super) fn open(&mut self, min: IVec3, max: IVec3) -> bool {
        let SightScratch { cells, loaded, .. } = &mut self.scratch;
        if cells.index(min).is_none() || cells.index(max).is_none() {
            return false;
        }
        for column in columns(
            min.saturating_sub(IVec3::ONE),
            max.saturating_add(IVec3::ONE),
        ) {
            let present = loaded
                .iter()
                .find(|(key, _)| *key == column)
                .map(|&(_, present)| present)
                .unwrap_or_else(|| {
                    let present = self.blocks.block_at(origin(column)).is_some();
                    loaded.push((column, present));
                    present
                });
            if !present {
                return false;
            }
        }
        if self.blocks.registry().collision_overhangs {
            return false;
        }
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    let at = IVec3::new(x, y, z);
                    if !matches!(cells.entry(at, || CellBoxes::read(self.blocks, at)),
                        Some(CellBoxes::Resolved { first, end }) if first == end)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Unlike mob sight, a blast meets a fence's full height.
    pub(crate) fn clear(&mut self, from: DVec3, to: DVec3) -> bool {
        #[cfg(test)]
        SIGHT_RAYS.set(SIGHT_RAYS.get() + 1);
        let delta = to - from;
        segment_clear(from, to, |cell| self.blocks_line(cell, from, delta))
    }

    /// Materialize boxes once per cell. Out-of-cache results live for one test only.
    fn blocks_line(&mut self, cell: IVec3, from: DVec3, delta: DVec3) -> bool {
        let SightScratch { cells, boxes, .. } = &mut self.scratch;
        let read = || CellBoxes::read(self.blocks, cell);
        let cached = cells.entry(cell, read);
        let restore = cached.is_none().then_some(boxes.len());
        let mut local;
        let entry = match cached {
            Some(value) => value,
            None => {
                local = read();
                &mut local
            }
        };
        if let CellBoxes::Pending(shapes) = *entry {
            let first = boxes.len();
            shapes.append(self.blocks, cell, boxes);
            *entry = CellBoxes::Resolved {
                first,
                end: boxes.len(),
            };
        }
        let CellBoxes::Resolved { first, end } = *entry else {
            return true;
        };
        let hit = boxes[first..end]
            .iter()
            .any(|aabb| segment_hits(from, delta, aabb));
        if let Some(len) = restore {
            boxes.truncate(len);
        }
        hit
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static COLD_CELLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static SIGHT_RAYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_coordinate_limits_never_alias() {
        let world = World::new();
        let mut cells = CellCache::<u32>::default();
        for edge in [IVec3::MIN, IVec3::MAX] {
            let centre = edge.as_dvec3();
            assert!(!cells.reuse(&world, centre, 8.0));
            assert_eq!(cells.entry(edge, || 7).copied(), Some(7));
            assert!(cells.entry(!edge, || 8).is_none());
            assert!(cells.reuse(&world, centre, 8.0));
        }
    }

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
