//! BlazeDB world provider - high-performance storage with spatial indexing.
//!
//! Features:
//! - Z-Order (Morton) encoding for spatial locality
//! - Append-only data file for high write throughput
//! - Sharded LRU cache for O(1) reads
//! - Async background writes via tokio channel
//! - LZ4 compression for efficient storage

use async_trait::async_trait;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info, warn};

use super::cache::ShardedCache;
use super::morton;
use super::provider::{ChunkColumn, StorageError, StorageResult, StoredActor, WorldProvider};
use crate::item::nbt::without_storage_keys;
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::pending_ticks::{self, PendingTicks, Rest};
use crate::world::{Chunk, ChunkPos, WorldBounds, known_structures};

/// Magic bytes at start of each chunk entry.
const MAGIC: &[u8; 4] = b"BLAZ";
const ENTRY_HEADER_LEN: usize = 24;
const ENTRY_DATA_PREFIX_LEN: usize = 4;
const MIN_ENTRY_SIZE: u32 = (ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN) as u32;

/// The index file: this, a CRC32 of the rest, then per column its Morton code,
/// offset and size. Older files hold only the columns; a build that knows only
/// those rebuilds its index from the data file.
const INDEX_MAGIC: &[u8; 4] = b"BLZI";
const INDEX_ENTRY_LEN: usize = 20;
/// More bytes than this behind the last whole entry are not one unfinished
/// write.
const MAX_UNFINISHED_ENTRY: u64 = 64 << 20;

/// Version 7 appends what waits beyond those two records (`pending_ticks::Rest`), the
/// same way.
/// Version 6 appends the two records of waiting ticks (`world::chunk::pending_ticks`),
/// each behind its length, 0 when nothing waits.
/// Version 5 appends the length and the record of the structures that reach into
/// the chunk (`world::known_structures`), length 0 when they are not known.
/// Version 4 appends the chunk's actors: count, then per actor its unique ID,
/// NBT length and fixed-LE actor NBT.
/// Version 3 appends length-prefixed concatenated fixed-LE block-entity NBT.
/// Version 2 stores Data3D biomes; version 1's network biomes are skipped.
const FORMAT_VERSION: u8 = 7;

/// First format version carrying block entities.
const BLOCK_ENTITIES_VERSION: u8 = 3;
/// First format version carrying actors.
const ACTORS_VERSION: u8 = 4;
/// First format version carrying structures.
const STRUCTURES_VERSION: u8 = 5;
/// First format version carrying waiting ticks.
const PENDING_TICKS_VERSION: u8 = 6;
/// First format version carrying the waiting ticks beyond them.
const MORE_TICKS_VERSION: u8 = 7;

/// First format version whose biome field is a Data3D value.
const DATA3D_BIOMES_VERSION: u8 = 2;

/// Compression types.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None = 0,
    Lz4 = 1,
}

/// Index entry for a chunk in the data file.
#[derive(Debug, Clone, Copy)]
struct IndexEntry {
    offset: u64,
    size: u32,
}

/// Configuration for BlazeDB.
#[derive(Debug, Clone)]
pub struct BlazeConfig {
    /// Maximum cached chunk columns (default: 512). The server passes
    /// `world.blazedb_cache_chunks` instead, which defaults to 4096.
    pub cache_capacity: usize,
    /// Compression type (default: LZ4)
    pub compression: Compression,
    /// Flush interval in milliseconds (default: 100)
    pub flush_interval_ms: u64,
}

impl Default for BlazeConfig {
    fn default() -> Self {
        Self {
            cache_capacity: 512,
            compression: Compression::Lz4,
            flush_interval_ms: DEFAULT_FLUSH_MS,
        }
    }
}

/// One batch in the worker and at most one more queued behind it.
const MAX_BATCH_WRITES: usize = 64;
const MAX_BATCH_BYTES: usize = 4 << 20;
const DEFAULT_FLUSH_MS: u64 = 100;

/// Write request for the background worker.
struct WriteRequest {
    morton: u64,
    data: Vec<u8>,
    x: i32,
    z: i32,
    dim: i32,
}

enum WriteCommand {
    Save(WriteRequest),
    Flush(oneshot::Sender<StorageResult<()>>),
    Close(oneshot::Sender<StorageResult<()>>),
}

/// Concurrent closers need their own error, including the original OS code when available.
fn copy_close_error(error: &StorageError) -> StorageError {
    use std::io::Error;
    match error {
        StorageError::Io(e) => StorageError::Io(match e.raw_os_error() {
            Some(code) => Error::from_raw_os_error(code),
            None => Error::new(e.kind(), e.to_string()),
        }),
        StorageError::Database(s) => StorageError::Database(s.clone()),
        StorageError::Serialization(s) => StorageError::Serialization(s.clone()),
        StorageError::Deserialization(s) => StorageError::Deserialization(s.clone()),
        StorageError::NotFound => StorageError::NotFound,
    }
}

/// BlazeDB world provider.
pub struct BlazeDBProvider {
    /// Path to the database directory.
    path: PathBuf,
    /// Data file (append-only).
    data_file: Arc<Mutex<File>>,
    /// Current write offset.
    write_offset: AtomicU64,
    /// Spatial index: Morton code -> (offset, size).
    index: RwLock<HashMap<u64, IndexEntry>>,
    /// The write offset up to which the index file covers the data file;
    /// `u64::MAX`: the file has to be written.
    indexed: AtomicU64,
    /// Sharded LRU cache.
    cache: ShardedCache,
    /// Configuration.
    config: BlazeConfig,
    /// Write channel sender (for async writes).
    write_tx: mpsc::Sender<WriteCommand>,
    write_failed: AtomicBool, // Refuse new saves until the failed batch reaches disk.
}

impl BlazeDBProvider {
    /// The database directory (level records keep a side file there).
    pub(crate) fn directory(&self) -> &Path {
        &self.path
    }

    /// Open or create a BlazeDB database.
    ///
    /// # Arguments
    /// * `path` - Path to the database directory
    /// * `config` - Optional configuration (uses defaults if None)
    pub fn open<P: AsRef<Path>>(path: P, config: Option<BlazeConfig>) -> StorageResult<Arc<Self>> {
        let path = path.as_ref().to_path_buf();
        let config = config.unwrap_or_default();

        // Ensure directory exists
        std::fs::create_dir_all(&path).map_err(StorageError::Io)?;

        let data_path = path.join("chunks.dat");
        let index_path = path.join("index.dat");

        // Open or create data file
        let data_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&data_path)
            .map_err(StorageError::Io)?;

        let file_len = data_file.metadata().map_err(StorageError::Io)?.len();

        // A chunk the index does not name is generated anew, so an index that
        // is not what was written is made again from the data file.
        let mut index = HashMap::new();
        if index_path.exists() {
            match Self::load_index(&index_path) {
                Ok(loaded) => index = loaded,
                Err(e) => warn!("Failed to load index, rebuilding: {}", e),
            }
            if !Self::repair_legacy_index_sizes(&data_file, &mut index)? {
                warn!("The BlazeDB index does not fit the data file, rebuilding");
                index.clear();
            }
        }
        let covered = index
            .values()
            .map(|entry| entry.offset + u64::from(entry.size))
            .max()
            .unwrap_or(0);
        let write_offset = match Self::scan_entries(&data_file, covered, &mut index) {
            Ok(end) => end,
            // Behind the index are only writes no flush finished. The ones up
            // to the damage are found again; the rest stays where it is.
            Err(e) if covered > 0 => {
                warn!("Ignoring what follows the last flush of BlazeDB: {}", e);
                file_len
            }
            Err(e) => return Err(e),
        };
        if write_offset < file_len {
            warn!(
                "Cutting off a BlazeDB write that never finished: {} bytes",
                file_len - write_offset
            );
            data_file.set_len(write_offset).map_err(StorageError::Io)?;
        }

        info!(
            "BlazeDB opened: {} chunks in index, {} bytes on disk",
            index.len(),
            write_offset
        );

        // Create cache
        let cache = ShardedCache::new(config.cache_capacity);

        // Create write channel
        let (write_tx, write_rx) = mpsc::channel(MAX_BATCH_WRITES);

        let provider = Arc::new(Self {
            path,
            data_file: Arc::new(Mutex::new(data_file)),
            write_offset: AtomicU64::new(write_offset),
            index: RwLock::new(index),
            indexed: AtomicU64::new(if covered > 0 && covered == write_offset {
                covered
            } else {
                u64::MAX
            }),
            cache,
            config,
            write_tx,
            write_failed: AtomicBool::new(false),
        });

