//! The structures of a chunk as BDS saves them, under the chunk's tag 119.
//!
//! Read from 72 worlds BDS 1.26.51 saved: every one of about two thousand records
//! fits, and none has a tag 57, the spawn areas of older versions. Little-endian,
//! every number an `i32` but a name's length, a `u16`:
//!
//! 1. the version, 1;
//! 2. the names: a count, then a key and the name of each (`minecraft:fortress`);
//! 3. the boxes: a count, then an id, the least and the greatest corner of each, both
//!    inside, cut to the chunk. A few are inside out and stand for nothing;
//! 4. which box is of which structure, for the ones the packs define: a count, then
//!    box, name and whether it is the box around the whole structure;
//! 5. the same for the ones built in code, with a kind before the last number: 0 for
//!    fortresses, -3 for pillager outposts. No other was in those worlds.
//!
//! No record named a mineshaft or a shipwreck. Whether BDS spawns by a record it
//! did not write is not known, so ours are not written this way; one that is there
//! stays when the chunk is saved again.

use glam::IVec3;

use crate::world::ChunkPos;
use crate::world::known_structures::{BlockBox, KnownStructure};

const VERSION: i32 = 1;
/// More than any record has: the largest seen has 2 names and 48 boxes.
const MOST_NAMES: usize = 32;
const MOST_BOXES: usize = 1024;
const LONGEST_NAME: usize = 128;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn int(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }

    fn ints<const N: usize>(&mut self) -> Option<[i32; N]> {
        let mut ints = [0; N];
        for int in &mut ints {
            *int = self.int()?;
        }
        Some(ints)
    }

    fn name(&mut self) -> Option<&'a str> {
        let length = u16::from_le_bytes(self.bytes(2)?.try_into().ok()?);
        let length = usize::from(length);
        if length > LONGEST_NAME {
            return None;
        }
        std::str::from_utf8(self.bytes(length)?).ok()
    }

    /// A count, and that many entries.
    fn list<T>(
        &mut self,
        most: usize,
        mut entry: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<Vec<T>> {
        let count = usize::try_from(self.int()?).ok()?;
        if count > most {
            return None;
        }
        (0..count).map(|_| entry(self)).collect()
    }
}

/// The structures the record of the chunk at `pos` names; `None` when it is not one.
/// The box around a structure is the part of it in this chunk.
pub fn decode(pos: ChunkPos, record: &[u8]) -> Option<Vec<KnownStructure>> {
    let mut reader = Reader(record);
    if reader.int()? != VERSION {
        return None;
    }
    let names = reader.list(MOST_NAMES, |r| Some((r.int()?, r.name()?)))?;
    let boxes = reader.list(MOST_BOXES, |r| {
        let [id, x0, y0, z0, x1, y1, z1] = r.ints()?;
        let (min, max) = (IVec3::new(x0, y0, z0), IVec3::new(x1, y1, z1));
        Some((id, BlockBox { min, max }))
    })?;
    let mut parts = reader.list(MOST_BOXES, |r| r.ints::<3>())?;
    parts.extend(reader.list(MOST_BOXES, |r| {
        let [part, name, _kind, whole] = r.ints()?;
        Some([part, name, whole])
    })?);
    if !reader.0.is_empty() {
        return None;
    }
    let mut known = Vec::new();
    for (key, name) in names {
        let (mut whole, mut pieces) = (None, Vec::new());
        for [part, _, is_whole] in parts.iter().filter(|[_, name, _]| *name == key) {
            let (_, found) = boxes.iter().find(|(id, _)| id == part)?;
            if found.min.cmpgt(found.max).any() {
                continue;
            }
            if !found.is_plausible(pos) {
                return None;
            }
            if *is_whole == 0 {
                pieces.push(*found);
            } else {
                whole = Some(*found);
            }
        }
        if let Some(bounds) = whole {
            known.push(KnownStructure {
                name: name.into(),
                bounds,
                pieces: pieces.into(),
            });
        }
    }
    Some(known)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    pub struct Recorded {
        pub dimension: i32,
        pub chunk: [i32; 2],
        pub record: String,
    }

    impl Recorded {
        pub fn pos(&self) -> ChunkPos {
            ChunkPos::new(self.chunk[0], self.chunk[1])
        }

        pub fn bytes(&self) -> Vec<u8> {
            let pairs = self.record.as_bytes().chunks(2);
            pairs
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect()
        }
    }

    /// Records of chunks BDS 1.26.51 saved.
    pub fn recorded() -> Vec<Recorded> {
        #[derive(serde::Deserialize)]
        struct Fixture {
            records: Vec<Recorded>,
        }
        let fixture = include_str!("testdata/bds-1.26.51-chunk-structures.json");
        serde_json::from_str::<Fixture>(fixture).unwrap().records
    }

    #[test]
    fn what_bds_saved_is_read() {
        let read: Vec<Vec<(String, usize)>> = recorded()
            .iter()
            .map(|recorded| {
                let known = decode(recorded.pos(), &recorded.bytes()).expect("a record");
                for structure in &known {
                    let whole = structure.bounds;
                    for piece in &structure.pieces {
                        assert!(whole.contains(piece.min) && whole.contains(piece.max));
                        assert!(piece.reaches(recorded.pos()));
                    }
                }
                let named = known.iter();
                named
                    .map(|known| (known.name.replace("minecraft:", ""), known.pieces.len()))
                    .collect()
            })
            .collect();
        let one = |name: &str, pieces| vec![(name.to_owned(), pieces)];
        assert_eq!(
            read,
            [
                one("fortress", 2),
                // Beside the fortress, in the box around it.
                one("fortress", 0),
                vec![
                    ("abandoned_camp_bamboo_jungle".to_owned(), 0),
                    ("trial_chambers".to_owned(), 0)
                ],
                // One of its two pieces is inside out.
                one("abandoned_camp_extreme_hills_plus_trees", 1),
                one("trial_chambers", 0),
                one("pillager_outpost", 1),
            ]
        );
    }

    #[test]
    fn a_damaged_record_is_none() {
        for recorded in recorded() {
            let (pos, bytes) = (recorded.pos(), recorded.bytes());
            for length in 0..bytes.len() {
                assert_eq!(decode(pos, &bytes[..length]), None);
            }
            assert_eq!(decode(pos, &[&bytes[..], &[0]].concat()), None);
            assert_eq!(decode(ChunkPos::new(pos.x + 1_000, pos.z), &bytes), None);
            let mut many = bytes.clone();
            many[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
            assert_eq!(decode(pos, &many), None);
        }
    }
}
