//! Zip archives as packs use them (`.mcpack`, `.zip`): a reader that checks an
//! archive before anybody unpacks it, and a writer for packs that lie in a
//! folder.
//!
//! An archive comes from a stranger. [`Archive::open`] reads only the central
//! directory and refuses what no pack needs: names that lead out of the pack,
//! links, encrypted entries, other methods than stored and deflate, several
//! disks, the 64-bit format, and more entries or bytes than [`Limits`] allow.
//! Nothing is unpacked but the entry somebody asks for, and that up to a bound.

use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use crate::error::{Error, Result};

const END: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const END_BYTES: usize = 22;
const CENTRAL_BYTES: usize = 46;
const LOCAL_BYTES: usize = 30;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const ENCRYPTED: u16 = 1;
const UTF8_NAMES: u16 = 1 << 11;
/// 1980-01-01, the first day of the format: the same folder gives the same bytes.
const FIRST_DAY: u16 = 0x0021;
/// The longest name of a file in a pack, and the most folders it lies in.
const MAX_NAME_BYTES: usize = 512;
const MAX_DEPTH: usize = 32;

/// What a pack may have at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub files: usize,
    /// Bytes of the archive.
    pub packed: u64,
    /// Bytes of its files, unpacked.
    pub unpacked: u64,
}

impl Default for Limits {
    /// Bounds of ours. A client unpacks what it downloads, so they protect it too.
    fn default() -> Self {
        Self {
            files: 65_534,
            packed: 256 * 1024 * 1024,
            unpacked: 1024 * 1024 * 1024,
        }
    }
}

/// The name of a file in a pack with `/` between its folders, if it stays
/// inside the pack.
pub fn checked_name(name: &str) -> Result<String, &'static str> {
    let name = name.replace('\\', "/");
    if name.len() > MAX_NAME_BYTES {
        return Err("a name is too long");
    }
    if name.chars().any(|c| c.is_control() || c == ':') {
        return Err("a name has a character no file name may have");
    }
    if name
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("a name leads out of the pack");
    }
    if name.split('/').count() > MAX_DEPTH {
        return Err("too many folders in each other");
    }
    Ok(name)
}

/// One file of an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Bytes unpacked, as the archive says.
    pub size: u32,
    method: u16,
    crc: u32,
    /// Where its packed bytes are.
    start: usize,
    packed: usize,
}

/// An archive whose directory was checked.
#[derive(Debug)]
pub struct Archive<'a> {
    origin: String,
    bytes: &'a [u8],
    entries: Vec<Entry>,
    /// Where each name is in `entries`.
    places: HashMap<String, usize>,
}

/// `N` bytes at `at`, if they are there.
fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes_at(bytes, at).map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes_at(bytes, at).map(u32::from_le_bytes)
}

impl<'a> Archive<'a> {
    /// Checks the archive in `bytes`; `origin` names it in errors.
    pub fn open(origin: &str, bytes: &'a [u8], limits: &Limits) -> Result<Self> {
        let refuse = |reason: &str| Error::data(origin, reason);
        if bytes.len() as u64 > limits.packed {
            return Err(refuse("the archive is too large"));
        }
        let end = find_end(bytes).ok_or_else(|| refuse("not a zip archive"))?;
        let field = |at| u16_at(bytes, end + at).ok_or_else(|| refuse("not a zip archive"));
        let (disk, first_disk) = (field(4)?, field(6)?);
        let (here, count) = (field(8)?, field(10)?);
        if disk != 0 || first_disk != 0 || here != count {
            return Err(refuse("an archive on several disks"));
        }
        let start = u32_at(bytes, end + 16).ok_or_else(|| refuse("not a zip archive"))?;
        if count == u16::MAX || start == u32::MAX {
            return Err(refuse("the 64-bit zip format is not supported"));
        }
        if usize::from(count) > limits.files {
            return Err(refuse("too many files"));
        }
        let mut archive = Self {
            origin: origin.to_owned(),
            bytes,
            entries: Vec::with_capacity(count.into()),
            places: HashMap::with_capacity(count.into()),
        };
        let mut at = start as usize;
        let (mut packed, mut unpacked) = (0u64, 0u64);
        for _ in 0..count {
            let (entry, next) = archive.entry_at(at, end).map_err(refuse)?;
            at = next;
            let Some(entry) = entry else { continue };
            packed += entry.packed as u64;
            unpacked += u64::from(entry.size);
            // Files that share their bytes: a small archive that unpacks to a huge pack.
            if packed > bytes.len() as u64 {
                return Err(refuse("files overlap"));
            }
            if unpacked > limits.unpacked {
                return Err(refuse("the archive unpacks to too much"));
            }
            match archive.places.entry(entry.name.clone()) {
                Slot::Occupied(_) => {
                    return Err(Error::data(
                        origin,
                        format!("two files are called {:?}", entry.name),
                    ));
                }
                Slot::Vacant(place) => place.insert(archive.entries.len()),
            };
            archive.entries.push(entry);
        }
        Ok(archive)
    }

