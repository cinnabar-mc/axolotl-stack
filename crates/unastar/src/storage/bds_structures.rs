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
//! 5. the same for the ones built in code, with a kind before the last number: -3 for
//!    pillager outposts and swamp huts, 0 for the others: fortresses, monuments,
//!    pyramids and igloos. All but the fortress and the outpost have one piece, as
//!    large as the whole; of a pyramid or an igloo the piece is where it was built and
//!    the whole still at y 64.
//!
//! BDS writes none for villages, mansions, mineshafts, strongholds, ancient cities,
//! shipwrecks, ocean ruins, buried treasure, ruined portals, bastions and end cities
//! (`structure_records.json` of the measured data). BDS spawns a fortress's mobs by the
//! record, also by one it did not write, so ours are written this way too: the kinds
//! seen in BDS's records, whose form is known ([`Form::of`]). The other kinds are in
//! a record of our own (`world::known_structures`), and no structure is in both.

use std::collections::HashMap;

use glam::IVec3;

use crate::world::ChunkPos;
use crate::world::known_structures::{BlockBox, KnownStructure};

const VERSION: i32 = 1;
/// More than any record has: the largest BDS wrote has 2 names and 48 boxes. Ours
/// have a box around each of 32 structures and up to 255 pieces.
const MOST_NAMES: usize = 32;
const MOST_BOXES: usize = MOST_NAMES * 256;
const LONGEST_NAME: usize = 128;

/// The record of a chunk that has none of the structures BDS lists: a fortress whose
/// one box is inside out. To a saved chunk with no record BDS adds what its own seed
/// has there, with its mobs and without its blocks; an empty record it deletes at the
/// next save, and this one stays (`mobs/structure_record.json` of the measured data).
pub const NOTHING: &[u8] = b"\x01\0\0\0\x01\0\0\0\0\0\0\0\x12\0minecraft:fortress\
    \x01\0\0\0\0\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\
    \0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0";

/// In which list a structure's boxes are.
enum Form {
    /// Of the packs.
    Packs,
    /// Built in code, with this kind.
    Code(i32),
}

impl Form {
    /// The form of the structure `name`, for those seen in BDS's records.
    fn of(name: &str) -> Option<Self> {
        match name.strip_prefix("minecraft:")? {
            "fortress" | "monument" | "desert_pyramid" | "jungle_pyramid" | "igloo" => {
                Some(Self::Code(0))
            }
            "pillager_outpost" | "swamp_hut" => Some(Self::Code(-3)),
            "trail_ruins" | "trial_chambers" => Some(Self::Packs),
            camp if camp.starts_with("abandoned_camp_") => Some(Self::Packs),
            _ => None,
        }
    }
}

