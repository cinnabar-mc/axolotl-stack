//! Which generated structures reach into a chunk: their names and boxes.
//!
//! A chunk learns them when it is generated ([`Generator::structures_in`]) and
//! keeps them with its blocks, so that asking what stands at a place is a look at
//! a short list. Who asks: the packet that tells a player which structure it is
//! in, natural spawning, and mobs that look for one.
//!
//! The list says where a structure was generated, not that it still stands. It is
//! saved beside the chunk (`storage`): in a LevelDB world the kinds BDS lists in
//! BDS's own record (`storage::bds_structures`), by which BDS spawns too, and the
//! others in the record here, which BDS ignores; in a BlazeDB world all in this one.
//! A chunk of ours saved without one is asked of the generator again, which knows
//! from the seed alone. A chunk BDS made has what BDS wrote.
//!
//! [`Generator::structures_in`]: super::generator::Generator::structures_in

use std::sync::Arc;

use glam::IVec3;

use super::ChunkPos;

/// The one structure that counts all over the box around it, not only in its pieces
/// (`server::game::current_structure`).
pub const OUTPOST: &str = "minecraft:pillager_outpost";

/// The first byte of a record.
const VERSION: u8 = 1;
/// The most structures of a chunk and pieces of one in it that are kept. A
/// village or a mineshaft has a few dozen pieces in a chunk at most.
const MOST_STRUCTURES: usize = 32;
const MOST_PIECES: usize = 255;
/// The longest name, in bytes.
const LONGEST_NAME: usize = 128;
/// How far a box may reach from its chunk, in blocks. The largest structures
/// reach 8 chunks.
const FARTHEST: i32 = 512;

/// A box of blocks, both corners inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockBox {
    pub min: IVec3,
    pub max: IVec3,
}

impl BlockBox {
    pub fn contains(&self, pos: IVec3) -> bool {
        pos.cmpge(self.min).all() && pos.cmple(self.max).all()
    }

    /// Whether some column of the chunk at `pos` is in the box.
    pub fn reaches(&self, pos: ChunkPos) -> bool {
        let (x, z) = (pos.x * 16, pos.z * 16);
        self.min.x <= x + 15 && self.max.x >= x && self.min.z <= z + 15 && self.max.z >= z
    }

    /// The part of it in the columns of the chunk `(x, z)`, which it reaches.
    pub fn cut_to(self, (x, z): (i32, i32)) -> Self {
        let corner = IVec3::new(x * 16, i32::MIN, z * 16);
        let end = IVec3::new(corner.x + 15, i32::MAX, corner.z + 15);
        Self {
            min: self.min.max(corner),
            max: self.max.min(end),
        }
    }

    /// Whether it is a box, and one a structure in the chunk at `pos` can have.
    pub(crate) fn is_plausible(&self, pos: ChunkPos) -> bool {
        let corner = IVec3::new(pos.x.saturating_mul(16), 0, pos.z.saturating_mul(16));
        let near = |place: IVec3| {
            let away = |a: i32, b: i32| i64::from(a).abs_diff(i64::from(b)) <= FARTHEST as u64;
            away(place.x, corner.x) && away(place.y, 0) && away(place.z, corner.z)
        };
        self.min.cmple(self.max).all() && near(self.min) && near(self.max)
    }
}

/// A structure that reaches into a chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownStructure {
    /// Its generator's name for it, with the namespace (`minecraft:fortress`).
    pub name: Arc<str>,
    /// All of it, also outside the chunk.
    pub bounds: BlockBox,
    /// Those of its pieces that reach into the chunk.
    pub pieces: Box<[BlockBox]>,
}

impl KnownStructure {
    /// The structure `name` with `pieces`, as the chunk at `pos` knows it; `None`
    /// when no piece reaches into the chunk. An outpost is known wherever the box around
    /// it reaches, as in BDS's own records (`structure_records.json`, chunk 32, 8).
    pub fn of(
        pos: ChunkPos,
        name: &str,
        bounds: BlockBox,
        pieces: impl IntoIterator<Item = BlockBox>,
    ) -> Option<Self> {
        let pieces: Box<[BlockBox]> = pieces
            .into_iter()
            .filter(|piece| piece.reaches(pos))
            .take(MOST_PIECES)
            .collect();
        let reaches = !pieces.is_empty() || (name == OUTPOST && bounds.reaches(pos));
        reaches.then(|| Self {
            name: name.into(),
            bounds,
            pieces,
        })
    }

    /// Whether `pos` is in one of its pieces.
    pub fn has_piece_at(&self, pos: IVec3) -> bool {
        self.pieces.iter().any(|piece| piece.contains(pos))
    }
}

/// The structures of one chunk.
pub type Known = Arc<[KnownStructure]>;

/// The record of `structures`.
pub fn encode(structures: &[KnownStructure]) -> Vec<u8> {
    let structures = &structures[..structures.len().min(MOST_STRUCTURES)];
    let mut out = vec![VERSION, structures.len() as u8];
    let put = |out: &mut Vec<u8>, bounds: &BlockBox| {
        for corner in [bounds.min, bounds.max] {
            for part in corner.to_array() {
                out.extend_from_slice(&part.to_le_bytes());
            }
        }
    };
    for structure in structures {
        let name = structure.name.as_bytes();
        debug_assert!(name.len() <= LONGEST_NAME, "{}", structure.name);
        let name = &name[..name.len().min(LONGEST_NAME)];
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        put(&mut out, &structure.bounds);
        let pieces = &structure.pieces[..structure.pieces.len().min(MOST_PIECES)];
        out.push(pieces.len() as u8);
        for piece in pieces {
            put(&mut out, piece);
        }
    }
    out
}

