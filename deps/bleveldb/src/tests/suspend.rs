//! Background compaction, suspended so that the database's files can be copied.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::TempDir;
use crate::DB;
use crate::options::{Options, ReadOptions, WriteOptions};

const DEADLINE: Duration = Duration::from_secs(60);
/// More than the memory LevelDB fills before it starts a new log.
const FULL_MEMTABLE: usize = 5 << 20;

fn open(dir: &Path) -> DB {
    let options = Options::new();
    options.create_if_missing(true);
    DB::open(dir, &options).unwrap()
}

fn key(n: usize) -> Vec<u8> {
    format!("key{n:08}").into_bytes()
}

/// 1 KiB that does not compress, different for every `n`.
fn value(n: usize) -> Vec<u8> {
    let mut state = n as u64 + 1;
    let mut word = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    };
    (0..128).flat_map(|_| word()).collect()
}

fn put(db: &DB, n: usize) {
    db.put(&key(n), &value(n), &WriteOptions::new()).unwrap();
}

fn assert_has(db: &DB, numbers: impl IntoIterator<Item = usize>) {
    for n in numbers {
        let stored = db.get(&key(n), &ReadOptions::new()).unwrap();
        assert!(stored == Some(value(n)), "key {n}");
    }
}

/// Every file with its contents, read as a backup reads them. Only the lock
/// may refuse.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let entries = std::fs::read_dir(dir).unwrap().map(Result::unwrap);
    entries
        .filter(|entry| entry.file_name() != "LOCK")
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            let bytes = std::fs::read(entry.path());
            (
                name.clone(),
                bytes.unwrap_or_else(|e| panic!("{name}: {e}")),
            )
        })
        .collect()
}

fn names(files: &BTreeMap<String, Vec<u8>>) -> Vec<&String> {
    files.keys().collect()
}

/// A lookup that finds nothing in the first file it looks in and goes on to a
/// second one is counted, and after 100 of those the first file is compacted.
#[test]
fn reads_change_no_file_while_compaction_is_suspended() {
    let dir = TempDir::new().unwrap();
    let db = open(dir.path());
    (0..2000).step_by(2).for_each(|n| put(&db, n));
    db.flush();
    (1..2000).step_by(200).for_each(|n| put(&db, n));
    // The next open puts what is in the log into a table of its own.
    drop(db);
    let db = open(dir.path());

    db.suspend_compaction();
    let before = files(dir.path());
    assert_has(&db, (200..1000).step_by(2));
    std::thread::sleep(Duration::from_millis(300));
    let after = files(dir.path());
    assert_eq!(names(&after), names(&before));
    assert!(after == before, "a file has other contents");

    // The reads did make a file due.
    db.resume_compaction();
    let started = Instant::now();
    // The manifest records every merge, one that renames no file as well.
    let mut manifest = before
        .iter()
        .filter(|(name, _)| name.starts_with("MANIFEST-"));
    let (manifest, bytes) = manifest.next().unwrap();
    while std::fs::metadata(dir.path().join(manifest))
        .is_ok_and(|file| file.len() == bytes.len() as u64)
    {
        assert!(started.elapsed() < DEADLINE, "nothing was due");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_has(&db, (0..2000).step_by(2));
}

/// The database is busy when it is suspended: a full memtable is being
/// written out, and tables are merged.
#[test]
fn suspending_waits_for_the_work_under_way() {
    let dir = TempDir::new().unwrap();
    let db = open(dir.path());
    let mut n = 0;
    for round in 0..8 {
        for _ in 0..FULL_MEMTABLE / 1024 + round * 100 {
            // Scattered, so that every table overlaps the ones before it.
            put(&db, n * 7919 % 100_003);
            n += 1;
        }
        db.suspend_compaction();
        let before = files(dir.path());
        std::thread::sleep(Duration::from_millis(60));
        let after = files(dir.path());
        assert_eq!(names(&after), names(&before), "round {round}");
        assert!(after == before, "round {round}: a file has other contents");
        db.resume_compaction();
    }
    assert_has(&db, (0..n).map(|n| n * 7919 % 100_003));
}

/// Writes go on into the current log, far past the size at which LevelDB
/// starts a new one, and the database catches up after the resume.
#[test]
fn a_suspended_database_takes_writes_and_catches_up() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().to_owned();
    let (done, finished) = mpsc::channel();
    // In a thread of its own: what this guards against is a write that waits
    // for ever.
    let writer = std::thread::spawn(move || {
        const EACH: usize = 3 * FULL_MEMTABLE / 1024;
        let db = open(&path);
        (0..1000).for_each(|n| put(&db, n));
        db.suspend_compaction();
        let before = files(&path);
        (1000..EACH).for_each(|n| put(&db, n));
        let after = files(&path);
        assert_eq!(names(&after), names(&before));
        let changed = before
            .iter()
            .filter(|(name, bytes)| after[*name] != **bytes);
        let changed: Vec<_> = changed.map(|(name, _)| name).collect();
        assert!(
            matches!(changed[..], [log] if log.ends_with(".log")),
            "{changed:?}"
        );
        assert_has(&db, 0..EACH);

        db.resume_compaction();
        (EACH..2 * EACH).for_each(|n| put(&db, n));
        db.flush();
        assert_has(&db, 0..2 * EACH);
        // Closing and flushing right after a resume wait for nothing either.
        db.suspend_compaction();
        db.resume_compaction();
        db.flush();
        db.suspend_compaction();
        drop(db);
        assert_has(&open(&path), 0..2 * EACH);
        done.send(()).unwrap();
    });
    let result = finished.recv_timeout(DEADLINE);
    assert!(
        result.is_ok() || writer.is_finished(),
        "a write or a close waits for ever"
    );
    writer.join().unwrap();
}
