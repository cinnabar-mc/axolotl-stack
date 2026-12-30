//! The parts of circuits by chunk, and the chunks the next update looks at.
//!
//! An update of a circuit that nothing happened to decides nothing, so it is left out: an
//! update works through the chunks something stirred in and those their circuits reach.
//! What acts without a change around it (a repeater that waits, a piston that is stuck)
//! stirs its chunk itself.

use glam::IVec3;
use rustc_hash::{FxHashMap, FxHashSet};

use super::kinds::Kind;
use crate::server::game::chunk_work::{Column, column_of};

/// Along each axis no part reads a block, or another part, that is further off.
const REACH: i32 = 3;

/// The chunks around one: the opposite of the `n`th is the `7 - n`th.
const AROUND: [Column; 8] = [
    (-1, -1),
    (-1, 0),
    (-1, 1),
    (0, -1),
    (0, 1),
    (1, -1),
    (1, 0),
    (1, 1),
];

/// The chunks with a part that may read the block at `pos`.
pub(super) fn readers(pos: IVec3) -> impl Iterator<Item = Column> {
    let chunks = |at: i32| (at - REACH) >> 4..=(at + REACH) >> 4;
    chunks(pos.x).flat_map(move |x| chunks(pos.z).map(move |z| (x, z)))
}

/// `chunk` and those around it: whose parts may read a block of it.
pub(super) fn around((x, z): Column) -> impl Iterator<Item = Column> {
    std::iter::once((x, z)).chain(AROUND.map(|(dx, dz)| (x + dx, z + dz)))
}

/// The chunks of [`AROUND`], by number, within reach of the part at `pos`.
fn borders(pos: IVec3) -> impl Iterator<Item = usize> {
    let near = |step: i32, at: i32| match step {
        -1 => at & 15 < REACH,
        1 => at & 15 > 15 - REACH,
        _ => true,
    };
    let around = AROUND.into_iter().enumerate();
    around
        .filter(move |(_, (dx, dz))| near(*dx, pos.x) && near(*dz, pos.z))
        .map(|(number, _)| number)
}

#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
struct InChunk {
    parts: FxHashSet<IVec3>,
    comparators: FxHashSet<IVec3>,
    /// How many parts here are within reach of each chunk of [`AROUND`].
    borders: [u32; AROUND.len()],
}

/// The blocks that take part in circuits.
#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Parts {
    chunks: FxHashMap<Column, InChunk>,
    stirred: FxHashSet<Column>,
}

impl Parts {
    pub(super) fn contains(&self, pos: IVec3) -> bool {
        self.chunks
            .get(&column_of(pos))
            .is_some_and(|chunk| chunk.parts.contains(&pos))
    }

    /// Whether the part at `pos`, now of `kind`, was not known.
    pub(super) fn insert(&mut self, pos: IVec3, kind: Kind) -> bool {
        let chunk = self.chunks.entry(column_of(pos)).or_default();
        if matches!(kind, Kind::Comparator { .. }) {
            chunk.comparators.insert(pos);
        } else {
            chunk.comparators.remove(&pos);
        }
        let new = chunk.parts.insert(pos);
        if new {
            borders(pos).for_each(|border| chunk.borders[border] += 1);
        }
        new
    }

    pub(super) fn remove(&mut self, pos: IVec3) {
        let column = column_of(pos);
        let Some(chunk) = self.chunks.get_mut(&column) else {
            return;
        };
        if chunk.parts.remove(&pos) {
            borders(pos).for_each(|border| chunk.borders[border] -= 1);
        }
        chunk.comparators.remove(&pos);
        if chunk.parts.is_empty() {
            self.chunks.remove(&column);
        }
    }

