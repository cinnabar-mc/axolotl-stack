//! Writing an item's NBT compound in the order BDS writes it.
//!
//! `zuri_nbt` keeps a compound in a `HashMap` and writes it in the map's
//! (random) order. BDS 1.26.51 writes compound keys sorted: a page of a book
//! is `photoname` then `text`, a signed book `author`, `generation`, `pages`,
//! `title`, `xuid` (2026-11-12 `book` probe,
//! `crates/bds-extractor/captures/1.26.51/protocol/book/`). Item user data is
//! little-endian NBT with `u16` string lengths and `i32` list lengths; an
//! empty list has element type `End` (0), as BDS writes it.

use std::borrow::Cow;
use std::io::{self, Read, Write};
use std::ops::Range;

use zuri_nbt::encoding::LittleEndian;
use zuri_nbt::err::{NBTError, ReadError, WriteError};
use zuri_nbt::reader::{self, Reader};
use zuri_nbt::writer::{self, Writer};
use zuri_nbt::{NBTTag, tag};

/// Little-endian NBT as items and saved records have it. `zuri_nbt` 0.4's own
/// [`LittleEndian`] takes the length of a string for a signed number: it reads
/// and writes none of more than 32,767 bytes, and an item with one lost its data,
/// or kept the chunk of its chest from being saved.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DiskNbt;

impl Reader for DiskNbt {
    fn i16<R: Read>(&mut self, input: &mut R) -> reader::Res<i16> {
        LittleEndian.i16(input)
    }
    fn i32<R: Read>(&mut self, input: &mut R) -> reader::Res<i32> {
        LittleEndian.i32(input)
    }
    fn i64<R: Read>(&mut self, input: &mut R) -> reader::Res<i64> {
        LittleEndian.i64(input)
    }
    fn f32<R: Read>(&mut self, input: &mut R) -> reader::Res<f32> {
        LittleEndian.f32(input)
    }
    fn f64<R: Read>(&mut self, input: &mut R) -> reader::Res<f64> {
        LittleEndian.f64(input)
    }
    fn string<R: Read>(&mut self, input: &mut R) -> reader::Res<String> {
        let len = u64::from(self.i16(input)?.cast_unsigned());
        let mut bytes = Vec::new();
        if input.by_ref().take(len).read_to_end(&mut bytes)? as u64 != len {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
        String::from_utf8(bytes).map_err(|error| NBTError::new(ReadError::from(error)))
    }
}

impl Writer for DiskNbt {
    fn write_i16<W: Write>(&mut self, out: &mut W, value: i16) -> writer::Res {
        LittleEndian.write_i16(out, value)
    }
    fn write_i32<W: Write>(&mut self, out: &mut W, value: i32) -> writer::Res {
        LittleEndian.write_i32(out, value)
    }
    fn write_i64<W: Write>(&mut self, out: &mut W, value: i64) -> writer::Res {
        LittleEndian.write_i64(out, value)
    }
    fn write_f32<W: Write>(&mut self, out: &mut W, value: f32) -> writer::Res {
        LittleEndian.write_f32(out, value)
    }
    fn write_f64<W: Write>(&mut self, out: &mut W, value: f64) -> writer::Res {
        LittleEndian.write_f64(out, value)
    }
    fn write_string<W: Write>(&mut self, out: &mut W, value: &str) -> writer::Res {
        let len = u16::try_from(value.len()).map_err(|_| {
            let most = usize::from(u16::MAX);
            NBTError::new(WriteError::SeqLengthViolation(most, value.len()))
        })?;
        self.write_i16(out, len.cast_signed())?;
        out.write_all(value.as_bytes())?;
        Ok(())
    }
}

/// The tag of a saved actor that has the eight bytes BDS stores it under
/// (`storage::keys::actor_key`): alone in a compound, which is in [`COMPONENTS`]. They
/// stand there as a string and are no text: the reader refuses about every second one.
/// In the worlds of BDS 1.26.51 looked at no other string was no text.
const STORAGE_KEY: &[u8] = b"StorageKey";
/// The compound of a saved actor that the one of [`STORAGE_KEY`] is in, mostly alone.
pub(crate) const COMPONENTS: &str = "internalComponents";
/// How deep [`without_storage_keys`] follows compounds and lists.
const DEEPEST: usize = 512;

/// `data`, one or more records of the world after one another, without the storage
/// keys of the actors in it and the compounds that have nothing else, wherever they
/// are: actors are also kept in hives, buckets and structures. This server stores every actor under a key it works
/// out and has no use for them. All other bytes stay as they are. Data that is no
/// NBT comes back whole, for the reader to say what is wrong with it.
pub(crate) fn without_storage_keys(data: &[u8]) -> Cow<'_, [u8]> {
    let has_one = data
        .windows(STORAGE_KEY.len())
        .any(|bytes| bytes == STORAGE_KEY);
    if !has_one {
        return Cow::Borrowed(data);
    }
    let mut walk = Walk {
        data,
        at: 0,
        cuts: Vec::new(),
    };
    while walk.at < data.len() {
        if walk.root().is_none() {
            return Cow::Borrowed(data);
        }
    }
    let mut kept = Vec::with_capacity(data.len());
    let mut from = 0;
    for cut in walk.cuts {
        kept.extend_from_slice(&data[from..cut.start]);
        from = cut.end;
    }
    kept.extend_from_slice(&data[from..]);
    Cow::Owned(kept)
}

