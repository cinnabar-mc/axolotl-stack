//! The LevelDB databases of the world and of the players.
//!
//! LevelDB does not get over a write that failed, such as one on a full disk:
//!
//! - Its log goes on as if the failed record were there. Later writes succeed,
//!   but the next open looks for them in the wrong place and drops them without
//!   an error. They are lost if the server crashes before that log is replaced.
//! - After a failed compaction it refuses every write until it is opened again.
//!
//! So [`Database`] closes and opens a database after a failed write, before it
//! takes another one. Opening replays the log, which has everything that was
//! written before the failure.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bleveldb::{DB, Options, ReadOptions, WriteBatch, WriteOptions};
use parking_lot::{Mutex, RwLock};
use tracing::{info, warn};

use super::provider::{StorageError, StorageResult};

/// After an open that failed, the next one is tried this much later: a save
/// of a thousand chunks on a full disk must not try it a thousand times.
const RETRY: Duration = Duration::from_secs(1);
/// Free space an open needs, next to a copy of the log and the manifest.
const SPARE_BYTES: u64 = 1 << 20;

/// A database that several threads use at once.
pub(crate) struct Database {
    path: PathBuf,
    options: fn() -> Options,
    /// `None` when it could not be opened again; every use tries that anew.
    db: RwLock<Option<DB>>,
    /// Locked before `db`, for each write: none may follow a failed one.
    writes: Mutex<Writes>,
}

#[derive(Default)]
struct Writes {
    /// A write failed since the database was opened.
    failed: bool,
    /// When the database could not be opened again, and why.
    refused: Option<(Instant, String)>,
    /// See [`Database::hold`].
    held: bool,
}

impl Database {
    /// Opens or creates the database in the directory `path`.
    pub fn open(path: &Path, options: fn() -> Options) -> StorageResult<Self> {
        std::fs::create_dir_all(path)
            .map_err(|e| StorageError::Database(format!("Failed to create directory: {e}")))?;
        let db = DB::open(path, &options()).map_err(StorageError::Database)?;
        Ok(Self {
            path: path.to_owned(),
            options,
            db: RwLock::new(Some(db)),
            writes: Mutex::default(),
        })
    }

    /// Runs `read` on the database. It must not use this handle itself.
    pub fn read<T>(&self, read: impl FnOnce(&DB) -> StorageResult<T>) -> StorageResult<T> {
        if let Some(db) = &*self.db.read() {
            return read(db);
        }
        self.reopen(&mut self.writes.lock())?;
        match &*self.db.read() {
            Some(db) => read(db),
            None => Err(StorageError::Database("the database is closed".into())),
        }
    }

    /// The value stored under `key`.
    pub fn get(&self, key: &[u8]) -> StorageResult<Option<Vec<u8>>> {
        self.read(|db| {
            db.get(key, &ReadOptions::new())
                .map_err(StorageError::Database)
        })
    }

    /// Writes `batch`, all of it or nothing. After a failure the database is
    /// opened again and the batch tried once more.
    pub fn write(&self, batch: &WriteBatch) -> StorageResult<()> {
        let mut writes = self.writes.lock();
        if !writes.failed {
            let Err(error) = self.try_write(batch) else {
                return Ok(());
            };
            writes.failed = true;
            warn!(
                path = %self.path.display(),
                %error,
                "A database write failed; the database is opened again before the next one"
            );
        }
        self.reopen(&mut writes)?;
        self.try_write(batch).inspect_err(|_| writes.failed = true)
    }

    /// Syncs the current write-ahead log to disk without compacting the database.
    pub fn sync(&self) -> StorageResult<()> {
        let mut writes = self.writes.lock();
        if !writes.failed {
            let Err(error) = self.try_sync() else {
                return Ok(());
            };
            writes.failed = true;
            warn!(
                path = %self.path.display(),
                %error,
                "A database sync failed; the database is opened again before the next write"
            );
        }
        self.reopen(&mut writes)?;
        self.try_sync().inspect_err(|_| writes.failed = true)
    }