        // Start background write worker
        let worker_provider = provider.clone();
        tokio::spawn(async move {
            Self::write_worker(worker_provider, write_rx).await;
        });

        Ok(provider)
    }

    /// Load index from file.
    fn load_index(path: &Path) -> StorageResult<HashMap<u64, IndexEntry>> {
        let mut file = File::open(path).map_err(StorageError::Io)?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(StorageError::Io)?;
        let damaged = |what: &str| StorageError::Deserialization(format!("{what} BlazeDB index"));
        let entries = match data.strip_prefix(INDEX_MAGIC) {
            Some(rest) => {
                let (crc, entries) = rest
                    .split_at_checked(4)
                    .ok_or_else(|| damaged("Truncated"))?;
                if crc32fast::hash(entries).to_le_bytes() != crc {
                    return Err(damaged("Damaged"));
                }
                entries
            }
            None => &data[..],
        };
        if !entries.len().is_multiple_of(INDEX_ENTRY_LEN) {
            return Err(damaged("Truncated"));
        }

        let mut index = HashMap::new();
        for entry in entries.chunks_exact(INDEX_ENTRY_LEN) {
            let morton = u64::from_le_bytes(entry[..8].try_into().unwrap());
            let offset = u64::from_le_bytes(entry[8..16].try_into().unwrap());
            let size = u32::from_le_bytes(entry[16..].try_into().unwrap());
            index.insert(morton, IndexEntry { offset, size });
        }

        Ok(index)
    }

    /// Adds the entries of the data file from `start` on, which must be where
    /// one begins, to `index`; the later of two entries of a column wins.
    /// Returns where the last whole entry ends: behind it can be a part of one,
    /// whose write a kill cut short. From the start of the file a damaged
    /// payload is indexed, so that loading that column fails; behind a saved
    /// index it is an error, or it would hide the older entry.
    fn scan_entries(
        file: &File,
        start: u64,
        index: &mut HashMap<u64, IndexEntry>,
    ) -> StorageResult<u64> {
        let mut file = file.try_clone().map_err(StorageError::Io)?;
        let file_len = file.metadata().map_err(StorageError::Io)?.len();
        let damaged = |what: String| Err(StorageError::Deserialization(what));

        let mut offset = start;
        while offset < file_len {
            if file_len - offset < u64::from(MIN_ENTRY_SIZE) {
                return Self::unfinished_entry(&mut file, offset, file_len);
            }
            let mut header = [0u8; ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN];
            file.seek(SeekFrom::Start(offset))
                .map_err(StorageError::Io)?;
            file.read_exact(&mut header).map_err(StorageError::Io)?;
            if &header[..4] != MAGIC {
                return damaged(format!("Invalid BlazeDB magic at offset {offset}"));
            }
            let int = |at: usize| i32::from_le_bytes(header[at..at + 4].try_into().unwrap());
            let size = u32::from_le_bytes(header[4..8].try_into().unwrap());
            if size < MIN_ENTRY_SIZE {
                return damaged(format!(
                    "Invalid BlazeDB entry size {size} at offset {offset}"
                ));
            }
            let crc = u32::from_le_bytes(header[8..12].try_into().unwrap());
            let (x, z, dim) = (int(12), int(16), int(20));
            let version = header[ENTRY_HEADER_LEN + 1];

            let mut entry_size = u64::from(size);
            let declared_end = offset + entry_size;
            let legacy_end = declared_end + ENTRY_DATA_PREFIX_LEN as u64;
            if matches!(version, 1 | 2)
                && declared_end < file_len
                && legacy_end <= file_len
                && !Self::file_has_magic_at(&mut file, declared_end, file_len)?
                && Self::entry_boundary_is_valid(&mut file, legacy_end, file_len)?
            {
                warn!(
                    "Repairing legacy short BlazeDB entry size at offset {} from {} to {}",
                    offset,
                    entry_size,
                    entry_size + ENTRY_DATA_PREFIX_LEN as u64
                );
                entry_size += ENTRY_DATA_PREFIX_LEN as u64;
            }
            let entry_end = offset + entry_size;
            if entry_end > file_len {
                return Self::unfinished_entry(&mut file, offset, file_len);
            }
            if start > 0 {
                let mut payload = vec![0u8; entry_size as usize - header.len()];
                file.seek(SeekFrom::Start(offset + header.len() as u64))
                    .map_err(StorageError::Io)?;
                file.read_exact(&mut payload).map_err(StorageError::Io)?;
                if crc32fast::hash(&payload) != crc {
                    return damaged(format!("BlazeDB chunk CRC mismatch at offset {offset}"));
                }
            }

            let size = u32::try_from(entry_size)
                .map_err(|_| StorageError::Database("BlazeDB entry too large".to_string()))?;
            index.insert(morton::encode(x, z, dim), IndexEntry { offset, size });
            offset = entry_end;
        }

        Ok(offset)
    }

    /// `offset`, if all that follows it is a part of one entry. Anything else
    /// is damage, with whole entries perhaps behind it.
    fn unfinished_entry(file: &mut File, offset: u64, file_len: u64) -> StorageResult<u64> {
        let mut rest = Vec::new();
        if file_len - offset <= MAX_UNFINISHED_ENTRY {
            file.seek(SeekFrom::Start(offset))
                .map_err(StorageError::Io)?;
            file.read_to_end(&mut rest).map_err(StorageError::Io)?;
            let magic = |bytes: &[u8]| bytes == MAGIC;
            if !rest.windows(MAGIC.len()).skip(1).any(magic) {
                return Ok(offset);
            }
        }
        Err(StorageError::Deserialization(format!(
            "BlazeDB entry at {offset} ends beyond file length {file_len}, and others follow it"
        )))
    }

    /// Whether the index file names every column of the data file.
    fn index_is_saved(&self) -> bool {
        self.indexed.load(Ordering::Relaxed) == self.write_offset.load(Ordering::Relaxed)
    }

    /// Save index to file.
    fn save_index(&self) -> StorageResult<()> {
        let index_path = self.path.join("index.dat");
        let index = self.index.read();
        // The writer moves it while it holds the index.
        let covered = self.write_offset.load(Ordering::Relaxed);

        let mut entries = Vec::with_capacity(index.len() * INDEX_ENTRY_LEN);
        for (&morton, entry) in index.iter() {
            entries.extend_from_slice(&morton.to_le_bytes());
            entries.extend_from_slice(&entry.offset.to_le_bytes());
            entries.extend_from_slice(&entry.size.to_le_bytes());
        }
        drop(index);
        let mut data = INDEX_MAGIC.to_vec();
        data.extend_from_slice(&crc32fast::hash(&entries).to_le_bytes());
        data.extend_from_slice(&entries);

        // Never half an index: chunks missing from it would be generated anew.
        crate::storage::level::replace_file(&index_path, &data).map_err(StorageError::Io)?;
        self.indexed.store(covered, Ordering::Relaxed);
        Ok(())
    }

    /// Repair indexes written by the initial BlazeDB format bug.
    ///
    /// Older entries stored `size = 24 + payload_len` but still wrote the
    /// 4-byte compression/version/reserved prefix between the fixed header and
    /// payload. Boundaries are checked against the actual data file, including
    /// obsolete entries between the latest indexed chunk versions. `false` when
    /// an entry names no whole entry of the data file.
    fn repair_legacy_index_sizes(
        file: &File,
        index: &mut HashMap<u64, IndexEntry>,
    ) -> StorageResult<bool> {
        let file_len = file.metadata().map_err(StorageError::Io)?.len();
        let mut file = file.try_clone().map_err(StorageError::Io)?;

        let mut repairs = Vec::new();
        for (&morton, entry) in index.iter() {
            let declared_end = entry
                .offset
                .checked_add(u64::from(entry.size))
                .filter(|&end| entry.size >= MIN_ENTRY_SIZE && end <= file_len);
            let Some(declared_end) = declared_end else {
                warn!(
                    "BlazeDB index entry at offset {} with size {} is not in the {} bytes of data",
                    entry.offset, entry.size, file_len
                );
                return Ok(false);
            };
            if Self::entry_boundary_is_valid(&mut file, declared_end, file_len)? {
                continue;
            }

            // No entry follows: the size is the legacy one, or what follows is
            // a write that never finished.
            if !Self::file_has_magic_at(&mut file, entry.offset, file_len)? {
                warn!(
                    "BlazeDB index entry at offset {} names no entry",
                    entry.offset
                );
                return Ok(false);
            }
            file.seek(SeekFrom::Start(entry.offset + ENTRY_HEADER_LEN as u64))
                .map_err(StorageError::Io)?;
            let mut prefix = [0u8; ENTRY_DATA_PREFIX_LEN];
            file.read_exact(&mut prefix).map_err(StorageError::Io)?;
            let legacy_end = declared_end + ENTRY_DATA_PREFIX_LEN as u64;
            if matches!(prefix[1], 1 | 2)
                && legacy_end <= file_len
                && Self::entry_boundary_is_valid(&mut file, legacy_end, file_len)?
            {
                repairs.push(morton);
            }
        }

        for morton in repairs {
            if let Some(entry) = index.get_mut(&morton) {
                entry.size += ENTRY_DATA_PREFIX_LEN as u32;
                warn!(
                    "Repaired legacy short BlazeDB index entry at offset {} to size {}",
                    entry.offset, entry.size
                );
            }
        }

        Ok(true)
    }

    fn entry_boundary_is_valid(file: &mut File, offset: u64, file_len: u64) -> StorageResult<bool> {
        if offset == file_len {
            return Ok(true);
        }
        Self::file_has_magic_at(file, offset, file_len)
    }

    fn file_has_magic_at(file: &mut File, offset: u64, file_len: u64) -> StorageResult<bool> {
        if offset + MAGIC.len() as u64 > file_len {
            return Ok(false);
        }
        let current = file.stream_position().map_err(StorageError::Io)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(StorageError::Io)?;
        let mut magic = [0u8; 4];
        let result = file.read_exact(&mut magic).map(|_| &magic == MAGIC);
        file.seek(SeekFrom::Start(current))
            .map_err(StorageError::Io)?;
        result.map_err(StorageError::Io)
    }

    /// The first save sets the deadline, even when the queue never empties.
    async fn write_worker(provider: Arc<Self>, mut rx: mpsc::Receiver<WriteCommand>) {
        use tokio::time::{Duration, Instant, timeout_at};

        let interval = Duration::from_millis(provider.config.flush_interval_ms);
        let mut pending = VecDeque::with_capacity(MAX_BATCH_WRITES);
        let mut bytes = 0;
        let mut deadline = Instant::now();
        let mut closers = Vec::new();
        loop {
            let command = if pending.is_empty() {
                Ok(rx.recv().await)
            } else {
                timeout_at(deadline, rx.recv()).await
            };
            let flush = match command {
                Ok(Some(WriteCommand::Save(req))) => {
                    if pending.is_empty() {
                        deadline = Instant::now() + interval;
                    }
                    bytes += req.data.len();
                    pending.push_back(req);
                    // A ready receiver can win timeout_at even after the deadline.
                    if pending.len() < MAX_BATCH_WRITES
                        && bytes < MAX_BATCH_BYTES
                        && Instant::now() < deadline
                    {
                        continue;
                    }
                    None
                }
                Ok(Some(WriteCommand::Flush(reply))) => Some(reply),
                Ok(Some(WriteCommand::Close(reply))) => {
                    // Drain saves already admitted behind Close before acknowledging it.
                    rx.close();
                    closers.push(reply);
                    continue;
                }
                Ok(None) => {
                    let result = provider.flush_pending(&mut pending);
                    drop(provider);
                    if let Some(last) = closers.pop() {
                        for reply in closers {
                            let _ = reply.send(result.as_ref().copied().map_err(copy_close_error));
                        }
                        let _ = last.send(result);
                    } else if let Err(e) = result {
                        error!("Error flushing writes on shutdown: {e}");
                    }
                    return;
                }
                Err(_) => None,
            };
            let result = if flush.is_some() {
                provider.flush_pending(&mut pending)
            } else {
                provider.flush_writes(&mut pending)
            };
            provider
                .write_failed
                .store(!pending.is_empty(), Ordering::Release);
            if pending.is_empty() {
                bytes = 0;
            } else {
                deadline = Instant::now() + interval.max(Duration::from_millis(DEFAULT_FLUSH_MS));
            }
            if let Some(reply) = flush {
                let _ = reply.send(result);
            } else if let Err(e) = result {
                error!("Error flushing writes: {e}");
            }
        }
    }

    fn flush_pending(&self, writes: &mut VecDeque<WriteRequest>) -> StorageResult<()> {
        self.flush_writes(writes)?;
        if self.index_is_saved() {
            return Ok(());
        }
        self.data_file.lock().sync_all().map_err(StorageError::Io)?;
        self.save_index()
    }

    /// Flush pending writes to disk.
    fn flush_writes(&self, writes: &mut VecDeque<WriteRequest>) -> StorageResult<()> {
        if writes.is_empty() {
            return Ok(());
        }

        let mut file = self.data_file.lock();
        let mut index = self.index.write();

        while let Some(req) = writes.front() {
            let offset = self.write_offset.load(Ordering::Relaxed);

            // Build entry
            let total_size_usize = ENTRY_HEADER_LEN
                .checked_add(ENTRY_DATA_PREFIX_LEN)
                .and_then(|len| len.checked_add(req.data.len()))
                .ok_or_else(|| StorageError::Database("BlazeDB entry too large".to_string()))?;
            let total_size = u32::try_from(total_size_usize)
                .map_err(|_| StorageError::Database("BlazeDB entry too large".to_string()))?;

            let mut entry = Vec::with_capacity(total_size_usize);
            entry.extend_from_slice(MAGIC);
            entry.extend_from_slice(&total_size.to_le_bytes());

            // CRC32 (placeholder - compute over data)
            let crc = crc32fast::hash(&req.data);
            entry.extend_from_slice(&crc.to_le_bytes());

            // Coordinates
            entry.extend_from_slice(&req.x.to_le_bytes());
            entry.extend_from_slice(&req.z.to_le_bytes());
            entry.extend_from_slice(&req.dim.to_le_bytes());

            // Compression type
            entry.push(self.config.compression as u8);

            // Version
            entry.push(FORMAT_VERSION);

            // Reserved
            entry.extend_from_slice(&[0u8; 2]);

            // Data
            entry.extend_from_slice(&req.data);

            // Write to file
            file.seek(SeekFrom::Start(offset))
                .map_err(StorageError::Io)?;
            file.write_all(&entry).map_err(StorageError::Io)?;

            // Update offset and index
            let new_offset = offset + entry.len() as u64;
            self.write_offset.store(new_offset, Ordering::Relaxed);

            index.insert(
                req.morton,
                IndexEntry {
                    offset,
                    size: total_size,
                },
            );
            // A failed write retries from this offset without appending the prefix twice.
            writes.pop_front();
        }
        file.flush().map_err(StorageError::Io)
    }

    /// Serialize a chunk column for storage.
    fn serialize_chunk(col: &ChunkColumn) -> StorageResult<Vec<u8>> {
        let biomes = col.chunk.encode_biomes_disk();

        // Collect subchunks
        let mut subchunks = Vec::new();
        for (y_index, record) in col.chunk.stored_sections() {
            if let Some(data) = record {
                subchunks.push((y_index, data));
            }
        }

        // Format: biome_len(4) + Data3D biomes + subchunk_count(1) + [y(1) + len(4) + data]...
        let mut out = Vec::new();

        // Biomes
        out.extend_from_slice(&(biomes.len() as u32).to_le_bytes());
        out.extend_from_slice(&biomes);

        // Subchunks
        out.push(subchunks.len() as u8);
        for (y, data) in subchunks {
            out.push(y as u8);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&data);
        }
        let length_offset = out.len();
        out.extend_from_slice(&0u32.to_le_bytes());
        for entity in col.chunk.stored_block_entities() {
            entity
                .write_disk_nbt(&mut out)
                .map_err(|e| StorageError::Serialization(format!("block entity: {e}")))?;
        }
        let length = u32::try_from(out.len() - length_offset - 4)
            .map_err(|_| StorageError::Serialization("block entities too large".into()))?;
        out[length_offset..length_offset + 4].copy_from_slice(&length.to_le_bytes());

        let count = u32::try_from(col.actors.len())
            .map_err(|_| StorageError::Serialization("too many actors".into()))?;
        out.extend_from_slice(&count.to_le_bytes());
        for actor in &col.actors {
            let len = u32::try_from(actor.nbt.len())
                .map_err(|_| StorageError::Serialization("actor NBT too large".into()))?;
            out.extend_from_slice(&actor.unique_id.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&actor.nbt);
        }

        let structures = col
            .chunk
            .known_structures()
            .map(known_structures::encode)
            .unwrap_or_default();
        out.extend_from_slice(&(structures.len() as u32).to_le_bytes());
        out.extend_from_slice(&structures);

        let waits = col.chunk.pending_ticks();
        for ticks in [&waits.queued, &waits.random] {
            let record = pending_ticks::encode(ticks).unwrap_or_default();
            out.extend_from_slice(&(record.len() as u32).to_le_bytes());
            out.extend_from_slice(&record);
        }
        let rest = waits.rest.as_ref().map(Rest::bytes);
        let rest = rest.as_deref().unwrap_or_default();
        out.extend_from_slice(&(rest.len() as u32).to_le_bytes());
        out.extend_from_slice(rest);

        Ok(out)
    }

    /// Deserialize a chunk column stored with format `version`.
    fn deserialize_chunk(x: i32, z: i32, version: u8, data: &[u8]) -> StorageResult<ChunkColumn> {
        if !(1..=FORMAT_VERSION).contains(&version) {
            return Err(StorageError::Deserialization(format!(
                "Unsupported BlazeDB chunk version {version}"
            )));
        }
        if data.len() < 5 {
            return Err(StorageError::Deserialization("Data too short".into()));
        }

        let mut cursor = 0;

        // Biomes
        let biome_len = u32::from_le_bytes(data[cursor..cursor + 4].try_into().unwrap()) as usize;
        cursor += 4;

        if biome_len > data.len() - cursor {
            return Err(StorageError::Database("Invalid biome length".to_string()));
        }
        let biomes = &data[cursor..cursor + biome_len];
        cursor += biome_len;

        // Create chunk
        let mut chunk = Chunk::new(x, z);
        if version >= DATA3D_BIOMES_VERSION {
            chunk.decode_biomes_disk(biomes).map_err(|e| {
                StorageError::Deserialization(format!("chunk ({x}, {z}) biomes: {e}"))
            })?;
        }

        // Subchunks

        if cursor == data.len() {
            return Err(StorageError::Deserialization(
                "Missing subchunk count".into(),
            ));
        }
        let subchunk_count = data[cursor] as usize;
        cursor += 1;

        for _ in 0..subchunk_count {
            if data.len() - cursor < 5 {
                return Err(StorageError::Deserialization(
                    "Truncated subchunk header".into(),
                ));
            }

            let y = data[cursor] as i8 as i32;
            cursor += 1;

            let len = u32::from_le_bytes(data[cursor..cursor + 4].try_into().unwrap()) as usize;
            cursor += 4;

            if len > data.len() - cursor {
                return Err(StorageError::Deserialization(
                    "Truncated subchunk data".into(),
                ));
            }

            chunk
                .decode_saved_subchunk(y, &data[cursor..cursor + len])
                .map_err(|e| StorageError::Deserialization(format!("subchunk y={y}: {e}")))?;
            cursor += len;
        }
        if version >= BLOCK_ENTITIES_VERSION {
            if data.len() - cursor < 4 {
                return Err(StorageError::Deserialization(
                    "Missing block-entity length".into(),
                ));
            }
            let len = u32::from_le_bytes(data[cursor..cursor + 4].try_into().unwrap()) as usize;
            cursor += 4;
            // Before actors, the block-entity section ends the entry.
            let invalid = if version >= ACTORS_VERSION {
                len > data.len() - cursor
            } else {
                len != data.len() - cursor
            };
            if invalid {
                return Err(StorageError::Deserialization(
                    "Invalid block-entity length".into(),
                ));
            }
            let entities = without_storage_keys(&data[cursor..cursor + len]);
            let mut input = &entities[..];
            while !input.is_empty() {
                let entity = BlockEntity::read_disk_nbt(&mut input)
                    .map_err(|e| StorageError::Deserialization(format!("block entity: {e}")))?;
                let position = entity.position();
                if !chunk.set_block_entity(entity) {
                    return Err(StorageError::Deserialization(format!(
                        "block entity {position:?} is outside chunk ({x}, {z})"
                    )));
                }
            }
            cursor += len;
        }
        let mut column = ChunkColumn::new(chunk);
        if version >= ACTORS_VERSION {
            let truncated = || StorageError::Deserialization("Truncated actor data".into());
            let count = data.get(cursor..cursor + 4).ok_or_else(truncated)?;
            let count = u32::from_le_bytes(count.try_into().unwrap());
            cursor += 4;
            for _ in 0..count {
                let header = data.get(cursor..cursor + 12).ok_or_else(truncated)?;
                let unique_id = i64::from_le_bytes(header[..8].try_into().unwrap());
                let len = u32::from_le_bytes(header[8..].try_into().unwrap()) as usize;
                cursor += 12;
                let nbt = data.get(cursor..cursor + len).ok_or_else(truncated)?;
                column.actors.push(StoredActor {
                    unique_id,
                    nbt: nbt.to_vec(),
                });
                cursor += len;
            }
        }
        if version >= STRUCTURES_VERSION {
            let truncated = || StorageError::Deserialization("Truncated structure data".into());
            let len = data.get(cursor..cursor + 4).ok_or_else(truncated)?;
            let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
            cursor += 4;
            let end = cursor.checked_add(len).ok_or_else(truncated)?;
            let record = data.get(cursor..end).ok_or_else(truncated)?;
            cursor = end;
            // One that is unknown or unreadable is asked of the generator again.
            if let Some(known) = known_structures::decode(ChunkPos::new(x, z), record) {
                column.chunk.set_known_structures(known);
            }
        }
        if version >= PENDING_TICKS_VERSION {
            let truncated = || StorageError::Deserialization("Truncated waiting ticks".into());
            let mut next = || {
                let len = data.get(cursor..cursor + 4).ok_or_else(truncated)?;
                let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
                cursor += 4;
                let end = cursor.checked_add(len).ok_or_else(truncated)?;
                let record = data.get(cursor..end).ok_or_else(truncated)?;
                cursor = end;
                Ok::<_, StorageError>(record)
            };
            let mut waits = [Vec::new(), Vec::new()];
            for waits in &mut waits {
                let record = next()?;
                if !record.is_empty() {
                    *waits = pending_ticks::decode(record, (x, z)).map_err(|error| {
                        StorageError::Deserialization(format!("waiting ticks: {error}"))
                    })?;
                }
            }
            let mut rest = None;
            if version >= MORE_TICKS_VERSION {
                let record = next()?;
                rest = (!record.is_empty()).then(|| Rest::Stored(record.into()));
            }
            let [queued, random] = waits;
            column.chunk.set_pending_ticks(PendingTicks {
                queued,
                random,
                rest,
            });
        }
        if cursor != data.len() {
            return Err(StorageError::Deserialization("Trailing chunk data".into()));
        }

        Ok(column)
    }
}