/// A walk over NBT that only finds where things are. `None` where it ends early or
/// is none.
struct Walk<'a> {
    data: &'a [u8],
    at: usize,
    /// The storage keys or what has only them, with their type and name, in order.
    cuts: Vec<Range<usize>>,
}

impl<'a> Walk<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let bytes = self.data.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(bytes)
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let len = u16::from_le_bytes(self.take(2)?.try_into().ok()?);
        self.take(usize::from(len))
    }

    fn length(&mut self) -> Option<usize> {
        usize::try_from(i32::from_le_bytes(self.take(4)?.try_into().ok()?)).ok()
    }

    fn root(&mut self) -> Option<()> {
        let kind = *self.take(1)?.first()?;
        self.string()?;
        self.payload(kind, 0)
    }

    fn payload(&mut self, kind: u8, depth: usize) -> Option<()> {
        if depth > DEEPEST {
            return None;
        }
        let fixed = |kind| {
            Some(match kind {
                1 => 1,
                2 => 2,
                3 | 5 => 4,
                4 | 6 => 8,
                _ => return None,
            })
        };
        match kind {
            1..=6 => self.take(fixed(kind)?).map(drop),
            7 | 11 | 12 => {
                let each = [1, 4, 8][usize::from(kind.saturating_sub(10))];
                let len = self.length()?.checked_mul(each)?;
                self.take(len).map(drop)
            }
            8 => self.string().map(drop),
            9 => {
                let kind = *self.take(1)?.first()?;
                let len = self.length()?;
                if let Some(each) = fixed(kind) {
                    return self.take(len.checked_mul(each)?).map(drop);
                }
                // Each of the others takes a byte at least, so a length that lies
                // ends with the data.
                for _ in 0..len {
                    self.payload(kind, depth + 1)?;
                }
                Some(())
            }
            10 => self.compound(depth).map(drop),
            _ => None,
        }
    }

    /// Whether the compound has a storage key and nothing else.
    fn compound(&mut self, depth: usize) -> Option<bool> {
        let (mut has_key, mut has_other) = (false, false);
        loop {
            let start = self.at;
            let kind = *self.take(1)?.first()?;
            if kind == 0 {
                return Some(has_key && !has_other);
            }
            let name = self.string()?;
            let found = self.cuts.len();
            let is_key = kind == 8 && name == STORAGE_KEY;
            let left_out = match kind {
                8 => self.string()?.len() == 8 && is_key,
                10 if depth < DEEPEST => self.compound(depth + 1)?,
                _ => {
                    self.payload(kind, depth + 1)?;
                    false
                }
            };
            if left_out {
                self.cuts.truncate(found);
                self.cuts.push(start..self.at);
            }
            has_key |= left_out && is_key;
            has_other |= !(left_out && is_key);
        }
    }
}

