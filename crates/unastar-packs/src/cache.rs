//! What a server derives from its inputs, kept on disk so that the next start need not.
//!
//! The cache only saves time. A file that is missing, damaged, too large, of another version or
//! made from other inputs is a miss, and one that cannot be written is not an error.
//!
//! | bytes | field |
//! |---|---|
//! | 8 | magic |
//! | 32 | the [`Key`]: everything the payload follows from |
//! | 32 | SHA-256 of the payload |
//! | rest | payload |

use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

/// Its last byte is the version of the format.
const MAGIC: [u8; 8] = *b"UNASTAR\x01";
const HEADER_BYTES: usize = 8 + 32 + 32;

/// Collects what a payload follows from. Equal parts in the same order make equal keys.
#[derive(Clone, Default)]
pub struct Key(Sha256);

impl Key {
    /// A key for payloads made by code that `made_by` names or numbers.
    pub fn new(made_by: &str) -> Self {
        Self::default().with(made_by)
    }

    /// Adds a part. Its length is in the key too, so parts cannot run into each other.
    pub fn with(mut self, part: impl AsRef<[u8]>) -> Self {
        let part = part.as_ref();
        self.0.update((part.len() as u64).to_le_bytes());
        self.0.update(part);
        self
    }

    /// Adds which file lies at `path` and when it last changed, but not its contents.
    pub fn with_file(self, path: &Path) -> io::Result<Self> {
        let path = path.canonicalize()?;
        let meta = path.metadata()?;
        let changed = meta.modified()?.duration_since(UNIX_EPOCH);
        let changed = changed.unwrap_or_default().as_nanos();
        let key = self
            .with(path.as_os_str().as_encoded_bytes())
            .with(meta.len().to_le_bytes())
            .with(changed.to_le_bytes());
        // Unlike the time above, nobody can set these back.
        #[cfg(unix)]
        let key = {
            use std::os::unix::fs::MetadataExt;
            key.with(meta.ino().to_le_bytes())
                .with(meta.ctime().to_le_bytes())
                .with(meta.ctime_nsec().to_le_bytes())
        };
        Ok(key)
    }

    /// Adds the running program, for payloads that follow from much of its code.
    pub fn with_program(self) -> io::Result<Self> {
        self.with_file(&std::env::current_exe()?)
    }

    pub fn digest(&self) -> [u8; 32] {
        self.0.clone().finalize().into()
    }
}

/// A payload that is not on disk yet.
#[derive(Debug)]
struct Waiting {
    kind: &'static str,
    key: [u8; 32],
    payload: Vec<u8>,
}

/// A folder with one file for each kind of payload.
#[derive(Debug)]
pub struct Cache {
    folder: PathBuf,
    waiting: Mutex<Vec<Waiting>>,
}

impl Cache {
    /// Nothing is created until [`Self::write`] has something to write.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            waiting: Mutex::default(),
        }
    }

    /// The payload of `kind` made for exactly `key`, if it is whole and at most `most` bytes.
    pub fn read(&self, kind: &str, key: &Key, most: usize) -> Option<Vec<u8>> {
        let path = self.folder.join(kind);
        // Opening something else, such as a pipe, could wait forever.
        if !path.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        let limit = (HEADER_BYTES + most) as u64 + 1;
        File::open(path)
            .ok()?
            .take(limit)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() < HEADER_BYTES || bytes.len() as u64 == limit {
            return None;
        }
        let payload = bytes.split_off(HEADER_BYTES);
        let whole = header(key.digest(), &payload) == bytes[..];
        whole.then_some(payload)
    }

    /// Hands over the payload of `kind`. It is on disk after [`Self::write`].
    pub fn keep(&self, kind: &'static str, key: &Key, payload: Vec<u8>) {
        let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let key = key.digest();
        waiting.push(Waiting { kind, key, payload });
    }

    /// Writes what was handed over. A reader sees an old file or a new one, never a part. One
    /// payload that fails does not keep the others back; the first error is returned.
    pub fn write(&self) -> io::Result<()> {
        let waiting = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(|e| e.into_inner()));
        if waiting.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.folder)?;
        let written: Vec<_> = waiting.iter().map(|next| self.replace(next)).collect();
        written.into_iter().collect()
    }

    fn replace(&self, Waiting { kind, key, payload }: &Waiting) -> io::Result<()> {
        // Servers in containers can share the folder and their process id, so names are random.
        let names = std::iter::repeat_with(|| RandomState::new().hash_one(kind)).take(16);
        let (part, mut file) = create_part(&self.folder, kind, names)?;
        let written = file
            .write_all(&header(*key, payload))
            .and_then(|()| file.write_all(payload));
        drop(file);
        let written = written.and_then(|()| fs::rename(&part, self.folder.join(kind)));
        if written.is_err() {
            let _ = fs::remove_file(&part);
        }
        written
    }
}