#[async_trait]
impl WorldProvider for BlazeDBProvider {
    async fn load_column(&self, pos: ChunkPos, dim: i32) -> StorageResult<Option<ChunkColumn>> {
        let morton = morton::encode(pos.x, pos.z, dim);

        // Check cache first
        if let Some(col) = self.cache.get(morton) {
            return Ok(Some(col));
        }

        // Check index
        let entry = {
            let index = self.index.read();
            index.get(&morton).copied()
        };

        let Some(entry) = entry else {
            return Ok(None);
        };

        let this_entry = entry;

        // Clone self for the blocking task
        let data_file = self.data_file.clone();

        let result = tokio::task::spawn_blocking(move || {
            let mut file = data_file.lock();

            file.seek(SeekFrom::Start(this_entry.offset))?;

            let mut header = [0u8; 24];
            file.read_exact(&mut header)?;

            // Verify magic
            if &header[0..4] != MAGIC {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Invalid magic bytes",
                ));
            }

            let header_size = u32::from_le_bytes(header[4..8].try_into().unwrap());
            let effective_size = this_entry.size.max(header_size);
            if effective_size < MIN_ENTRY_SIZE {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Invalid chunk entry size {}", effective_size),
                ));
            }
            let file_len = file.metadata()?.len();
            let entry_end = this_entry
                .offset
                .checked_add(effective_size as u64)
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "Chunk entry size overflow",
                    )
                })?;
            if entry_end > file_len {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "Chunk entry end {} exceeds file length {}",
                        entry_end, file_len
                    ),
                ));
            }
            let stored_crc = u32::from_le_bytes(header[8..12].try_into().unwrap());
            let x = i32::from_le_bytes(header[12..16].try_into().unwrap());
            let z = i32::from_le_bytes(header[16..20].try_into().unwrap());
            let stored_dim = i32::from_le_bytes(header[20..24].try_into().unwrap());
            if x != pos.x || z != pos.z || stored_dim != dim {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Chunk entry coordinates do not match index",
                ));
            }

            // Read rest
            let data_size = effective_size as usize - ENTRY_HEADER_LEN;
            let mut data = vec![0u8; data_size];
            file.read_exact(&mut data)?;

            Ok((x, z, stored_crc, data))
        })
        .await
        .map_err(|e| StorageError::Database(format!("Join error: {}", e)))?
        .map_err(StorageError::Io)?;

        let (x, z, stored_crc, data) = result;
        if data.len() < 4 {
            return Err(StorageError::Database("Data too short".to_string()));
        }
        let version = data[1];
        if crc32fast::hash(&data[4..]) != stored_crc {
            return Err(StorageError::Deserialization(
                "BlazeDB chunk CRC mismatch".into(),
            ));
        }

        // Decompress
        let chunk_data = match data[0] {
            value if value == Compression::Lz4 as u8 => {
                lz4_flex::decompress_size_prepended(&data[4..])
                    .map_err(|e| StorageError::Deserialization(format!("LZ4 error: {e}")))?
            }
            value if value == Compression::None as u8 => data[4..].to_vec(),
            value => {
                return Err(StorageError::Deserialization(format!(
                    "Unsupported BlazeDB compression {value}"
                )));
            }
        };

        let col = Self::deserialize_chunk(x, z, version, &chunk_data)?;

        // Cache it
        self.cache.put(morton, col.clone());

        Ok(Some(col))
    }

    async fn some_columns(
        &self,
        dim: i32,
        bounds: WorldBounds,
        most: usize,
    ) -> StorageResult<Vec<ChunkPos>> {
        let index = self.index.read();
        let places = index.keys().map(|&code| morton::decode(code));
        Ok(places
            .filter(|&(.., of)| of == dim)
            .map(|(x, z, _)| ChunkPos::new(x, z))
            .filter(|&pos| bounds.contains(pos))
            .take(most)
            .collect())
    }

    async fn save_column(&self, pos: ChunkPos, dim: i32, col: &ChunkColumn) -> StorageResult<()> {
        let morton = morton::encode(pos.x, pos.z, dim);
        if let Some(state) = col.chunk.unknown_block_state() {
            return Err(StorageError::Serialization(format!(
                "chunk ({}, {}) holds block state {state}, which is not a canonical state",
                pos.x, pos.z
            )));
        }

        for entity in col.chunk.stored_block_entities() {
            let [x, _, z] = entity.position();
            if x.div_euclid(16) != pos.x || z.div_euclid(16) != pos.z {
                return Err(StorageError::Serialization(format!(
                    "block entity {:?} is outside chunk ({}, {})",
                    entity.position(),
                    pos.x,
                    pos.z
                )));
            }
        }
        let permit = self
            .write_tx
            .reserve()
            .await
            .map_err(|_| StorageError::Database("Write channel closed".into()))?;
        if self.write_failed.load(Ordering::Acquire) {
            return Err(StorageError::Database(
                "BlazeDB is retrying a failed batch".into(),
            ));
        }
        let raw_data = Self::serialize_chunk(col)?;
        // Cache what a load returns: the whole column, also when it was cut to the
        // heights of its dimension, and nothing that only a save has.
        let mut cached = col.clone();
        cached.removed_actors.clear();
        cached.terrain_stored = false;
        cached
            .chunk
            .restore_stored()
            .map_err(StorageError::Serialization)?;

        // Compress
        let compressed = if self.config.compression == Compression::Lz4 {
            lz4_flex::compress_prepend_size(&raw_data)
        } else {
            raw_data
        };

        // Send to write worker
        let req = WriteRequest {
            morton,
            data: compressed,
            x: pos.x,
            z: pos.z,
            dim,
        };

        permit.send(WriteCommand::Save(req));
        self.cache.put(morton, cached);

        Ok(())
    }

    async fn flush(&self) -> StorageResult<()> {
        let (reply, result) = oneshot::channel();
        self.write_tx
            .send(WriteCommand::Flush(reply))
            .await
            .map_err(|_| StorageError::Database("Write channel closed".into()))?;
        result
            .await
            .map_err(|_| StorageError::Database("Write worker stopped".into()))?
    }

    async fn close(&self) -> StorageResult<()> {
        let (reply, result) = oneshot::channel();
        self.write_tx
            .send(WriteCommand::Close(reply))
            .await
            .map_err(|_| StorageError::Database("Write channel closed".into()))?;
        result
            .await
            .map_err(|_| StorageError::Database("Write worker stopped".into()))?
    }
}