/// Why a record of the world cannot be read.
#[derive(Debug, thiserror::Error)]
pub enum WorldNbtError {
    #[error(transparent)]
    Nbt(#[from] zuri_nbt::err::NBTError<zuri_nbt::err::ReadError>),
    #[error("it ends early, is no NBT, or is more than 512 compounds and lists deep")]
    NoEnd,
}

/// Reads one record from `input`, data of a world: a file anybody may have made. The
/// reader calls itself for each compound and list, so one that is too deep would end the
/// server with its stack. It is looked through first, without that.
pub(crate) fn read_world(input: &mut &[u8]) -> Result<NBTTag, WorldNbtError> {
    let mut walk = Walk {
        data: *input,
        at: 0,
        cuts: Vec::new(),
    };
    walk.root().ok_or(WorldNbtError::NoEnd)?;
    Ok(NBTTag::read(input, DiskNbt)?)
}

/// The unique ID the actor record `nbt` says it is of.
pub(crate) fn unique_id_of(nbt: &[u8]) -> Option<i64> {
    let nbt = without_storage_keys(nbt);
    match read_world(&mut &nbt[..]) {
        Ok(NBTTag::Compound(record)) => match record.0.get("UniqueID") {
            Some(NBTTag::Long(id)) => Some(id.0),
            _ => None,
        },
        _ => None,
    }
}

/// The NBT type id of a tag (NBT format numbers).
fn tag_id(tag: &NBTTag) -> u8 {
    match tag {
        NBTTag::Byte(_) => 1,
        NBTTag::Short(_) => 2,
        NBTTag::Int(_) => 3,
        NBTTag::Long(_) => 4,
        NBTTag::Float(_) => 5,
        NBTTag::Double(_) => 6,
        NBTTag::ByteArray(_) => 7,
        NBTTag::String(_) => 8,
        NBTTag::List(_) => 9,
        NBTTag::Compound(_) => 10,
        NBTTag::IntArray(_) => 11,
        NBTTag::LongArray(_) => 12,
    }
}

/// Why a compound could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NbtWriteError {
    #[error("NBT string of {0} bytes is longer than {max}", max = u16::MAX)]
    StringTooLong(usize),
    #[error("NBT list or array of {0} entries is longer than {max}", max = i32::MAX)]
    TooManyEntries(usize),
    #[error("NBT list mixes tag types {first} and {other}")]
    MixedList { first: u8, other: u8 },
}