    fn try_sync(&self) -> StorageResult<()> {
        let batch = WriteBatch::new();
        let options = WriteOptions::new();
        options.sync(true);
        match &*self.db.read() {
            Some(db) => batch.write(db, &options).map_err(StorageError::Database),
            None => Err(StorageError::Database("the database is closed".into())),
        }
    }

    fn try_write(&self, batch: &WriteBatch) -> StorageResult<()> {
        match &*self.db.read() {
            Some(db) => batch
                .write(db, &WriteOptions::new())
                .map_err(StorageError::Database),
            None => Err(StorageError::Database("the database is closed".into())),
        }
    }

    /// Opens the database again if a write failed since it was opened.
    fn reopen(&self, writes: &mut Writes) -> StorageResult<()> {
        if !writes.failed {
            return Ok(());
        }
        if writes.held {
            return Err(StorageError::Database(
                "a write failed, and the files are held for a backup".into(),
            ));
        }
        if let Some((tried, why)) = &writes.refused
            && tried.elapsed() < RETRY
        {
            return Err(StorageError::Database(why.clone()));
        }
        let opened = self.check_space().and_then(|()| {
            let mut db = self.db.write();
            // The old handle has the lock on the files.
            drop(db.take());
            *db = Some(DB::open(&self.path, &(self.options)())?);
            Ok(())
        });
        match opened {
            Ok(()) => {
                *writes = Writes::default();
                info!(path = %self.path.display(), "The database takes writes again");
                Ok(())
            }
            Err(why) => {
                writes.refused = Some((Instant::now(), why.clone()));
                Err(StorageError::Database(why))
            }
        }
    }

