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
        self.write_with(batch, &WriteOptions::new())
    }

    /// [`Self::write`] that is on the disk when it returns, also after a power cut.
    pub fn write_to_disk(&self, batch: &WriteBatch) -> StorageResult<()> {
        let options = WriteOptions::new();
        options.sync(true);
        self.write_with(batch, &options)
    }

    fn write_with(&self, batch: &WriteBatch, options: &WriteOptions) -> StorageResult<()> {
        let mut writes = self.writes.lock();
        if !writes.failed {
            let Err(error) = self.try_write(batch, options) else {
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
        self.try_write(batch, options)
            .inspect_err(|_| writes.failed = true)
    }

    /// Syncs all acknowledged writes to disk without compacting the whole database.
    ///
    /// Drains any in-flight immutable memtable compaction (whose L0 table and
    /// manifest are synced before clearing) and suspends compaction across the
    /// synchronous empty write so `MakeRoomForWrite` cannot rotate the active
    /// WAL without syncing it when the memtable is full.
    pub fn sync(&self) -> StorageResult<()> {
        let mut writes = self.writes.lock();
        if !writes.failed {
            let Err(error) = self.try_sync(writes.held) else {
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
        self.try_sync(writes.held)
            .inspect_err(|_| writes.failed = true)
    }

    fn try_sync(&self, held: bool) -> StorageResult<()> {
        let batch = WriteBatch::new();
        let options = WriteOptions::new();
        options.sync(true);
        match &*self.db.read() {
            Some(db) => {
                if !held {
                    db.suspend_compaction();
                }
                let result = batch.write(db, &options).map_err(StorageError::Database);
                if !held {
                    db.resume_compaction();
                }
                result
            }
            None => Err(StorageError::Database("the database is closed".into())),
        }
    }

    fn try_write(&self, batch: &WriteBatch, options: &WriteOptions) -> StorageResult<()> {
        match &*self.db.read() {
            Some(db) => batch.write(db, options).map_err(StorageError::Database),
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

/// Every write in the logs of the database in `path`, in order: its key and the length of
/// its value, `None` for a deletion. LevelDB appends each batch to its log before a table
/// has it.
#[cfg(test)]
pub(crate) fn logged_writes(path: &Path) -> Vec<(Vec<u8>, Option<usize>)> {
    /// A log is made of blocks of this size, and a record never starts in the last six
    /// bytes of one.
    const BLOCK: usize = 32 * 1024;
    const HEADER: usize = 7;
    fn length(bytes: &mut &[u8]) -> usize {
        let mut value = 0;
        for shift in (0..).step_by(7) {
            let byte = bytes[0];
            *bytes = &bytes[1..];
            value |= usize::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                break;
            }
        }
        value
    }
    fn slice<'a>(bytes: &mut &'a [u8]) -> &'a [u8] {
        let length = length(bytes);
        let (slice, rest) = bytes.split_at(length);
        *bytes = rest;
        slice
    }
    let entries = std::fs::read_dir(path).unwrap().map(Result::unwrap);
    let mut logs: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    logs.retain(|file| file.extension().is_some_and(|kind| kind == "log"));
    logs.sort();
    let mut writes = Vec::new();
    for log in logs {
        let mut batch = Vec::new();
        for block in std::fs::read(log).unwrap().chunks(BLOCK) {
            let mut rest = block;
            while rest.len() >= HEADER {
                let size = usize::from(u16::from_le_bytes([rest[4], rest[5]]));
                // A whole batch, or the first, a middle or the last part of one.
                let kind = rest[6];
                if kind == 0 {
                    break;
                }
                batch.extend_from_slice(&rest[HEADER..HEADER + size]);
                rest = &rest[HEADER + size..];
                if !matches!(kind, 1 | 4) {
                    continue;
                }
                // The sequence number and the count come first.
                let mut operations = &batch[12..];
                while let Some((&put, after)) = operations.split_first() {
                    operations = after;
                    let key = slice(&mut operations).to_vec();
                    let value = (put == 1).then(|| slice(&mut operations).len());
                    writes.push((key, value));
                }
                batch.clear();
            }
        }
    }
    writes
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

    /// When `mem_` exceeds `write_buffer_size` right before `sync()`, syncing
    /// must fsync the current WAL in place rather than rotating `logfile_`
    /// without syncing the outgoing WAL, and any prior `imm_` must finish
    /// flushing before `sync()` returns.
    #[test]
    fn sync_does_not_rotate_full_memtable_wal_without_syncing() {
        let log_files = |dir: &Path| -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(Result::unwrap)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".log"))
                .collect();
            names.sort();
            names
        };

        // Case 1: Fill `mem_` just past LevelDB'''s 4 MiB default write_buffer_size
        // (64 * 64 KiB + skip-list overhead > 4 MiB, without having rotated yet).
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path(), options).unwrap();
        for n in 0..64 {
            write(&db, n).unwrap();
        }
        let logs_before = log_files(dir.path());
        assert_eq!(
            logs_before.len(),
            1,
            "expected a single active WAL before sync"
        );

        db.sync().unwrap();

        let logs_after = log_files(dir.path());
        assert_eq!(
            logs_after, logs_before,
            "sync() must not trigger WAL rotation (which closes the outgoing WAL without fsync)"
        );

        // Simulate instant power loss right after sync(): hold & copy files,
        // then reopen and verify every single record is present.
        db.hold().unwrap();
        let copy = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(dir.path()).unwrap().map(Result::unwrap) {
            if entry.file_name() != "LOCK" {
                std::fs::copy(entry.path(), copy.path().join(entry.file_name())).unwrap();
            }
        }
        db.release();
        drop(db);

        let reopened = Database::open(copy.path(), options).unwrap();
        for n in 0..64 {
            assert_eq!(reopened.get(&key(n)).unwrap(), Some(value(n)), "key {n}");
        }

        // Case 2: Write well past `write_buffer_size` (triggering at least one
        // `imm_` rotation) and immediately sync; every record survives reopen.
        let dir2 = tempfile::tempdir().unwrap();
        let db2 = Database::open(dir2.path(), options).unwrap();
        for n in 0..140 {
            write(&db2, n).unwrap();
        }
        db2.sync().unwrap();
        drop(db2);

        let reopened2 = Database::open(dir2.path(), options).unwrap();
        for n in 0..140 {
            assert_eq!(reopened2.get(&key(n)).unwrap(), Some(value(n)), "key {n}");
        }
    }
}