fn string(out: &mut Vec<u8>, value: &str) -> Result<(), NbtWriteError> {
    let len = u16::try_from(value.len()).map_err(|_| NbtWriteError::StringTooLong(value.len()))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

fn length(out: &mut Vec<u8>, len: usize) -> Result<(), NbtWriteError> {
    let len = i32::try_from(len).map_err(|_| NbtWriteError::TooManyEntries(len))?;
    out.extend_from_slice(&len.to_le_bytes());
    Ok(())
}

fn payload(out: &mut Vec<u8>, value: &NBTTag) -> Result<(), NbtWriteError> {
    match value {
        NBTTag::Byte(v) => out.push(v.0),
        NBTTag::Short(v) => out.extend_from_slice(&v.0.to_le_bytes()),
        NBTTag::Int(v) => out.extend_from_slice(&v.0.to_le_bytes()),
        NBTTag::Long(v) => out.extend_from_slice(&v.0.to_le_bytes()),
        NBTTag::Float(v) => out.extend_from_slice(&v.0.to_le_bytes()),
        NBTTag::Double(v) => out.extend_from_slice(&v.0.to_le_bytes()),
        NBTTag::ByteArray(v) => {
            length(out, v.0.len())?;
            out.extend_from_slice(&v.0);
        }
        NBTTag::String(v) => string(out, &v.0)?,
        NBTTag::List(list) => {
            // BDS types an empty list as `End` (0): an opened, unwritten book
            // carries `pages` as an empty list of type 0 (zuri_nbt writes 1).
            let first = list.0.first().map_or(0, tag_id);
            out.push(first);
            length(out, list.0.len())?;
            for entry in &list.0 {
                let other = tag_id(entry);
                if other != first {
                    return Err(NbtWriteError::MixedList { first, other });
                }
                payload(out, entry)?;
            }
        }
        NBTTag::Compound(compound) => compound_payload(out, compound)?,
        NBTTag::IntArray(v) => {
            length(out, v.0.len())?;
            for entry in &v.0 {
                out.extend_from_slice(&entry.to_le_bytes());
            }
        }
        NBTTag::LongArray(v) => {
            length(out, v.0.len())?;
            for entry in &v.0 {
                out.extend_from_slice(&entry.to_le_bytes());
            }
        }
    }
    Ok(())
}

fn compound_payload(out: &mut Vec<u8>, compound: &tag::Compound) -> Result<(), NbtWriteError> {
    compound_payload_noting(out, compound, []).map(|[]| ())
}

/// Also returns where in `out` the payload of each of `names` begins, `None` for
/// one that `compound` does not have.
fn compound_payload_noting<const N: usize>(
    out: &mut Vec<u8>,
    compound: &tag::Compound,
    names: [&str; N],
) -> Result<[Option<usize>; N], NbtWriteError> {
    let mut entries: Vec<_> = compound.0.iter().collect();
    entries.sort_unstable_by_key(|(name, _)| *name);
    let mut places = [None; N];
    for (name, value) in entries {
        out.push(tag_id(value));
        string(out, name)?;
        if let Some(index) = names.iter().position(|wanted| *wanted == name.as_str()) {
            places[index] = Some(out.len());
        }
        payload(out, value)?;
    }
    out.push(0);
    Ok(places)
}

/// Writes `compound` as an unnamed root compound, keys sorted at every level.
pub fn write_sorted(out: &mut Vec<u8>, compound: &tag::Compound) -> Result<(), NbtWriteError> {
    write_sorted_noting(out, compound, []).map(|[]| ())
}

/// [`write_sorted`], which also returns where in `out` the payload of each of the
/// root's `names` begins, so that a number can be changed there later. `None` for
/// a name that `compound` does not have.
pub(crate) fn write_sorted_noting<const N: usize>(
    out: &mut Vec<u8>,
    compound: &tag::Compound,
    names: [&str; N],
) -> Result<[Option<usize>; N], NbtWriteError> {
    out.push(10);
    string(out, "")?;
    compound_payload_noting(out, compound, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn compound(entries: Vec<(&str, NBTTag)>) -> tag::Compound {
        tag::Compound(
            entries
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect::<HashMap<_, _>>(),
        )
    }

    /// A string as long as its length can say is read and written.
    #[test]
    fn strings_have_an_unsigned_length() {
        for len in [32_767, 32_768, 65_535] {
            let long = NBTTag::String(tag::String("x".repeat(len)));
            let root = compound(vec![("text", long)]);
            let mut sorted = Vec::new();
            write_sorted(&mut sorted, &root).unwrap();
            let root = NBTTag::Compound(root);
            let mut out = Vec::new();
            root.write(&mut out, DiskNbt).unwrap();
            assert_eq!(out, sorted);
            assert_eq!(NBTTag::read(&mut out.as_slice(), DiskNbt).unwrap(), root);
            out.truncate(len);
            assert!(NBTTag::read(&mut out.as_slice(), DiskNbt).is_err());
        }
        let long = NBTTag::String(tag::String("x".repeat(65_536)));
        let root = NBTTag::Compound(compound(vec![("text", long)]));
        assert!(root.write(&mut Vec::new(), DiskNbt).is_err());
    }

    /// Sorted output reads back to the same compound with zuri_nbt.
    #[test]
    fn sorted_compounds_round_trip_through_zuri_nbt() {
        let page = compound(vec![
            ("text", NBTTag::String(tag::String("hello".into()))),
            ("photoname", NBTTag::String(tag::String(String::new()))),
        ]);
        let root = compound(vec![
            ("xuid", NBTTag::String(tag::String(String::new()))),
            ("generation", NBTTag::Int(tag::Int(0))),
            (
                "pages",
                NBTTag::List(tag::List(vec![NBTTag::Compound(page)])),
            ),
            ("Damage", NBTTag::Short(tag::Short(-3))),
            ("ids", NBTTag::LongArray(tag::LongArray(vec![1, -2]))),
        ]);
        let mut out = Vec::new();
        write_sorted(&mut out, &root).unwrap();
        let read = NBTTag::read(&mut std::io::Cursor::new(&out), LittleEndian).unwrap();
        assert_eq!(read, NBTTag::Compound(root));
        // Keys in byte order: `Damage` (capital) before the lower-case ones.
        let names: Vec<usize> = ["Damage", "generation", "ids", "pages", "xuid"]
            .iter()
            .map(|name| {
                out.windows(name.len())
                    .position(|window| window == name.as_bytes())
                    .unwrap()
            })
            .collect();
        assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
    }

    /// A record as BDS writes one, of the actor with the counter `counter`, with
    /// another actor in it as a hive has its bees.
    fn record_of_bds(counter: u32, housed: Option<Vec<u8>>) -> Vec<u8> {
        let mut out = vec![10, 0, 0, 10, 18, 0];
        out.extend(COMPONENTS.as_bytes());
        // BDS's name for it is another: it is found by what is in it.
        out.extend([10, 4, 0]);
        out.extend(b"Kept");
        out.extend([8, 10, 0]);
        out.extend(STORAGE_KEY);
        out.extend([8, 0, 0, 0, 0, 2]);
        out.extend(counter.to_be_bytes());
        // The ends of the component and of what it is in.
        out.extend([0, 0]);
        if let Some(housed) = housed {
            out.extend([9, 9, 0]);
            out.extend(b"Occupants");
            out.extend([10, 1, 0, 0, 0]);
            // Without the type and the name of its root.
            out.extend(&housed[3..]);
        }
        out.extend([4, 8, 0]);
        out.extend(b"UniqueID");
        out.extend((-8_589_934_592 + i64::from(counter)).to_le_bytes());
        out.push(0);
        out
    }

    /// What is as deep as the bound is read on the stack of a storage thread; deeper is
    /// refused before the reader sees it, and so is what lies about its length.
    #[test]
    fn a_record_of_the_world_is_only_so_deep() {
        let nested = |depth: usize| {
            let mut bytes = [10u8, 0, 0].repeat(depth);
            bytes.extend(vec![0; depth]);
            bytes
        };
        let read = move || {
            for (depth, fits) in [
                (1, true),
                (DEEPEST, true),
                (DEEPEST + 2, false),
                (200_000, false),
            ] {
                let bytes = nested(depth);
                assert_eq!(read_world(&mut &bytes[..]).is_ok(), fits, "{depth}");
            }
            let lists = [&[10, 0, 0, 9, 0, 0][..], &[9, 1, 0, 0, 0].repeat(200_000)].concat();
            assert!(read_world(&mut &lists[..]).is_err());
        };
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(read)
            .unwrap()
            .join()
            .expect("it ends no server");
    }

    #[test]
    fn actors_are_read_whatever_key_bds_stored_them_under() {
        for counter in [1, 127, 128, 200, 255, 256, 4_999, 70_000, u32::MAX] {
            let plain = record_of_bds(counter, None);
            let id = -8_589_934_592 + i64::from(counter);
            assert_eq!(unique_id_of(&plain), Some(id), "{counter}");
            let hive = record_of_bds(1, Some(plain.clone()));
            let both = [hive.clone(), plain].concat();
            let read = without_storage_keys(&both);
            let mut input = &read[..];
            for _ in 0..2 {
                NBTTag::read(&mut input, DiskNbt).unwrap();
            }
            assert!(input.is_empty(), "{counter}");
            assert_eq!(read.len(), both.len() - 3 * (3 + 4 + 13 + 10 + 1));
        }
        assert!(NBTTag::read(&mut &record_of_bds(128, None)[..], DiskNbt).is_err());
    }

    /// Whatever is not a storage key comes back as it was, also what is no NBT.
    #[test]
    fn only_storage_keys_are_left_out() {
        let record = record_of_bds(128, None);
        for cut in 0..record.len() {
            let broken = &record[..cut];
            assert_eq!(&*without_storage_keys(broken), broken, "cut at {cut}");
        }
        let mut other = Vec::new();
        let name = String::from_utf8(STORAGE_KEY.to_vec()).unwrap();
        let text = NBTTag::String(tag::String(name));
        let long = NBTTag::String(tag::String("nine long".into()));
        let named = compound(vec![("CustomName", text), ("StorageKey", long)]);
        write_sorted(&mut other, &named).unwrap();
        assert_eq!(&*without_storage_keys(&other), other);
        // Beside something else only the key goes, and what it was in stays.
        let key = || NBTTag::String(tag::String("8 bytes!".into()));
        let inner = compound(vec![("StorageKey", key()), ("Other", key())]);
        let mut both = Vec::new();
        write_sorted(
            &mut both,
            &compound(vec![("Kept", NBTTag::Compound(inner))]),
        )
        .unwrap();
        let mut left = Vec::new();
        let inner = compound(vec![("Other", key())]);
        write_sorted(
            &mut left,
            &compound(vec![("Kept", NBTTag::Compound(inner))]),
        )
        .unwrap();
        assert_eq!(&*without_storage_keys(&both), left);
        // Lists in lists, far deeper than any record.
        let mut deep = vec![9, 0, 0];
        deep.extend([9, 1, 0, 0, 0].repeat(100_000));
        deep.extend(STORAGE_KEY);
        assert_eq!(&*without_storage_keys(&deep), deep);
    }

    /// An empty list is typed `End`, as in the BDS book fixtures, and still
    /// reads back.
    #[test]
    fn empty_lists_are_typed_end() {
        let root = compound(vec![("pages", NBTTag::List(tag::List(Vec::new())))]);
        let mut out = Vec::new();
        write_sorted(&mut out, &root).unwrap();
        assert_eq!(
            out,
            [
                10, 0, 0, 9, 5, 0, b'p', b'a', b'g', b'e', b's', 0, 0, 0, 0, 0, 0
            ]
        );
        let read = NBTTag::read(&mut std::io::Cursor::new(&out), LittleEndian).unwrap();
        assert_eq!(read, NBTTag::Compound(root));
    }
}