    /// Whether the disk has room for an open, which turns the log into tables.
    /// One that fails for want of it would leave nothing to read from.
    fn check_space(&self) -> Result<(), String> {
        let check = || -> std::io::Result<()> {
            let mut needed = SPARE_BYTES;
            for entry in std::fs::read_dir(&self.path)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.ends_with(".log") || name.starts_with("MANIFEST-") {
                    needed += std::fs::metadata(entry.path())?.len();
                }
            }
            let probe = self.path.join("space-probe");
            let written = std::fs::File::create(&probe).and_then(|mut file| {
                std::io::copy(&mut std::io::repeat(0xa5).take(needed), &mut file)?;
                file.sync_all()
            });
            let _ = std::fs::remove_file(&probe);
            written
        };
        check().map_err(|e| format!("cannot open the database again: {e}"))
    }

    /// Keeps the database's files as they are until [`Self::release`]: waits
    /// for LevelDB's background work and lets none start, not even for reads.
    pub fn hold(&self) -> StorageResult<()> {
        let mut writes = self.writes.lock();
        self.reopen(&mut writes)?;
        if let Some(db) = &*self.db.read() {
            db.suspend_compaction();
            writes.held = true;
        }
        Ok(())
    }

    /// Ends a [`Self::hold`], if there is one.
    pub fn release(&self) {
        let mut writes = self.writes.lock();
        if std::mem::take(&mut writes.held)
            && let Some(db) = &*self.db.read()
        {
            db.resume_compaction();
        }
    }

    /// Compacts the whole database. Fails during a [`Self::hold`], whose end
    /// it would wait for.
    pub fn compact(&self) -> StorageResult<()> {
        let mut writes = self.writes.lock();
        if writes.held {
            return Err(StorageError::Database(
                "the files are held for a backup".into(),
            ));
        }
        self.reopen(&mut writes)?;
        if let Some(db) = &*self.db.read() {
            db.flush();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        let options = Options::new();
        options.create_if_missing(true);
        options
    }

    fn key(n: u32) -> Vec<u8> {
        n.to_be_bytes().to_vec()
    }

    /// 64 KiB that do not compress, different for every `n`.
    fn value(n: u32) -> Vec<u8> {
        let mut state = u64::from(n) + 1;
        let mut word = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()
        };
        (0..8192).flat_map(|_| word()).collect()
    }

    fn write(db: &Database, n: u32) -> StorageResult<()> {
        let mut batch = WriteBatch::new();
        batch.put(&key(n), &value(n));
        db.write(&batch)
    }

    /// Lets no new file of these kinds appear: a directory has the name of
    /// each one LevelDB would make next. To LevelDB that is a full disk.
    fn fill_disk(path: &Path, kinds: &[&str]) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(path).unwrap().map(Result::unwrap);
        let numbers = entries.filter_map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            name.trim_start_matches("MANIFEST-")
                .split('.')
                .next()?
                .parse::<u32>()
                .ok()
        });
        let last = numbers.max().unwrap();
        let names = (last + 1..last + 200).flat_map(|n| kinds.iter().map(move |k| (n, k)));
        names
            .map(|(n, kind)| path.join(format!("{n:06}.{kind}")))
            .inspect(|name| std::fs::create_dir(name).unwrap())
            .collect()
    }

    fn free_disk(blocked: Vec<PathBuf>) {
        for name in blocked {
            std::fs::remove_dir(name).unwrap();
        }
    }

    /// Writes until the disk is "full" and then "free" again. Whatever was
    /// reported as written is there, and after a kill as well.
    fn outlives_a_full_disk(kinds: &[&str]) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path(), options).unwrap();
        let mut written = Vec::new();
        for n in 0..10 {
            write(&db, n).unwrap();
            written.push(n);
        }
        let blocked = fill_disk(dir.path(), kinds);
        let mut n = 10;
        let error = loop {
            assert!(n < 1000, "no write fails");
            match write(&db, n) {
                Ok(()) => written.push(n),
                Err(error) => break error,
            }
            n += 1;
        };
        assert!(matches!(error, StorageError::Database(_)), "{error}");
        // Nobody may take a chunk that cannot be read for one that is not there.
        match db.get(&key(0)) {
            Ok(stored) => assert!(stored == Some(value(0))),
            Err(error) => assert!(matches!(error, StorageError::Database(_))),
        }
        assert!(write(&db, n).is_err(), "still full");

        free_disk(blocked);
        let started = Instant::now();
        while write(&db, n).is_err() {
            assert!(started.elapsed() < 30 * RETRY, "it never recovers");
            std::thread::sleep(Duration::from_millis(50));
        }
        for n in n..n + 200 {
            write(&db, n).unwrap();
            written.push(n);
        }
        let intact = |db: &Database| {
            for &n in &written {
                assert!(db.get(&key(n)).unwrap() == Some(value(n)), "{n} is lost");
            }
        };
        intact(&db);
        // The files as a kill leaves them, held only so that they can be copied.
        db.hold().unwrap();
        let killed = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(dir.path()).unwrap().map(Result::unwrap) {
            if entry.file_name() != "LOCK" {
                std::fs::copy(entry.path(), killed.path().join(entry.file_name())).unwrap();
            }
        }
        intact(&Database::open(killed.path(), options).unwrap());
        assert!(!dir.path().join("space-probe").exists());
    }

    /// The memory cannot be written to a table: LevelDB would refuse every
    /// write from then on.
    #[test]
    fn a_failed_compaction_does_not_end_all_writes() {
        outlives_a_full_disk(&["ldb"]);
    }

    /// The next log cannot be made. LevelDB gets over that by itself, and
    /// opening it again must lose nothing either.
    #[test]
    fn a_failed_log_is_followed_by_a_new_one() {
        outlives_a_full_disk(&["log", "ldb"]);
    }

    #[test]
    fn a_held_database_takes_writes_but_no_compaction() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path(), options).unwrap();
        db.hold().unwrap();
        for n in 0..200 {
            write(&db, n).unwrap();
        }
        assert!(db.compact().is_err(), "it would wait for the release");
        db.release();
        db.release();
        db.compact().unwrap();
        for n in 0..200 {
            assert!(db.get(&key(n)).unwrap() == Some(value(n)), "{n}");
        }
    }
}