/// Whether the structure goes into BDS's record, not into ours.
pub fn lists(structure: &KnownStructure) -> bool {
    Form::of(&structure.name).is_some()
}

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
    let boxes: HashMap<_, _> = boxes.into_iter().collect();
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
        let (mut whole, mut pieces) = (None::<BlockBox>, Vec::new());
        for [part, _, is_whole] in parts.iter().filter(|[_, name, _]| *name == key) {
            let found = boxes.get(part)?;
            if found.min.cmpgt(found.max).any() {
                continue;
            }
            if !found.is_plausible(pos) {
                return None;
            }
            if *is_whole == 0 {
                pieces.push(*found);
            } else {
                // Two of one name are one here.
                whole = Some(whole.map_or(*found, |whole| BlockBox {
                    min: whole.min.min(found.min),
                    max: whole.max.max(found.max),
                }));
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

/// What `record` says of the kinds we write, in one order for all: BDS turns the
/// boxes round at every save. Nothing when it is unreadable.
pub fn content(pos: ChunkPos, record: &[u8]) -> Vec<KnownStructure> {
    let mut known = decode(pos, record).unwrap_or_default();
    known.retain(lists);
    for structure in &mut known {
        structure
            .pieces
            .sort_by_key(|piece| (piece.min.to_array(), piece.max.to_array()));
    }
    known.sort_by(|a, b| a.name.cmp(&b.name));
    known
}

/// The record of those of `known`, the structures of the chunk at `pos`, that BDS
/// lists; `None` when there is none.
pub fn encode(pos: ChunkPos, known: &[KnownStructure]) -> Option<Vec<u8>> {
    let mut names: Vec<&str> = Vec::new();
    let (mut boxes, mut of_packs, mut of_code) = (Vec::new(), Vec::new(), Vec::new());
    let listed = known
        .iter()
        .filter_map(|structure| Some((structure, Form::of(&structure.name)?)));
    for (structure, form) in listed.take(MOST_NAMES) {
        let name = &*structure.name;
        let key = names.iter().position(|known| *known == name);
        let key = key.unwrap_or_else(|| {
            names.push(name);
            names.len() - 1
        }) as i32;
        let around = std::iter::once((&structure.bounds, 1));
        let pieces = structure.pieces.iter().take(255).map(|piece| (piece, 0));
        for (part, whole) in around.chain(pieces) {
            let id = boxes.len() as i32 + 1;
            let BlockBox { min, max } = part.cut_to((pos.x, pos.z));
            boxes.push([id, min.x, min.y, min.z, max.x, max.y, max.z]);
            match form {
                Form::Packs => of_packs.push([id, key, whole]),
                Form::Code(kind) => of_code.push([id, key, kind, whole]),
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut put = |ints: &[i32]| out.extend(ints.iter().flat_map(|int| int.to_le_bytes()));
    put(&[VERSION, names.len() as i32]);
    for (key, name) in names.iter().enumerate() {
        out.extend((key as i32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(name.as_bytes());
    }
    let mut put = |ints: &[i32]| out.extend(ints.iter().flat_map(|int| int.to_le_bytes()));
    put(&[boxes.len() as i32]);
    put(boxes.as_flattened());
    put(&[of_packs.len() as i32]);
    put(of_packs.as_flattened());
    put(&[of_code.len() as i32]);
    put(of_code.as_flattened());
    Some(out)
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeMap;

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

    /// Records of chunks BDS 1.26.51 saved, each odd in its way.
    fn odd() -> Vec<Recorded> {
        #[derive(serde::Deserialize)]
        struct Fixture {
            records: Vec<Recorded>,
        }
        let fixture = include_str!("testdata/bds-1.26.51-chunk-structures.json");
        serde_json::from_str::<Fixture>(fixture).unwrap().records
    }

    /// Records of every kind BDS 1.26.51 writes, with its name. A kind it writes none
    /// for has none.
    fn kinds() -> Vec<(String, Vec<Recorded>)> {
        #[derive(serde::Deserialize)]
        struct Kind {
            dimension: i32,
            #[serde(default)]
            records: BTreeMap<String, String>,
        }
        #[derive(serde::Deserialize)]
        struct Fixture {
            structures: BTreeMap<String, Kind>,
        }
        let fixture = include_str!("../../../unastar-data/data/measured/structure_records.json");
        let fixture: Fixture = serde_json::from_str(fixture).unwrap();
        let kinds = fixture.structures.into_iter().map(|(kind, found)| {
            let records = found.records.into_iter().map(|(chunk, record)| {
                let (x, z) = chunk.split_once(',').unwrap();
                Recorded {
                    dimension: found.dimension,
                    chunk: [x.parse().unwrap(), z.parse().unwrap()],
                    record,
                }
            });
            let (_, name) = kind.split_once('/').unwrap();
            (format!("minecraft:{name}"), records.collect())
        });
        kinds.collect()
    }

    /// All of them.
    pub fn recorded() -> Vec<Recorded> {
        let of_kinds = kinds().into_iter().flat_map(|(_, records)| records);
        odd().into_iter().chain(of_kinds).collect()
    }

    /// Every kind BDS has records of is one we write, with the numbers BDS has in
    /// them, in BDS's order or the other way round, and no other kind is.
    #[test]
    fn the_kinds_of_bds_are_written_as_bds_writes_them() {
        let (mut listed, mut same) = (0, 0);
        for (name, records) in kinds() {
            assert_eq!(Form::of(&name).is_some(), !records.is_empty(), "{name}");
            listed += usize::from(!records.is_empty());
            for recorded in records {
                let (pos, mut bytes) = (recorded.pos(), recorded.bytes());
                let known = decode(pos, &bytes).unwrap();
                assert_eq!(known.len(), 1);
                assert_eq!(*known[0].name, *name);
                let mut written = encode(pos, &known).unwrap();
                same += usize::from(written == bytes);
                written.sort_unstable();
                bytes.sort_unstable();
                assert_eq!(written, bytes, "{name} at {pos:?}");
            }
        }
        assert_eq!((listed, same), (9, 6));
    }

    #[test]
    fn what_bds_saved_is_read() {
        let read: Vec<Vec<(String, usize)>> = odd()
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

    /// What BDS wrote, written by us: the same bytes where BDS counted its boxes
    /// from the one around the structure, else what reads the same.
    #[test]
    fn a_record_is_written_as_bds_writes_it() {
        let mut same = 0;
        for recorded in odd() {
            let (pos, bytes) = (recorded.pos(), recorded.bytes());
            let known = decode(pos, &bytes).unwrap();
            let written = encode(pos, &known).unwrap();
            assert_eq!(decode(pos, &written), Some(known));
            same += usize::from(written == bytes);
        }
        assert_eq!(same, 3, "two of a fortress, one of trial chambers");
    }

    /// Records before and after BDS saved a chunk nothing had changed in.
    #[test]
    fn a_record_bds_saved_again_says_the_same() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            saved_again: Vec<[Recorded; 2]>,
        }
        let fixture = include_str!("testdata/bds-1.26.51-chunk-structures.json");
        let fixture: Fixture = serde_json::from_str(fixture).unwrap();
        assert!(fixture.saved_again.len() > 2);
        for [before, after] in fixture.saved_again {
            let (pos, before, after) = (before.pos(), before.bytes(), after.bytes());
            assert_ne!(before, after);
            assert!(!content(pos, &before).is_empty());
            assert_eq!(content(pos, &before), content(pos, &after));
        }
    }

    #[test]
    fn the_record_of_nothing_names_nothing_here() {
        let pos = ChunkPos::new(-68, 13);
        assert_eq!(decode(pos, NOTHING), Some(Vec::new()));
        assert_eq!(content(pos, NOTHING), Vec::new());
    }

    #[test]
    fn a_record_has_the_part_in_its_chunk_of_the_kinds_bds_lists() {
        let pos = ChunkPos::new(-1, 2);
        let all = BlockBox {
            min: IVec3::new(-40, 50, 20),
            max: IVec3::new(9, 70, 200),
        };
        let known = |name: &str| KnownStructure::of(pos, name, all, [all]).unwrap();
        assert_eq!(encode(pos, &[known("minecraft:mineshaft")]), None);
        assert_eq!(encode(pos, &[]), None);
        let both = [known("minecraft:mineshaft"), known("minecraft:fortress")];
        let read = decode(pos, &encode(pos, &both).unwrap()).unwrap();
        let part = BlockBox {
            min: IVec3::new(-16, 50, 32),
            max: IVec3::new(-1, 70, 47),
        };
        let [fortress] = &read[..] else {
            panic!("{read:?}")
        };
        assert_eq!(&*fortress.name, "minecraft:fortress");
        assert_eq!((fortress.bounds, &fortress.pieces[..]), (part, &[part][..]));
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