impl Drop for BlazeDBProvider {
    fn drop(&mut self) {
        // Best-effort flush
        if !self.index_is_saved()
            && let Err(e) = self.save_index()
        {
            error!("Failed to save index on drop: {}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::pending_ticks::PendingTick;
    use glam::IVec3;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db_dir(test_name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "unastar-blazedb-{}-{}-{}",
            test_name,
            std::process::id(),
            unique
        ))
    }

    fn test_config() -> BlazeConfig {
        BlazeConfig {
            cache_capacity: 16,
            compression: Compression::None,
            flush_interval_ms: 1,
        }
    }

    /// Bytes after the subchunk records of an entry without block entities,
    /// actors, structures or waits: a length, a count and four lengths of zero.
    const EMPTY_TAIL_LEN: usize = 24;

    fn test_column(pos: ChunkPos) -> ChunkColumn {
        let mut chunk = Chunk::new(pos.x, pos.z);
        chunk
            .set_block(1, 0, 2, 42)
            .expect("test block position is in bounds");
        ChunkColumn::new(chunk)
    }

    fn write_legacy_short_entry(dir: &Path, pos: ChunkPos, dim: i32) -> Vec<u8> {
        std::fs::create_dir_all(dir).expect("create legacy db dir");
        let mut raw_data =
            BlazeDBProvider::serialize_chunk(&test_column(pos)).expect("serialize chunk");
        raw_data.truncate(raw_data.len() - EMPTY_TAIL_LEN);
        let morton = morton::encode(pos.x, pos.z, dim);
        let legacy_size = (ENTRY_HEADER_LEN + raw_data.len()) as u32;

        let mut entry =
            Vec::with_capacity(ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN + raw_data.len());
        entry.extend_from_slice(MAGIC);
        entry.extend_from_slice(&legacy_size.to_le_bytes());
        entry.extend_from_slice(&crc32fast::hash(&raw_data).to_le_bytes());
        entry.extend_from_slice(&pos.x.to_le_bytes());
        entry.extend_from_slice(&pos.z.to_le_bytes());
        entry.extend_from_slice(&dim.to_le_bytes());
        entry.push(Compression::None as u8);
        entry.push(DATA3D_BIOMES_VERSION);
        entry.extend_from_slice(&[0u8; 2]);
        entry.extend_from_slice(&raw_data);
        std::fs::write(dir.join("chunks.dat"), entry).expect("write legacy chunks.dat");

        let mut index = Vec::new();
        index.extend_from_slice(&morton.to_le_bytes());
        index.extend_from_slice(&0u64.to_le_bytes());
        index.extend_from_slice(&legacy_size.to_le_bytes());
        std::fs::write(dir.join("index.dat"), index).expect("write legacy index.dat");

        raw_data
    }

    #[tokio::test(start_paused = true)]
    async fn sustained_saves_reach_disk_before_the_writer_goes_idle() {
        let dir = tempfile::tempdir().unwrap();
        let config = BlazeConfig {
            flush_interval_ms: DEFAULT_FLUSH_MS,
            ..test_config()
        };
        let provider = BlazeDBProvider::open(dir.path(), Some(config.clone())).unwrap();
        for x in 0..20 {
            let pos = ChunkPos::new(x, 0);
            provider
                .save_column(pos, 0, &test_column(pos))
                .await
                .unwrap();
            tokio::task::yield_now().await;
            tokio::time::advance(std::time::Duration::from_millis(25)).await;
        }
        let on_disk = std::fs::metadata(dir.path().join("chunks.dat"))
            .unwrap()
            .len();
        assert!(on_disk > 0, "no entries written during 500 ms of saves");
        assert!(
            provider.index.read().len() >= 16,
            "a batch missed its deadline"
        );
        provider.close().await.unwrap();
        let reopened = BlazeDBProvider::open(dir.path(), Some(config)).unwrap();
        for x in 0..20 {
            let col = reopened
                .load_column(ChunkPos::new(x, 0), 0)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(col.chunk.get_block(1, 0, 2), 42);
        }
        reopened.close().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_full_batch_flushes_without_advancing_time() {
        let dir = tempfile::tempdir().unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).unwrap();
        for x in 0..MAX_BATCH_WRITES {
            let pos = ChunkPos::new(x as i32, 0);
            provider
                .save_column(pos, 0, &test_column(pos))
                .await
                .unwrap();
        }
        tokio::task::yield_now().await;
        assert_eq!(provider.index.read().len(), MAX_BATCH_WRITES);
        provider.close().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn one_large_save_flushes_without_advancing_time() {
        let dir = tempfile::tempdir().unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).unwrap();
        let pos = ChunkPos::new(0, 0);
        let mut column = test_column(pos);
        column.actors.push(StoredActor {
            unique_id: 7,
            nbt: vec![0; MAX_BATCH_BYTES],
        });
        provider.save_column(pos, 0, &column).await.unwrap();
        tokio::task::yield_now().await;
        assert_eq!(provider.index.read().len(), 1);
        provider.close().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_close_callers_share_the_final_flush_result() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).unwrap();
            if fail {
                *provider.data_file.lock() = File::open(dir.path().join("chunks.dat")).unwrap();
            }
            let pos = ChunkPos::new(0, 0);
            provider
                .save_column(pos, 0, &test_column(pos))
                .await
                .unwrap();
            let (first, second) = tokio::join!(provider.close(), provider.close());
            if fail {
                let (StorageError::Io(a), StorageError::Io(b)) =
                    (first.unwrap_err(), second.unwrap_err())
                else {
                    panic!("both callers must see the write error");
                };
                assert_eq!(a.kind(), b.kind());
                assert_eq!(a.to_string(), b.to_string());
            } else {
                first.unwrap();
                second.unwrap();
                assert_eq!(provider.index.read().len(), 1);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn failed_batch_is_retained_and_blocks_new_saves_until_retry() {
        let dir = tempfile::tempdir().unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).unwrap();
        let pos = ChunkPos::new(0, 0);
        let read_only = File::open(dir.path().join("chunks.dat")).unwrap();
        let writer = std::mem::replace(&mut *provider.data_file.lock(), read_only);
        provider
            .save_column(pos, 0, &test_column(pos))
            .await
            .unwrap();
        assert!(provider.flush().await.is_err());
        assert!(
            provider
                .save_column(pos, 0, &test_column(pos))
                .await
                .is_err()
        );
        *provider.data_file.lock() = writer;
        provider.flush().await.unwrap();
        assert_eq!(provider.index.read().len(), 1);
        provider
            .save_column(pos, 0, &test_column(pos))
            .await
            .unwrap();
        provider.close().await.unwrap();
    }

    #[tokio::test]
    async fn entry_size_includes_compression_prefix() {
        let dir = temp_db_dir("entry-size");
        let provider = BlazeDBProvider::open(&dir, Some(test_config())).expect("open blazedb");
        let pos = ChunkPos { x: 3, z: -7 };
        let dim = 0;
        let raw_data =
            BlazeDBProvider::serialize_chunk(&test_column(pos)).expect("serialize chunk");
        let morton = morton::encode(pos.x, pos.z, dim);
        let mut writes = VecDeque::from([WriteRequest {
            morton,
            data: raw_data.clone(),
            x: pos.x,
            z: pos.z,
            dim,
        }]);

        provider.flush_writes(&mut writes).expect("flush write");

        let data = std::fs::read(dir.join("chunks.dat")).expect("read chunks.dat");
        let stored_size = u32::from_le_bytes(data[4..8].try_into().expect("size bytes")) as usize;

        assert_eq!(stored_size, data.len());
        assert_eq!(
            stored_size,
            ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN + raw_data.len()
        );
        assert_eq!(
            provider
                .index
                .read()
                .get(&morton)
                .expect("index entry")
                .size as usize,
            data.len()
        );

        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn saved_column_loads_after_reopen() {
        let dir = temp_db_dir("reopen-load");
        let pos = ChunkPos { x: -2, z: 5 };
        let dim = 0;
        {
            let provider = BlazeDBProvider::open(&dir, Some(test_config())).expect("open blazedb");
            let raw_data =
                BlazeDBProvider::serialize_chunk(&test_column(pos)).expect("serialize chunk");
            let mut writes = VecDeque::from([WriteRequest {
                morton: morton::encode(pos.x, pos.z, dim),
                data: raw_data,
                x: pos.x,
                z: pos.z,
                dim,
            }]);
            provider.flush_writes(&mut writes).expect("flush write");
            provider.save_index().expect("save index");
        }

        let provider = BlazeDBProvider::open(&dir, Some(test_config())).expect("reopen blazedb");
        let loaded = provider
            .load_column(pos, dim)
            .await
            .expect("load column")
            .expect("saved column exists");

        assert_eq!(loaded.chunk.x, pos.x);
        assert_eq!(loaded.chunk.z, pos.z);
        assert_eq!(loaded.chunk.get_block(1, 0, 2), 42);

        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_1_network_biomes_are_skipped_on_load() {
        let mut chunk = Chunk::new(0, 0);
        chunk.set_biome(7);
        let network = chunk.encode_biomes();
        let mut data = (network.len() as u32).to_le_bytes().to_vec();
        data.extend_from_slice(&network);
        data.push(0);

        let col = BlazeDBProvider::deserialize_chunk(0, 0, 1, &data).expect("version 1 entry");
        assert_eq!(
            col.chunk.biome_at(0, 0, 0),
            Some(crate::world::chunk::DEFAULT_BIOME_ID)
        );
        assert!(BlazeDBProvider::deserialize_chunk(0, 0, FORMAT_VERSION, &data).is_err());
    }

    #[test]
    fn version_2_data3d_entries_remain_readable_without_metadata() {
        let mut column = test_column(ChunkPos::new(-2, 5));
        column.chunk.set_biome(7);
        let mut data = BlazeDBProvider::serialize_chunk(&column).expect("serialize");
        data.truncate(data.len() - EMPTY_TAIL_LEN); // Version 2 ends after the subchunk records.
        let restored = BlazeDBProvider::deserialize_chunk(-2, 5, 2, &data).expect("version 2");
        assert_eq!(restored.chunk.get_block(1, 0, 2), 42);
        assert_eq!(restored.chunk.biome_at(0, 0, 0), Some(7));
        assert!(restored.chunk.block_entities().is_empty());
        data.push(0);
        assert!(BlazeDBProvider::deserialize_chunk(-2, 5, 2, &data).is_err());
    }

    #[test]
    fn malformed_block_entity_payloads_fail_without_partial_chunk_fallback() {
        let column = test_column(ChunkPos::new(0, 0));
        let empty = BlazeDBProvider::serialize_chunk(&column).expect("serialize");
        let length_offset = empty.len() - EMPTY_TAIL_LEN;
        let actor = BlockEntity::generated([1, 70, 2], "Chest", &[], None, None);
        let mut nbt = Vec::new();
        actor.write_disk_nbt(&mut nbt).expect("disk nbt");
        // Version 3 layout: the block-entity section ends the entry.
        let version = BLOCK_ENTITIES_VERSION;
        let payload = |bytes: &[u8]| {
            let mut data = empty[..length_offset].to_vec();
            data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            data.extend_from_slice(bytes);
            data
        };
        let valid = payload(&nbt);
        let restored =
            BlazeDBProvider::deserialize_chunk(0, 0, version, &valid).expect("valid actor");
        assert_eq!(restored.chunk.block_entities()[0].position(), [1, 70, 2]);
        for bytes in [&nbt[..nbt.len() - 1], &[0xff][..]] {
            assert!(BlazeDBProvider::deserialize_chunk(0, 0, version, &payload(bytes)).is_err());
        }
        for position in [[16, 70, 2], [1, 320, 2], [1, -65, 2]] {
            let actor = BlockEntity::generated(position, "Chest", &[], None, None);
            let mut bytes = Vec::new();
            actor.write_disk_nbt(&mut bytes).expect("disk nbt");
            assert!(BlazeDBProvider::deserialize_chunk(0, 0, version, &payload(&bytes)).is_err());
        }
        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(BlazeDBProvider::deserialize_chunk(0, 0, version, &trailing).is_err());
        for len in [length_offset, length_offset + 1, valid.len() - 1] {
            assert!(BlazeDBProvider::deserialize_chunk(0, 0, version, &valid[..len]).is_err());
        }
        assert!(BlazeDBProvider::deserialize_chunk(0, 0, FORMAT_VERSION + 1, &valid).is_err());
    }

    /// An entry as format `version` laid it out, put together here and not cut
    /// from what is written today.
    fn older(version: u8, column: &ChunkColumn, block_entity: &[u8]) -> Vec<u8> {
        let biomes = column.chunk.encode_biomes_disk();
        let mut data = (biomes.len() as u32).to_le_bytes().to_vec();
        data.extend_from_slice(&biomes);
        let sections = column.chunk.stored_sections();
        let sections: Vec<_> = sections
            .filter_map(|(y, record)| Some((y, record?)))
            .collect();
        data.push(sections.len() as u8);
        for (y, record) in sections {
            data.push(y as u8);
            data.extend_from_slice(&(record.len() as u32).to_le_bytes());
            data.extend_from_slice(&record);
        }
        if version >= 3 {
            data.extend_from_slice(&(block_entity.len() as u32).to_le_bytes());
            data.extend_from_slice(block_entity);
        }
        if version >= 4 {
            data.extend_from_slice(&1u32.to_le_bytes());
            data.extend_from_slice(&77i64.to_le_bytes());
            data.extend_from_slice(&3u32.to_le_bytes());
            data.extend_from_slice(&[10, 0, 0]);
        }
        data
    }

    /// Columns written by every older version read as they did.
    #[test]
    fn columns_of_every_older_version_load() {
        let mut column = test_column(ChunkPos::new(0, 0));
        column.chunk.set_biome(7);
        let chest = BlockEntity::generated([1, 70, 2], "Chest", &[], None, None);
        let mut nbt = Vec::new();
        chest.write_disk_nbt(&mut nbt).unwrap();
        for version in 2..=4 {
            let data = older(version, &column, &nbt);
            let loaded = BlazeDBProvider::deserialize_chunk(0, 0, version, &data)
                .unwrap_or_else(|error| panic!("version {version}: {error}"));
            assert_eq!(loaded.chunk.get_block(1, 0, 2), 42);
            assert_eq!(loaded.chunk.biome_at(0, 0, 0), Some(7));
            let chests = usize::from(version >= 3);
            assert_eq!(loaded.chunk.block_entities().len(), chests);
            let actors: Vec<i64> = loaded.actors.iter().map(|actor| actor.unique_id).collect();
            assert_eq!(actors, vec![77; usize::from(version >= 4)]);
            assert_eq!(loaded.chunk.known_structures(), None);
        }
    }

    /// What a chunk knows of its structures is kept, and so is that it knows
    /// nothing; an entry of version 4 has none.
    #[test]
    fn structures_round_trip_inside_the_chunk_entry() {
        let pos = ChunkPos::new(4, -1);
        let mut column = test_column(pos);
        let load = |column: &ChunkColumn| {
            let data = BlazeDBProvider::serialize_chunk(column).expect("serialize");
            BlazeDBProvider::deserialize_chunk(4, -1, FORMAT_VERSION, &data).expect("version 7")
        };
        assert_eq!(load(&column).chunk.known_structures(), None);
        for known in [Vec::new(), known_structures::tests::reaching(pos)] {
            column.chunk.set_known_structures(known.clone().into());
            assert_eq!(load(&column).chunk.known_structures(), Some(&known[..]));
        }
        let data = BlazeDBProvider::serialize_chunk(&test_column(pos)).expect("serialize");
        let older = &data[..data.len() - 16];
        let loaded = BlazeDBProvider::deserialize_chunk(4, -1, ACTORS_VERSION, older).unwrap();
        assert_eq!(loaded.chunk.known_structures(), None);
    }

    /// What waits is kept; an entry of version 5 has nothing.
    #[test]
    fn waiting_ticks_round_trip_inside_the_chunk_entry() {
        let mut column = test_column(ChunkPos::new(4, -1));
        let tick = |y, ticks| PendingTick {
            pos: IVec3::new(65, y, -3),
            state: 42,
            ticks,
        };
        let waits = PendingTicks {
            queued: vec![tick(3, 1), tick(4, 20)],
            random: vec![tick(5, 7)],
            rest: Some(Rest::Stored([1, 2][..].into())),
        };
        column.chunk.set_pending_ticks(waits.clone());
        let data = BlazeDBProvider::serialize_chunk(&column).expect("serialize");
        let loaded = BlazeDBProvider::deserialize_chunk(4, -1, FORMAT_VERSION, &data).unwrap();
        assert_eq!(loaded.chunk.pending_ticks(), &waits);
        let data = BlazeDBProvider::serialize_chunk(&test_column(ChunkPos::new(4, -1))).unwrap();
        let older = &data[..data.len() - 12];
        let loaded = BlazeDBProvider::deserialize_chunk(4, -1, STRUCTURES_VERSION, older).unwrap();
        assert!(loaded.chunk.pending_ticks().is_empty());
    }

    #[test]
    fn actors_round_trip_inside_the_chunk_entry() {
        let mut column = test_column(ChunkPos::new(4, -1));
        column.actors = vec![
            StoredActor {
                unique_id: -4294967295,
                nbt: vec![10, 0, 0, 0, 1],
            },
            StoredActor {
                unique_id: 9,
                nbt: vec![10, 0, 0],
            },
        ];
        column.removed_actors = vec![5];
        let data = BlazeDBProvider::serialize_chunk(&column).expect("serialize");
        let restored =
            BlazeDBProvider::deserialize_chunk(4, -1, FORMAT_VERSION, &data).expect("version 4");
        assert_eq!(restored.actors, column.actors);
        assert!(restored.removed_actors.is_empty());
        assert_eq!(restored.chunk.get_block(1, 0, 2), 42);
        for len in [data.len() - 1, data.len() - 4] {
            assert!(
                BlazeDBProvider::deserialize_chunk(4, -1, FORMAT_VERSION, &data[..len]).is_err()
            );
        }
        let mut trailing = data.clone();
        trailing.push(0);
        assert!(BlazeDBProvider::deserialize_chunk(4, -1, FORMAT_VERSION, &trailing).is_err());
    }

    #[tokio::test]
    async fn legacy_short_size_index_is_repaired_on_open() {
        let dir = temp_db_dir("legacy-short-index");
        let pos = ChunkPos { x: 8, z: -3 };
        let dim = 0;
        let raw_data = write_legacy_short_entry(&dir, pos, dim);

        let provider = BlazeDBProvider::open(&dir, Some(test_config())).expect("open blazedb");
        let morton = morton::encode(pos.x, pos.z, dim);
        assert_eq!(
            provider
                .index
                .read()
                .get(&morton)
                .expect("index entry")
                .size as usize,
            ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN + raw_data.len()
        );
        let loaded = provider
            .load_column(pos, dim)
            .await
            .expect("load legacy column")
            .expect("legacy column exists");

        assert_eq!(loaded.chunk.x, pos.x);
        assert_eq!(loaded.chunk.z, pos.z);
        assert_eq!(loaded.chunk.get_block(1, 0, 2), 42);

        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn legacy_short_size_entry_is_repaired_during_index_rebuild() {
        let dir = temp_db_dir("legacy-short-rebuild");
        let pos = ChunkPos { x: -9, z: 4 };
        let dim = 0;
        let raw_data = write_legacy_short_entry(&dir, pos, dim);
        std::fs::remove_file(dir.join("index.dat")).expect("remove stale index");

        let provider = BlazeDBProvider::open(&dir, Some(test_config())).expect("open blazedb");
        let morton = morton::encode(pos.x, pos.z, dim);
        assert_eq!(
            provider
                .index
                .read()
                .get(&morton)
                .expect("rebuilt index entry")
                .size as usize,
            ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN + raw_data.len()
        );
        let loaded = provider
            .load_column(pos, dim)
            .await
            .expect("load rebuilt legacy column")
            .expect("legacy column exists");

        assert_eq!(loaded.chunk.x, pos.x);
        assert_eq!(loaded.chunk.z, pos.z);
        assert_eq!(loaded.chunk.get_block(1, 0, 2), 42);

        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The column of an index entry that cannot be right is not generated
    /// anew: the data file still has it.
    #[tokio::test]
    async fn an_oversized_index_entry_is_replaced_before_read_allocation() {
        let dir = temp_db_dir("oversized-index");
        let pos = ChunkPos { x: 6, z: 6 };
        let dim = 0;
        let raw_data = write_legacy_short_entry(&dir, pos, dim);

        let morton = morton::encode(pos.x, pos.z, dim);
        let mut index = Vec::new();
        index.extend_from_slice(&morton.to_le_bytes());
        index.extend_from_slice(&0u64.to_le_bytes());
        index.extend_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(dir.join("index.dat"), index).expect("write poisoned index.dat");

        let provider = BlazeDBProvider::open(&dir, Some(test_config())).expect("open blazedb");

        assert_eq!(
            provider.index.read()[&morton].size as usize,
            ENTRY_HEADER_LEN + ENTRY_DATA_PREFIX_LEN + raw_data.len()
        );
        assert_eq!(block(&provider, pos).await, Some(42));

        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The cache gives what a load gives, without what a column says for its save only.
    #[tokio::test]
    async fn a_cached_column_is_as_a_loaded_one() {
        let dir = tempfile::tempdir().unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).expect("open");
        let pos = ChunkPos { x: 0, z: 0 };
        let mut column = test_column(pos);
        column.removed_actors = vec![7];
        column.terrain_stored = true;
        provider.save_column(pos, 0, &column).await.expect("save");
        let cached = provider.load_column(pos, 0).await.unwrap().unwrap();
        assert!(cached.removed_actors.is_empty() && !cached.terrain_stored);
    }

    /// The block [`test_column`] sets, as `provider` loads it.
    async fn block(provider: &BlazeDBProvider, pos: ChunkPos) -> Option<u32> {
        let column = provider
            .load_column(pos, 0)
            .await
            .expect("the column loads");
        column.map(|column| column.chunk.get_block(1, 0, 2))
    }

    /// Saves one column per block, at (0, 0), (1, 0) and so on.
    async fn save_blocks(provider: &BlazeDBProvider, blocks: impl IntoIterator<Item = u32>) {
        for (x, state) in (0..).zip(blocks) {
            let pos = ChunkPos { x, z: 0 };
            let mut column = test_column(pos);
            column.chunk.set_block(1, 0, 2, state).expect("in bounds");
            provider.save_column(pos, 0, &column).await.expect("save");
        }
    }

    /// The database files of `blocks`, saved and flushed.
    async fn flushed_files(blocks: impl IntoIterator<Item = u32>) -> (Vec<u8>, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).expect("open");
        save_blocks(&provider, blocks).await;
        provider.close().await.expect("close");
        let read = |name| std::fs::read(dir.path().join(name)).unwrap();
        (read("chunks.dat"), read("index.dat"))
    }

    /// What a server that opens a database of these two files has at (0, 0),
    /// (1, 0) and (2, 0), and the length of its data file.
    async fn reopened(data: &[u8], index: &[u8]) -> ([Option<u32>; 3], usize) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("chunks.dat"), data).unwrap();
        std::fs::write(dir.path().join("index.dat"), index).unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).expect("open");
        let mut blocks = [None; 3];
        for (x, found) in (0..).zip(&mut blocks) {
            *found = block(&provider, ChunkPos { x, z: 0 }).await;
        }
        provider.close().await.expect("close");
        let len = std::fs::metadata(dir.path().join("chunks.dat")).unwrap();
        (blocks, len.len() as usize)
    }

    /// A power cut can leave an index file empty, short or full of zeros. The
    /// columns are in the data file, so none may be generated anew.
    #[tokio::test]
    async fn a_damaged_index_is_made_again_from_the_data_file() {
        let (data, index) = flushed_files([1, 2, 3]).await;
        let all = ([Some(1), Some(2), Some(3)], data.len());
        assert_eq!(reopened(&data, &index).await, all);
        for len in [0, 1, 4, 7, 8, 28, 48, 60, index.len() - 1] {
            assert_eq!(reopened(&data, &index[..len]).await, all, "{len} bytes");
        }
        for len in [INDEX_ENTRY_LEN * 3, index.len()] {
            assert_eq!(reopened(&data, &vec![0; len]).await, all, "{len} zeros");
        }
    }

    /// After a kill the data file can be ahead of the index, and end in the
    /// middle of an entry.
    #[tokio::test]
    async fn writes_after_the_last_flush_are_found_and_an_unfinished_one_is_cut_off() {
        let (old, index) = flushed_files([1, 2]).await;
        let (newer, _) = flushed_files([7, 8, 9]).await;
        let entry = u32::from_le_bytes(newer[4..8].try_into().unwrap()) as usize;
        let killed = [&old[..], &newer[..entry + entry / 2]].concat();
        let whole = old.len() + entry;
        // With its own index, and without one.
        for index in [&index[..], &[]] {
            assert_eq!(
                reopened(&killed, index).await,
                ([Some(7), Some(2), None], whole)
            );
        }
        // An index that is good stays in use, whatever follows its entries.
        let zeros = [&old[..], &[0; 4096]].concat();
        assert_eq!(
            reopened(&zeros, &index).await,
            ([Some(1), Some(2), None], zeros.len())
        );
        // Damage behind the index does not hide the older entry.
        let mut damaged = [&old[..], &newer[..entry]].concat();
        *damaged.last_mut().unwrap() ^= 1;
        assert_eq!(
            reopened(&damaged, &index).await,
            ([Some(1), Some(2), None], damaged.len())
        );
        // Whole entries follow a broken one, so it is no unfinished write:
        // nothing is cut off, and without an index the server does not start.
        let mut broken = newer.clone();
        broken[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("chunks.dat");
        std::fs::write(&file, &broken).unwrap();
        assert!(BlazeDBProvider::open(dir.path(), Some(test_config())).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), broken);
    }

    /// A pass that wrote nothing leaves the index file alone.
    #[tokio::test]
    async fn a_flush_without_writes_does_not_write_the_index_again() {
        let dir = tempfile::tempdir().unwrap();
        let provider = BlazeDBProvider::open(dir.path(), Some(test_config())).expect("open");
        save_blocks(&provider, [1]).await;
        provider.flush().await.expect("flush");
        let index = dir.path().join("index.dat");
        std::fs::remove_file(&index).unwrap();
        provider.flush().await.expect("flush");
        assert!(!index.exists());
        save_blocks(&provider, [2]).await;
        provider.flush().await.expect("flush");
        assert!(index.exists());
        provider.close().await.expect("close");
    }

    #[tokio::test]
    async fn public_lz4_save_column_loads_after_reopen() {
        let dir = temp_db_dir("public-lz4-roundtrip");
        let pos = ChunkPos { x: 11, z: 12 };
        let dim = 0;
        let config = BlazeConfig {
            cache_capacity: 16,
            compression: Compression::Lz4,
            flush_interval_ms: 1,
        };
        {
            let provider = BlazeDBProvider::open(&dir, Some(config.clone())).expect("open blazedb");
            provider
                .save_column(pos, dim, &test_column(pos))
                .await
                .expect("save column");

            let morton = morton::encode(pos.x, pos.z, dim);
            for _ in 0..50 {
                if provider.index.read().contains_key(&morton) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert!(
                provider.index.read().contains_key(&morton),
                "background writer should flush saved column"
            );
            provider.flush().await.expect("flush provider");
        }

        let provider = BlazeDBProvider::open(&dir, Some(config)).expect("reopen blazedb");
        let loaded = provider
            .load_column(pos, dim)
            .await
            .expect("load lz4 column")
            .expect("saved lz4 column exists");

        assert_eq!(loaded.chunk.x, pos.x);
        assert_eq!(loaded.chunk.z, pos.z);
        assert_eq!(loaded.chunk.get_block(1, 0, 2), 42);

        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