    /// Forget the parts in `chunks`; those beside them are cut off.
    pub(super) fn forget<'a>(&mut self, chunks: impl IntoIterator<Item = &'a Column>) {
        for chunk in chunks {
            self.chunks.remove(chunk);
            self.stirred.extend(around(*chunk));
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.chunks.values().flat_map(|chunk| &chunk.parts).copied()
    }

    pub(super) fn comparators(&self) -> impl Iterator<Item = IVec3> + '_ {
        let chunks = self.chunks.values();
        chunks.flat_map(|chunk| &chunk.comparators).copied()
    }

    /// The parts in `chunks` by place. What an update does draws random numbers (lit TNT,
    /// dispensers): they have to fall to the same blocks in every run of a seed.
    pub(super) fn in_order(&self, chunks: &FxHashSet<Column>) -> Vec<IVec3> {
        let parts = chunks.iter().filter_map(|chunk| self.chunks.get(chunk));
        let mut positions: Vec<IVec3> = parts.flat_map(|chunk| &chunk.parts).copied().collect();
        positions.sort_unstable_by_key(IVec3::to_array);
        positions
    }

    /// Something at `pos` changed that the next update may see.
    pub(super) fn stir(&mut self, pos: IVec3) {
        self.stirred.extend(readers(pos));
    }

    pub(super) fn stir_chunks(&mut self, chunks: impl IntoIterator<Item = Column>) {
        self.stirred.extend(chunks);
    }

    /// The chunks an update looks at: the stirred ones, and from each on those where a
    /// part may read one of its parts. Both have one within reach of the border then.
    pub(super) fn take_stirred(&mut self) -> FxHashSet<Column> {
        let mut stirred = std::mem::take(&mut self.stirred);
        stirred.retain(|chunk| self.chunks.contains_key(chunk));
        let mut open: Vec<Column> = stirred.iter().copied().collect();
        while let Some((x, z)) = open.pop() {
            let borders = self.chunks[&(x, z)].borders;
            for (border, (dx, dz)) in AROUND.into_iter().enumerate() {
                let next = (x + dx, z + dz);
                let meets = |chunk: &InChunk| chunk.borders[7 - border] > 0;
                if borders[border] > 0
                    && self.chunks.get(&next).is_some_and(meets)
                    && stirred.insert(next)
                {
                    open.push(next);
                }
            }
        }
        stirred
    }

    #[cfg(test)]
    pub(super) fn stir_all(&mut self) {
        self.stirred.extend(self.chunks.keys());
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.chunks.values().map(|chunk| chunk.parts.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, z: i32) -> IVec3 {
        IVec3::new(x, 64, z)
    }

    fn stirred(parts: &mut Parts) -> Vec<Column> {
        let mut chunks: Vec<Column> = parts.take_stirred().into_iter().collect();
        chunks.sort_unstable();
        chunks
    }

    /// A circuit is followed over borders and corners, and no further than its parts reach.
    #[test]
    fn a_stirred_circuit_is_looked_at_across_chunk_borders() {
        let mut parts = Parts::default();
        // One line over a border and a corner; beside it one that stays away from the border.
        for pos in [at(8, 8), at(15, 8), at(17, 14), at(33, 17), at(8, 40)] {
            assert!(parts.insert(pos, Kind::RedstoneBlock));
        }
        assert!(!parts.insert(at(8, 8), Kind::RedstoneBlock));
        parts.stir(at(8, 8));
        assert_eq!(stirred(&mut parts), [(0, 0), (1, 0)]);
        // (17, 14) is by the corner's side but not within reach of its x border.
        parts.insert(at(30, 15), Kind::RedstoneBlock);
        parts.stir(at(8, 8));
        assert_eq!(stirred(&mut parts), [(0, 0), (1, 0), (2, 1)]);
        assert!(stirred(&mut parts).is_empty(), "looked at once");
    }

    /// A block beside a border is read by parts of the chunk next door.
    #[test]
    fn a_change_stirs_the_chunks_that_may_read_it() {
        let mut parts = Parts::default();
        for pos in [at(1, 1), at(-2, 1), at(-2, -2), at(40, 40)] {
            parts.insert(pos, Kind::RedstoneBlock);
        }
        parts.stir(at(2, 2));
        assert_eq!(stirred(&mut parts), [(-1, -1), (-1, 0), (0, 0)]);
        parts.stir(at(20, 20));
        assert!(stirred(&mut parts).is_empty(), "no part is near");
    }

    /// Chunks wake each other while both have a part by the border, and no longer.
    #[test]
    fn chunks_part_when_the_last_part_by_the_border_goes() {
        let mut parts = Parts::default();
        let (inside, beyond) = (at(8, 8), at(24, 8));
        for pos in [inside, at(15, 8), at(14, 9), at(17, 8), beyond] {
            parts.insert(pos, Kind::RedstoneBlock);
        }
        // One that is known counts once.
        parts.insert(at(15, 8), Kind::RedstoneBlock);
        parts.remove(at(15, 8));
        parts.stir(inside);
        assert_eq!(stirred(&mut parts), [(0, 0), (1, 0)], "one is left");
        parts.remove(at(14, 9));
        // It is gone already.
        parts.remove(at(14, 9));
        for (pos, alone) in [(inside, (0, 0)), (beyond, (1, 0))] {
            parts.stir(pos);
            assert_eq!(stirred(&mut parts), [alone]);
        }
        parts.insert(at(13, 8), Kind::RedstoneBlock);
        parts.stir(beyond);
        assert_eq!(stirred(&mut parts), [(0, 0), (1, 0)]);
    }

    #[test]
    fn a_part_that_goes_is_forgotten_with_what_it_was() {
        let comparator = Kind::Comparator {
            input: crate::server::game::block_update::support::Face::North,
            subtract: false,
            lit: false,
        };
        let mut parts = Parts::default();
        parts.insert(at(1, 1), comparator);
        parts.insert(at(17, 1), comparator);
        assert_eq!(parts.comparators().count(), 2);
        parts.insert(at(1, 1), Kind::RedstoneBlock);
        assert_eq!(parts.comparators().collect::<Vec<_>>(), [at(17, 1)]);
        parts.remove(at(1, 1));
        assert!(!parts.contains(at(1, 1)));
        parts.forget([&(1, 0)]);
        assert_eq!(parts.len(), 0);
        assert!(stirred(&mut parts).is_empty());
    }
}