    /// The file the directory lists at `at` (`None`: a folder), and where the
    /// next one is listed. The directory ends before `end`.
    fn entry_at(&self, at: usize, end: usize) -> Result<(Option<Entry>, usize), &'static str> {
        const CUT: &str = "the archive's directory is cut off";
        let bytes = self.bytes;
        let short = |offset: usize| u16_at(bytes, at + offset).ok_or(CUT);
        let long = |offset: usize| u32_at(bytes, at + offset).ok_or(CUT);
        if long(0)? != CENTRAL {
            return Err("the archive's directory is damaged");
        }
        let (flags, method) = (short(8)?, short(10)?);
        let (crc, packed, size) = (long(16)?, long(20)?, long(24)?);
        let name_bytes = usize::from(short(28)?);
        let next =
            at + CENTRAL_BYTES + name_bytes + usize::from(short(30)?) + usize::from(short(32)?);
        if next > end {
            return Err(CUT);
        }
        let name = &bytes[at + CENTRAL_BYTES..at + CENTRAL_BYTES + name_bytes];
        let name = std::str::from_utf8(name).map_err(|_| "a name is not UTF-8")?;
        // Archives of Unix systems keep the kind of a file here.
        if (long(38)? >> 16) & 0o170_000 == 0o120_000 {
            return Err("the archive has a link in it");
        }
        if let Some(folder) = name.strip_suffix(['/', '\\']) {
            checked_name(folder)?;
            return Ok((None, next));
        }
        let name = checked_name(name)?;
        if flags & ENCRYPTED != 0 {
            return Err("the archive is encrypted");
        }
        if !matches!(method, STORED | DEFLATED) {
            return Err("a file is packed with an unknown method");
        }
        if method == STORED && packed != size {
            return Err("the archive's directory is damaged");
        }
        let local = long(42)? as usize;
        if u32_at(bytes, local) != Some(LOCAL) {
            return Err("a file is missing");
        }
        let lengths = u16_at(bytes, local + 26).zip(u16_at(bytes, local + 28));
        let (name_bytes, extra) = lengths.ok_or("a file is cut off")?;
        let start = local + LOCAL_BYTES + usize::from(name_bytes) + usize::from(extra);
        let packed = packed as usize;
        if start + packed > bytes.len() {
            return Err("a file is cut off");
        }
        let entry = Entry {
            name,
            size,
            method,
            crc,
            start,
            packed,
        };
        Ok((Some(entry), next))
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The contents of the file `name`, `None` when there is none. More than
    /// `most` bytes are an error, whatever the archive says its size is.
    pub fn read(&self, name: &str, most: usize) -> Result<Option<Vec<u8>>> {
        let Some(&place) = self.places.get(name) else {
            return Ok(None);
        };
        let entry = &self.entries[place];
        let refuse = |reason: &str| Error::data(format!("{}/{name}", self.origin), reason);
        if entry.size as usize > most {
            return Err(refuse("the file is too large"));
        }
        let packed = &self.bytes[entry.start..entry.start + entry.packed];
        let contents = if entry.method == STORED {
            packed.to_vec()
        } else {
            let mut contents = Vec::with_capacity(entry.size as usize);
            DeflateDecoder::new(packed)
                .take(u64::from(entry.size) + 1)
                .read_to_end(&mut contents)
                .map_err(|error| refuse(&format!("cannot be unpacked: {error}")))?;
            contents
        };
        if contents.len() != entry.size as usize || checksum(&contents) != entry.crc {
            return Err(refuse("the file is damaged"));
        }
        Ok(Some(contents))
    }
}