/// Reads the record of the chunk at `pos`: `None` for one that is not whole or
/// says what no chunk can have.
pub fn decode(pos: ChunkPos, record: &[u8]) -> Option<Known> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
            let (taken, rest) = self.0.split_at_checked(count)?;
            self.0 = rest;
            Some(taken)
        }
        fn byte(&mut self) -> Option<u8> {
            Some(self.bytes(1)?[0])
        }
        fn corner(&mut self) -> Option<IVec3> {
            let mut parts = [0; 3];
            for part in &mut parts {
                *part = i32::from_le_bytes(self.bytes(4)?.try_into().ok()?);
            }
            Some(IVec3::from_array(parts))
        }
        fn block_box(&mut self, pos: ChunkPos) -> Option<BlockBox> {
            let found = BlockBox {
                min: self.corner()?,
                max: self.corner()?,
            };
            found.is_plausible(pos).then_some(found)
        }
    }
    let mut reader = Reader(record);
    if reader.byte()? != VERSION {
        return None;
    }
    let count = usize::from(reader.byte()?);
    if count > MOST_STRUCTURES {
        return None;
    }
    let mut structures = Vec::with_capacity(count);
    for _ in 0..count {
        let length = usize::from(reader.byte()?);
        if length > LONGEST_NAME {
            return None;
        }
        let name = std::str::from_utf8(reader.bytes(length)?).ok()?;
        let bounds = reader.block_box(pos)?;
        let pieces = usize::from(reader.byte()?);
        let pieces = (0..pieces)
            .map(|_| reader.block_box(pos))
            .collect::<Option<Vec<_>>>()?;
        structures.push(KnownStructure {
            name: name.into(),
            bounds,
            pieces: pieces.into(),
        });
    }
    reader.0.is_empty().then(|| structures.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A structure of one piece that fills the lower heights of the chunk at
    /// `pos`.
    pub(crate) fn reaching(pos: ChunkPos) -> Vec<KnownStructure> {
        let min = IVec3::new(pos.x * 16, 0, pos.z * 16);
        let bounds = BlockBox {
            min,
            max: min + IVec3::new(15, 80, 15),
        };
        vec![KnownStructure::of(pos, "minecraft:fortress", bounds, [bounds]).unwrap()]
    }

    const POS: ChunkPos = ChunkPos { x: -3, z: 5 };

    fn cube(min: [i32; 3], max: [i32; 3]) -> BlockBox {
        BlockBox {
            min: min.into(),
            max: max.into(),
        }
    }

    fn fortress() -> KnownStructure {
        let near = cube([-50, 60, 80], [-40, 70, 90]);
        let far = cube([100, 60, 80], [110, 70, 90]);
        let bounds = cube([-50, 60, 80], [110, 70, 90]);
        KnownStructure::of(POS, "minecraft:fortress", bounds, [near, far]).unwrap()
    }

    #[test]
    fn a_chunk_keeps_the_pieces_that_reach_into_it() {
        let known = fortress();
        assert_eq!(known.pieces.len(), 1);
        assert!(known.has_piece_at(IVec3::new(-50, 60, 80)));
        assert!(known.has_piece_at(IVec3::new(-40, 70, 90)));
        assert!(!known.has_piece_at(IVec3::new(-39, 70, 90)));
        assert!(known.bounds.contains(IVec3::new(0, 65, 85)));
        let elsewhere = cube([0, 0, 0], [1, 1, 1]);
        assert_eq!(KnownStructure::of(POS, "a:b", elsewhere, [elsewhere]), None);
        // The box around it reaches the chunk, its piece does not.
        let around = cube([-50, 60, 80], [1, 70, 90]);
        assert_eq!(KnownStructure::of(POS, "a:b", around, [elsewhere]), None);
        let outpost = KnownStructure::of(POS, OUTPOST, around, [elsewhere]).unwrap();
        assert_eq!((outpost.bounds, outpost.pieces.len()), (around, 0));
        assert_eq!(
            KnownStructure::of(POS, OUTPOST, elsewhere, [elsewhere]),
            None
        );
    }

    #[test]
    fn a_record_reads_back_and_a_damaged_one_does_not() {
        let known = [fortress(), fortress()];
        let record = encode(&known);
        assert_eq!(decode(POS, &record).as_deref(), Some(&known[..]));
        assert_eq!(decode(POS, &encode(&[])).as_deref(), Some(&[][..]));
        for length in 0..record.len() {
            assert_eq!(decode(POS, &record[..length]), None, "{length} bytes");
        }
        let longer = [&record[..], &[0]].concat();
        assert_eq!(decode(POS, &longer), None);
        assert_eq!(decode(POS, &[VERSION, 255]), None);
        // The boxes of a chunk far away, and one inside out.
        assert_eq!(decode(ChunkPos::new(1_000, 0), &record), None);
        let mut inside_out = fortress();
        inside_out.bounds.max.y = 0;
        assert_eq!(decode(POS, &encode(&[inside_out])), None);
    }
}