/// A new file under the first of `names` that is free. Files that exist are another writer's.
fn create_part(
    folder: &Path,
    kind: &str,
    names: impl IntoIterator<Item = u64>,
) -> io::Result<(PathBuf, File)> {
    let mut taken = io::ErrorKind::AlreadyExists.into();
    for name in names {
        let part = folder.join(format!("{kind}.{name:016x}.part"));
        match OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(file) => return Ok((part, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => taken = error,
            Err(error) => return Err(error),
        }
    }
    Err(taken)
}

fn header(key: [u8; 32], payload: &[u8]) -> [u8; HEADER_BYTES] {
    let mut header = [0; HEADER_BYTES];
    header[..8].copy_from_slice(&MAGIC);
    header[8..40].copy_from_slice(&key);
    header[40..].copy_from_slice(&Sha256::digest(payload));
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIND: &str = "probe";

    fn stored(folder: &Path) -> (Cache, Key) {
        let cache = Cache::new(folder);
        let key = Key::new("test 1").with("input");
        cache.keep(KIND, &key, b"payload".to_vec());
        cache.write().unwrap();
        (cache, key)
    }

    #[test]
    fn a_payload_comes_back_for_its_own_key_only() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("not/there/yet");
        let (cache, key) = stored(&folder);
        assert_eq!(cache.read(KIND, &key, 7).unwrap(), b"payload");
        assert_eq!(cache.read(KIND, &key, 6), None, "larger than asked for");
        assert_eq!(cache.read("other", &key, 7), None);
        for other in [
            Key::new("test 2").with("input"),
            Key::new("test 1").with("inputs"),
            Key::new("test 1").with("in").with("put"),
        ] {
            assert_eq!(cache.read(KIND, &other, 7), None);
        }
        assert_eq!(folder.read_dir().unwrap().count(), 1, "no parts are left");
    }

    #[test]
    fn nothing_is_created_before_something_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().join("cache"));
        assert_eq!(cache.read(KIND, &Key::new("test"), 10), None);
        cache.write().unwrap();
        assert!(dir.path().read_dir().unwrap().next().is_none());
        cache.keep(KIND, &Key::new("test"), Vec::new());
        assert!(dir.path().read_dir().unwrap().next().is_none());
        cache.write().unwrap();
        assert_eq!(cache.read(KIND, &Key::new("test"), 0).unwrap(), b"");
    }

    #[test]
    fn a_file_that_is_cut_or_changed_anywhere_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let (cache, key) = stored(dir.path());
        let path = dir.path().join(KIND);
        let good = fs::read(&path).unwrap();
        for length in 0..good.len() {
            fs::write(&path, &good[..length]).unwrap();
            assert_eq!(cache.read(KIND, &key, 100), None, "cut to {length}");
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 1;
            fs::write(&path, bad).unwrap();
            assert_eq!(cache.read(KIND, &key, 100), None, "changed at {at}");
        }
        fs::write(&path, [&good[..], b"more"].concat()).unwrap();
        assert_eq!(cache.read(KIND, &key, 100), None);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(cache.read(KIND, &key, 100), None, "a folder");
    }

    #[test]
    fn a_file_key_follows_every_change_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input");
        let key = || Key::new("test").with_file(&path).map(|key| key.digest());
        assert!(key().is_err(), "there is no file yet");
        fs::write(&path, "one").unwrap();
        let first = key().unwrap();
        assert_eq!(key().unwrap(), first);
        // The same length, and the old time put back.
        let modified = path.metadata().unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, "two").unwrap();
        let second = key().unwrap();
        assert_ne!(second, first);
        #[cfg(unix)]
        {
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(modified).unwrap();
            assert_ne!(key().unwrap(), first);
        }
        #[cfg(not(unix))]
        let _ = modified;
    }

    /// Two servers in containers have the same process id, so a name can be taken.
    #[test]
    fn the_part_of_another_writer_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let theirs = dir.path().join(format!("{KIND}.{:016x}.part", 7));
        fs::write(&theirs, "half written").unwrap();
        let (ours, _) = create_part(dir.path(), KIND, [7, 7, 8]).unwrap();
        assert_ne!(ours, theirs);
        let taken = create_part(dir.path(), KIND, [7, 8]).unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&theirs).unwrap(), b"half written");
        assert!(ours.exists());
    }

    #[test]
    fn one_payload_that_fails_does_not_keep_the_others_back() {
        let dir = tempfile::tempdir().unwrap();
        // A file cannot take the place of a folder.
        fs::create_dir_all(dir.path().join("blocked/full")).unwrap();
        let cache = Cache::new(dir.path());
        let key = Key::new("test");
        cache.keep("blocked", &key, b"one".to_vec());
        cache.keep(KIND, &key, b"two".to_vec());
        assert!(cache.write().is_err());
        assert_eq!(cache.read(KIND, &key, 3).unwrap(), b"two");
        assert_eq!(dir.path().read_dir().unwrap().count(), 2, "no parts");
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_reported_and_harmless() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "in the way").unwrap();
        let cache = Cache::new(file.join("cache"));
        let key = Key::new("test");
        cache.keep(KIND, &key, b"payload".to_vec());
        assert!(cache.write().is_err());
        assert_eq!(cache.read(KIND, &key, 100), None);
        assert_eq!(fs::read(file).unwrap(), b"in the way");
    }
}