/// Where the record that ends an archive starts. A comment may follow it.
fn find_end(bytes: &[u8]) -> Option<usize> {
    let last = bytes.len().checked_sub(END_BYTES)?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    (first..=last).rev().find(|&at| {
        u32_at(bytes, at) == Some(END)
            && u16_at(bytes, at + 20)
                .is_some_and(|comment| at + END_BYTES + usize::from(comment) == bytes.len())
    })
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

/// Makes an archive file by file.
#[derive(Debug, Default)]
pub struct Builder {
    bytes: Vec<u8>,
    directory: Vec<u8>,
    count: u16,
    unpacked: u64,
    limits: Limits,
}

impl Builder {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Adds a file; `name` as [`checked_name`] gives it.
    pub fn add(&mut self, name: &str, contents: &[u8]) -> Result<(), &'static str> {
        let name = checked_name(name)?;
        // The directory counts in 16 bits, and its highest number means the 64-bit format.
        if usize::from(self.count) >= self.limits.files.min(usize::from(u16::MAX) - 1) {
            return Err("too many files");
        }
        self.unpacked += contents.len() as u64;
        if self.unpacked > self.limits.unpacked {
            return Err("the pack is too large");
        }
        let size = u32::try_from(contents.len()).map_err(|_| "a file is too large")?;
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        let deflated = encoder
            .write_all(contents)
            .and_then(|()| encoder.finish())
            .map_err(|_| "a file cannot be packed")?;
        let (method, packed) = if deflated.len() < contents.len() {
            (DEFLATED, deflated.as_slice())
        } else {
            (STORED, contents)
        };
        let local = self.bytes.len();
        let after = local + LOCAL_BYTES + name.len() + packed.len();
        if (after + self.directory.len() + CENTRAL_BYTES + name.len() + END_BYTES) as u64
            > self.limits.packed.min(u64::from(u32::MAX) - 1)
        {
            return Err("the pack is too large");
        }
        // What the entry of the directory repeats from the one before the file.
        let mut shared = Vec::with_capacity(LOCAL_BYTES - 4);
        for field in [20, UTF8_NAMES, method, 0, FIRST_DAY] {
            shared.extend_from_slice(&field.to_le_bytes());
        }
        for field in [checksum(contents), packed.len() as u32, size] {
            shared.extend_from_slice(&field.to_le_bytes());
        }
        shared.extend_from_slice(&(name.len() as u16).to_le_bytes());
        shared.extend_from_slice(&0u16.to_le_bytes());

        self.bytes.extend_from_slice(&LOCAL.to_le_bytes());
        self.bytes.extend_from_slice(&shared);
        self.bytes.extend_from_slice(name.as_bytes());
        self.bytes.extend_from_slice(packed);

        self.directory.extend_from_slice(&CENTRAL.to_le_bytes());
        self.directory.extend_from_slice(&20u16.to_le_bytes());
        self.directory.extend_from_slice(&shared);
        // No comment, the first disk, no attributes.
        self.directory.extend_from_slice(&[0; 10]);
        self.directory
            .extend_from_slice(&(local as u32).to_le_bytes());
        self.directory.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    /// The archive.
    pub fn finish(mut self) -> Vec<u8> {
        let start = self.bytes.len() as u32;
        self.bytes.extend_from_slice(&self.directory);
        self.bytes.extend_from_slice(&END.to_le_bytes());
        self.bytes.extend_from_slice(&[0; 4]);
        self.bytes.extend_from_slice(&self.count.to_le_bytes());
        self.bytes.extend_from_slice(&self.count.to_le_bytes());
        self.bytes
            .extend_from_slice(&(self.directory.len() as u32).to_le_bytes());
        self.bytes.extend_from_slice(&start.to_le_bytes());
        self.bytes.extend_from_slice(&0u16.to_le_bytes());
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: [(&str, &[u8]); 3] = [
        ("manifest.json", b"{}"),
        ("textures/blocks/stone.png", &[7; 5000]),
        ("texts/empty.lang", b""),
    ];

    fn archive() -> Vec<u8> {
        let mut builder = Builder::default();
        for (name, contents) in FILES {
            builder.add(name, contents).unwrap();
        }
        builder.finish()
    }

    fn open(bytes: &[u8]) -> Result<Archive<'_>> {
        Archive::open("a.mcpack", bytes, &Limits::default())
    }

    fn refusal(bytes: &[u8]) -> String {
        open(bytes).unwrap_err().to_string()
    }

    /// Where the directory's entry of the file `index` starts.
    fn directory_entry(bytes: &[u8], index: usize) -> usize {
        let at = |i: &usize| u32_at(bytes, *i) == Some(CENTRAL);
        (0..bytes.len()).filter(at).nth(index).unwrap()
    }

    #[test]
    fn what_is_written_reads_back() {
        let bytes = archive();
        assert!(bytes.len() < 1000, "the texture is deflated");
        let archive = open(&bytes).unwrap();
        for (name, contents) in FILES {
            let read = archive.read(name, 5000).unwrap().unwrap();
            assert_eq!(read, contents, "{name}");
        }
        assert_eq!(archive.entries().len(), FILES.len());
        assert!(archive.read("other", 1).unwrap().is_none());
        let error = archive.read(FILES[1].0, 4999).unwrap_err().to_string();
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn each_name_finds_its_own_file() {
        let mut builder = Builder::default();
        for number in 0..500u32 {
            let name = format!("a/{number}.json");
            builder.add(&name, &number.to_le_bytes()).unwrap();
        }
        let bytes = builder.finish();
        let archive = open(&bytes).unwrap();
        for (number, entry) in archive.entries().iter().enumerate() {
            let read = archive.read(&entry.name, 4).unwrap().unwrap();
            assert_eq!(read, (number as u32).to_le_bytes(), "{}", entry.name);
        }
        assert!(archive.read("a/500.json", 4).unwrap().is_none());
    }

    #[test]
    fn a_comment_may_follow_the_archive() {
        let mut bytes = archive();
        let length = bytes.len();
        bytes[length - 2..].copy_from_slice(&5u16.to_le_bytes());
        bytes.extend_from_slice(b"hello");
        assert_eq!(open(&bytes).unwrap().entries().len(), FILES.len());
    }

    #[test]
    fn names_stay_inside_the_pack() {
        assert_eq!(checked_name("a\\b.png").unwrap(), "a/b.png");
        for name in [
            "",
            "/etc/passwd",
            "../a",
            "a/../../b",
            "a/..",
            "a//b",
            "./a",
            "C:/a",
            "a\\..\\b",
            "a\nb",
            "a/",
        ] {
            assert!(checked_name(name).is_err(), "{name:?}");
            assert!(Builder::default().add(name, b"").is_err(), "{name:?}");
        }
        assert!(checked_name(&"a/".repeat(40)).is_err());
        assert!(checked_name(&"a".repeat(600)).is_err());

        // The same through an archive somebody made by hand.
        let mut bytes = archive();
        let name = directory_entry(&bytes, 0) + CENTRAL_BYTES;
        bytes[name..name + 3].copy_from_slice(b"../");
        assert!(refusal(&bytes).contains("leads out"));
    }

    #[test]
    fn links_encryption_and_strange_methods_are_refused() {
        for (offset, value, reason) in [
            (38 + 2, 0o120_777u16, "link"),
            (8, ENCRYPTED, "encrypted"),
            (10, 99, "method"),
        ] {
            let mut bytes = archive();
            let at = directory_entry(&bytes, 0) + offset;
            bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
            let error = refusal(&bytes);
            assert!(error.contains(reason), "{error}");
            assert!(error.starts_with("a.mcpack"), "{error}");
        }
    }

    #[test]
    fn bombs_are_refused_before_they_are_unpacked() {
        // An archive that says it unpacks to 4 GiB.
        let mut bytes = archive();
        let at = directory_entry(&bytes, 1) + 24;
        bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(refusal(&bytes).contains("unpacks to too much"));

        // One that lies about it: no more is unpacked than it says.
        let mut bytes = archive();
        let at = directory_entry(&bytes, 1) + 24;
        bytes[at..at + 4].copy_from_slice(&10u32.to_le_bytes());
        let opened = open(&bytes).unwrap();
        let error = opened.read(FILES[1].0, 5000).unwrap_err().to_string();
        assert!(error.contains("damaged"), "{error}");

        // Files that share their bytes.
        let mut bytes = archive();
        let length = bytes.len() as u32;
        let (first, second) = (directory_entry(&bytes, 0), directory_entry(&bytes, 1));
        bytes[first + 10..first + 12].copy_from_slice(&DEFLATED.to_le_bytes());
        for at in [first + 20, second + 20] {
            bytes[at..at + 4].copy_from_slice(&(length * 2 / 3).to_le_bytes());
        }
        let local = u32_at(&bytes, first + 42).unwrap();
        bytes[second + 42..second + 46].copy_from_slice(&local.to_le_bytes());
        assert!(refusal(&bytes).contains("overlap"));

        let few = Limits {
            files: 2,
            ..Limits::default()
        };
        let bytes = archive();
        let error = Archive::open("a", &bytes, &few).unwrap_err().to_string();
        assert!(error.contains("too many files"), "{error}");
        let mut builder = Builder::new(few);
        builder.add("a", b"").unwrap();
        builder.add("b", b"").unwrap();
        assert!(builder.add("c", b"").is_err());
    }

    #[test]
    fn a_damaged_archive_is_an_error_wherever_it_is_cut_or_changed() {
        let bytes = archive();
        for length in 0..bytes.len() {
            assert!(open(&bytes[..length]).is_err(), "cut to {length}");
        }
        for at in 0..bytes.len() {
            let mut bytes = bytes.clone();
            bytes[at] ^= 0xff;
            // It may still be an archive; reading it must not panic.
            if let Ok(archive) = open(&bytes) {
                for entry in archive.entries() {
                    let _ = archive.read(&entry.name, 5000);
                }
            }
        }
    }

    #[test]
    fn two_files_of_one_name_are_refused() {
        let mut builder = Builder::default();
        builder.add("a.json", b"1").unwrap();
        builder.add("a.json", b"2").unwrap();
        assert!(refusal(&builder.finish()).contains("two files"));
    }
}
