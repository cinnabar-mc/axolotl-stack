//! LevelDB-based world provider.
//!
//! Implements `WorldProvider` using `bleveldb` for Bedrock-compatible storage.

use async_trait::async_trait;
use bleveldb::options::Compression;
use bleveldb::{DB, DBIterator, Options, ReadOptions, WriteBatch};
use parking_lot::Mutex;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio::task;

use crate::dimension::{Dimension, DimensionRules};
use crate::item::nbt::{DiskNbt, unique_id_of, without_storage_keys};
use crate::storage::leveldb::Database;
use crate::storage::provider::{
    ChunkColumn, Groundless, StorageError, StorageResult, StoredActor, WorldProvider,
};
use crate::storage::{bds_structures, keys};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::DATA3D_HEIGHTMAP_LEN;
use crate::world::chunk::pending_ticks::{self, PendingTick, PendingTicks};
use crate::world::known_structures::{Known, KnownStructure};
use crate::world::{Chunk, ChunkPos, WorldBounds, known_structures};
use zuri_nbt::NBTTag;

/// LevelDB-based world provider.
///
/// Each world should have its own instance pointing to `<world>/db`. Every
/// dimension shares the database; keys carry the dimension passed to each call.
pub struct LevelDBWorldProvider {
    db: Arc<Database>,
    other_keys: Arc<OtherKeys>,
    /// FIFO for compare-and-write, compaction and shutdown sync.
    saving: Arc<tokio::sync::Mutex<()>>,
    pending: Arc<PendingColumns>,
}

type PendingColumns = Mutex<HashMap<(i32, ChunkPos), PendingColumn>>;

#[derive(Default)]
struct PendingColumn {
    saves: usize,
    readers: Option<Arc<Notify>>,
}

/// Moves to the worker on submission. Cancellation before submission drops it in the queue.
struct PendingSave {
    pending: Arc<PendingColumns>,
    key: (i32, ChunkPos),
}

impl Drop for PendingSave {
    fn drop(&mut self) {
        let mut pending = self.pending.lock();
        let column = pending.get_mut(&self.key).unwrap();
        column.saves -= 1;
        if column.saves == 0 {
            let readers = column.readers.take();
            pending.remove(&self.key);
            drop(pending);
            if let Some(readers) = readers {
                readers.notify_waiters();
            }
        }
    }
}

/// The records of actors read from this world that are not under the key BDS
/// stores the actor under, by its unique ID: this server had a key of its own
/// before. Whatever chunk the actor is saved with next takes them away in the
/// same write as its record comes under the right key, so that a stop at any
/// moment leaves it once.
type OtherKeys = Mutex<HashMap<i64, Vec<[u8; 8]>>>;

/// Default LRU block cache size (64 MiB) for world LevelDB tables.
const WORLD_BLOCK_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// Standard LevelDB Bloom filter policy (10 bits/key, ~1% false-positive rate).
const WORLD_BLOOM_FILTER_BITS_PER_KEY: i32 = 10;

fn options() -> Options {
    let options = Options::new();
    options.create_if_missing(true);
    // BDS stores compressible SST blocks as raw deflate, format id 4.
    options.compression(Compression::ZlibRaw);
    options.bloom_filter(WORLD_BLOOM_FILTER_BITS_PER_KEY);
    options.block_cache(WORLD_BLOCK_CACHE_BYTES);
    options
}

impl LevelDBWorldProvider {
    /// Open or create a world database.
    ///
    /// # Arguments
    /// * `path` - Path to the `db` directory (e.g., `worlds/main/db`)
    pub fn open<P: AsRef<Path>>(path: P) -> StorageResult<Self> {
        let db = Database::open(path.as_ref(), options)?;
        Ok(Self {
            db: Arc::new(db),
            other_keys: Arc::default(),
            saving: Arc::default(),
            pending: Arc::default(),
        })
    }

    /// The database handle, for the level records (`storage::level`).
    pub(crate) fn database(&self) -> Arc<Database> {
        self.db.clone()
    }

    /// Register the column before waiting for the write queue.
    fn pending_save(&self, pos: ChunkPos, dim: i32) -> PendingSave {
        let key = (dim, pos);
        self.pending.lock().entry(key).or_default().saves += 1;
        PendingSave {
            pending: self.pending.clone(),
            key,
        }
    }

    /// Subscribe under the map lock so completion cannot race registration.
    async fn wait_for_column(&self, pos: ChunkPos, dim: i32) {
        let wait = self.pending.lock().get_mut(&(dim, pos)).map(|column| {
            column
                .readers
                .get_or_insert_default()
                .clone()
                .notified_owned()
        });
        if let Some(wait) = wait {
            wait.await;
        }
    }

    /// Only the head of the queue takes a worker. It keeps its turn even if the caller cancels.
    async fn ordered_write(
        &self,
        work: impl FnOnce(&Database) -> StorageResult<()> + Send + 'static,
    ) -> StorageResult<()> {
        let turn = self.saving.clone().lock_owned().await;
        self.blocking(move |db| {
            let _turn = turn;
            work(db)
        })
        .await
    }

    /// Runs `work`, which may wait for the disk, off the async threads.
    async fn blocking(
        &self,
        work: impl FnOnce(&Database) -> StorageResult<()> + Send + 'static,
    ) -> StorageResult<()> {
        let db = self.db.clone();
        task::spawn_blocking(move || work(&db))
            .await
            .map_err(|e| StorageError::Database(format!("Join error: {e}")))?
    }
}

/// The height of the dimension with the key id `dim`, whose sections a column's
/// Data3D has.
fn height_of(dim: i32) -> Range<i32> {
    Dimension::try_from(dim).map_or(Chunk::STORAGE, |dimension| {
        DimensionRules::vanilla(dimension).build
    })
}

/// Whether the chunk at `pos` has a key that says BDS saved it: the hash of its
/// metadata, or our note ([`keys::of_bds_key`]).
fn has_key_of_bds(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    pos: ChunkPos,
    dim: i32,
) -> StorageResult<bool> {
    let hash = keys::chunk_key(pos, dim, &[keys::KEY_METADATA_HASH]);
    Ok(get(hash)?.is_some() || get(keys::of_bds_key(pos, dim))?.is_some())
}

/// Whether the database has a chunk at `pos`. One of a version this server cannot read
/// at all is an error, like every other stored chunk that cannot be read: a chunk that
/// is said to be missing is generated and written over.
fn is_stored(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    pos: ChunkPos,
    dim: i32,
) -> StorageResult<bool> {
    let has = |key: u8| Ok::<_, StorageError>(get(keys::chunk_key(pos, dim, &[key]))?.is_some());
    if has(keys::KEY_VERSION)? {
        return Ok(true);
    }
    if has(keys::KEY_OLD_TERRAIN)? || has(keys::KEY_OLD_2D_DATA)? {
        return Err(StorageError::Deserialization(format!(
            "chunk ({}, {}) was saved by a Bedrock Edition before 1.0, whose chunks are not read",
            pos.x, pos.z
        )));
    }
    has(keys::KEY_OLD_VERSION)
}

/// The actors of an old chunk: `data` is one NBT compound after the other.
fn old_actors(mut data: &[u8]) -> Result<Vec<StoredActor>, String> {
    let mut actors = Vec::new();
    while !data.is_empty() {
        let before = data;
        let actor = NBTTag::read(&mut data, DiskNbt).map_err(|error| error.to_string())?;
        let NBTTag::Compound(actor) = actor else {
            return Err("an actor is not a compound".to_owned());
        };
        let Some(NBTTag::Long(unique_id)) = actor.0.get("UniqueID") else {
            return Err("an actor has no UniqueID".to_owned());
        };
        actors.push(StoredActor {
            unique_id: unique_id.0,
            nbt: before[..before.len() - data.len()].to_vec(),
        });
    }
    Ok(actors)
}

/// The actors a chunk lists.
#[derive(Default)]
struct Listed {
    actors: Vec<StoredActor>,
    /// Where else than under the key of BDS they have records, by their unique IDs.
    elsewhere: Vec<(i64, [u8; 8])>,
}

/// The actors in the list `digest` of a chunk, in its order. BDS's lists and ours name
/// the keys of the records, not the IDs.
fn listed_actors(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    pos: ChunkPos,
    digest: &[u8],
) -> StorageResult<Listed> {
    let mut listed = Listed::default();
    let mut seen = HashSet::new();
    for key in digest.chunks_exact(8) {
        let key: [u8; 8] = key.try_into().expect("8 bytes");
        let mut record = get(keys::entity_data_key(key))?;
        if record.is_none() {
            // An actor of this list that was saved with another chunk since took
            // its former key away, and may have come back: the server stopped before
            // this list was written again.
            let unique_id = keys::actor_of_former_key(key);
            record = get(keys::entity_data_key(keys::actor_key(unique_id)))?
                .filter(|nbt| unique_id_of(nbt) == Some(unique_id));
            if record.is_some() && seen.contains(&unique_id) {
                continue;
            }
        }
        let Some(nbt) = record else {
            tracing::warn!(
                chunk = ?(pos.x, pos.z),
                key = %format_args!("{:016x}", u64::from_be_bytes(key)),
                "Actor listed by the chunk digest has no record; skipping it"
            );
            continue;
        };
        // One that cannot be read at all keeps its key.
        let unique_id = unique_id_of(&nbt).unwrap_or_else(|| keys::actor_of_key(key));
        let right = keys::actor_key(unique_id);
        if key != right {
            listed.elsewhere.push((unique_id, key));
        }
        // What this server left behind when BDS saved the actor since.
        let former = keys::former_actor_key(unique_id);
        if former != key && former != right && is_of(&get, former, unique_id)? {
            listed.elsewhere.push((unique_id, former));
        }
        if seen.insert(unique_id) {
            listed.actors.push(StoredActor { unique_id, nbt });
        }
    }
    Ok(listed)
}

/// The actors of the chunk at `pos`: those it lists, and those an older game put into one
/// record. `None` without either.
fn actors_at(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    other_keys: &OtherKeys,
    pos: ChunkPos,
    dim: i32,
) -> StorageResult<Option<Vec<StoredActor>>> {
    let old = get(keys::chunk_key(pos, dim, &[keys::KEY_OLD_ACTORS]))?;
    actors_with_old(get, other_keys, pos, dim, old.as_deref())
}

fn actors_with_old(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    other_keys: &OtherKeys,
    pos: ChunkPos,
    dim: i32,
    old_record: Option<&[u8]>,
) -> StorageResult<Option<Vec<StoredActor>>> {
    let mut found = None;
    if let Some(digest) = get(keys::entity_ids_key(pos, dim))? {
        if digest.len() % 8 != 0 {
            return Err(StorageError::Deserialization(format!(
                "chunk ({}, {}) actor digest is {} bytes, not a list of 8-byte keys",
                pos.x,
                pos.z,
                digest.len()
            )));
        }
        let listed = listed_actors(&get, pos, &digest)?;
        let mut other_keys = other_keys.lock();
        for (unique_id, key) in listed.elsewhere {
            let keys = other_keys.entry(unique_id).or_default();
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        found = Some(listed.actors);
    }
    let Some(data) = old_record else {
        return Ok(found);
    };
    let old = old_actors(data).map_err(|e| {
        StorageError::Deserialization(format!("chunk ({}, {}) actors: {e}", pos.x, pos.z))
    })?;
    let mut actors = found.unwrap_or_default();
    for mut actor in old {
        let id = actor.unique_id;
        // One in both was saved again since.
        if actors.iter().any(|actor| actor.unique_id == id) {
            continue;
        }
        // It was saved with another chunk since, and the server stopped before this one
        // was: what it is now is there.
        let since = get(keys::entity_data_key(keys::actor_key(id)))?;
        if let Some(nbt) = since.filter(|nbt| unique_id_of(nbt) == Some(id)) {
            actor.nbt = nbt;
        }
        actors.push(actor);
    }
    Ok(Some(actors))
}

/// Decode concatenated block entity disk NBT records for the chunk at `pos`.
fn decode_block_entities(data: &[u8], pos: ChunkPos) -> StorageResult<Vec<BlockEntity>> {
    // A hive has the records of its bees in it.
    let data = without_storage_keys(data);
    let mut input = &data[..];
    let mut out = Vec::new();
    while !input.is_empty() {
        out.push(BlockEntity::read_disk_nbt(&mut input).map_err(|e| {
            StorageError::Deserialization(format!("chunk ({}, {}) block entity: {e}", pos.x, pos.z))
        })?);
    }
    Ok(out)
}

/// The block entities stored for the chunk at `pos`.
fn block_entities_at(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    pos: ChunkPos,
    dim: i32,
) -> StorageResult<Vec<BlockEntity>> {
    let Some(data) = get(keys::block_entities_key(pos, dim))? else {
        return Ok(Vec::new());
    };
    decode_block_entities(&data, pos)
}

/// Where else the actors `written` have records.
fn keys_to_leave(other_keys: &OtherKeys, written: &[i64]) -> Vec<(i64, [u8; 8])> {
    let other_keys = other_keys.lock();
    if other_keys.is_empty() {
        return Vec::new();
    }
    written
        .iter()
        .filter_map(|id| Some((*id, other_keys.get(id)?)))
        .flat_map(|(id, keys)| keys.iter().map(move |key| (id, *key)))
        .collect()
}

/// Whether the record under `key` is one of the actor `unique_id`.
fn is_of(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    key: [u8; 8],
    unique_id: i64,
) -> StorageResult<bool> {
    let record = get(keys::entity_data_key(key))?;
    Ok(
        record
            .is_some_and(|nbt| unique_id_of(&nbt).unwrap_or(keys::actor_of_key(key)) == unique_id),
    )
}

/// Whether the chunk at `pos` is stored with a version we never wrote. So a chunk of a
/// BDS from before the hash is known, until we save it.
fn has_version_of_bds(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    pos: ChunkPos,
    dim: i32,
) -> StorageResult<bool> {
    let version = get(keys::version_key(pos, dim))?;
    let old = || get(keys::chunk_key(pos, dim, &[keys::KEY_OLD_VERSION]));
    Ok(match version {
        Some(version) => version != [keys::CHUNK_VERSION],
        None => old()?.is_some(),
    })
}

/// Chunk-prefixed LevelDB records collected in a single sequential prefix scan.
#[derive(Default)]
struct ChunkRecords {
    version: Option<Vec<u8>>,
    old_version: Option<Vec<u8>>,
    has_metadata_hash: bool,
    data_3d: Option<Vec<u8>>,
    data_2d: Option<Vec<u8>>,
    subchunks: Vec<(i8, Vec<u8>)>,
    block_entities: Option<Vec<u8>>,
    old_actors: Option<Vec<u8>>,
    queued_ticks: Option<Vec<u8>>,
    random_ticks: Option<Vec<u8>>,
    bds_structures: Option<Vec<u8>>,
}

impl ChunkRecords {
    fn has_version_of_bds(&self) -> bool {
        match &self.version {
            Some(version) => version.as_slice() != [keys::CHUNK_VERSION],
            None => self.old_version.is_some(),
        }
    }
}

/// Smallest and largest chunk-prefixed tag bytes read by [`scan_chunk_prefix`].
const MIN_CHUNK_TAG: u8 = keys::KEY_3D_DATA; // 0x2b
const MAX_CHUNK_TAG: u8 = keys::KEY_BDS_STRUCTURES; // 0x77

/// Collect every chunk-prefixed record for `(pos, dim)` in one LevelDB prefix scan.
///
/// Starting at `[chunk_prefix(pos, dim), MIN_CHUNK_TAG]` skips past Nether/End
/// dimension keys (`0x01`/`0x02`) that share the 8-byte Overworld `(x, z)`
/// prefix, and matching exact suffix lengths guarantees no cross-dimension
/// collisions for any dimension id.
fn scan_chunk_prefix(
    db: &DB,
    read_opts: &ReadOptions,
    pos: ChunkPos,
    dim: i32,
    section_y_range: Range<i32>,
) -> StorageResult<ChunkRecords> {
    let start = keys::chunk_key(pos, dim, &[MIN_CHUNK_TAG]);
    let prefix = &start[..start.len() - 1];

    let mut records = ChunkRecords::default();
    let mut iter = db.iter(read_opts);
    iter.seek(&start);
    while iter.valid() {
        let Some(key) = iter.key_bytes() else {
            break;
        };
        if !key.starts_with(prefix) {
            break;
        }
        let suffix = &key[prefix.len()..];
        if suffix.first().is_some_and(|&tag| tag > MAX_CHUNK_TAG) {
            break;
        }
        match suffix {
            [keys::KEY_VERSION] => records.version = iter.value(),
            [keys::KEY_OLD_VERSION] => records.old_version = iter.value(),
            [keys::KEY_METADATA_HASH] => records.has_metadata_hash = true,
            [keys::KEY_3D_DATA] => records.data_3d = iter.value(),
            [keys::KEY_2D_DATA] => records.data_2d = iter.value(),
            [keys::KEY_SUBCHUNK, y_byte] => {
                let y_index = *y_byte as i8;
                if section_y_range.contains(&i32::from(y_index))
                    && let Some(data) = iter.value()
                {
                    records.subchunks.push((y_index, data));
                }
            }
            [keys::KEY_BLOCK_ENTITIES] => records.block_entities = iter.value(),
            [keys::KEY_OLD_ACTORS] => records.old_actors = iter.value(),
            [keys::KEY_QUEUED_TICKS] => records.queued_ticks = iter.value(),
            [keys::KEY_RANDOM_TICKS] => records.random_ticks = iter.value(),
            [keys::KEY_BDS_STRUCTURES] => records.bds_structures = iter.value(),
            _ => {}
        }
        iter.next_native();
    }
    iter.status().map_err(StorageError::Database)?;
    // Match `Chunk::section_y_indices()` order (signed ascending Y).
    records.subchunks.sort_by_key(|(y, _)| *y);
    Ok(records)
}

/// The structures the chunk at `pos` was saved with. Those of the kinds BDS lists
/// are in BDS's record, which BDS spawns by and may change; the others in ours. A
/// chunk BDS made never has them guessed from the seed: another generator made it.
/// `None` for a chunk of ours from before the records.
fn structures(
    get: impl Fn(Vec<u8>) -> StorageResult<Option<Vec<u8>>>,
    records: &ChunkRecords,
    pos: ChunkPos,
    dim: i32,
) -> StorageResult<Option<Known>> {
    let unreadable = |whose: &str| {
        tracing::warn!(
            chunk = ?(pos.x, pos.z),
            whose,
            "The record of the chunk's structures is unreadable"
        );
    };
    let ours = get(keys::structures_key(pos, dim))?.and_then(|record| {
        let known = known_structures::decode(pos, &record);
        if known.is_none() {
            unreadable("ours");
        }
        known
    });
    let Some(record) = records.bds_structures.as_deref() else {
        // Ours has the kinds of BDS too when it was written before BDS's record was.
        if ours.is_some() {
            return Ok(ours);
        }
        let by_bds = records.has_metadata_hash
            || get(keys::of_bds_key(pos, dim))?.is_some()
            || records.has_version_of_bds();
        return Ok(by_bds.then(Known::default));
    };
    let Some(mut known) = bds_structures::decode(pos, record) else {
        unreadable("of BDS");
        return Ok(Some(ours.unwrap_or_default()));
    };
    let listed = known.len();
    for structure in ours.iter().flat_map(|ours| ours.iter()) {
        if known[..listed]
            .iter()
            .all(|of_bds| of_bds.name != structure.name)
        {
            known.push(structure.clone());
        }
    }
    Ok(Some(known.into()))
}

/// What to write over BDS's record in `stored`, one that can be read, when the chunk at
/// `pos` is saved knowing `known`. `None` leaves what is there, byte for byte, as it
/// says the same. `hold_back`: a chunk without a record gets the one that keeps BDS
/// from adding structures.
fn new_bds_record(
    pos: ChunkPos,
    stored: Option<&[u8]>,
    known: &[KnownStructure],
    hold_back: bool,
) -> Option<Vec<u8>> {
    let content = |record: &[u8]| bds_structures::content(pos, record);
    let record = bds_structures::encode(pos, known);
    let known = record.as_deref().map(content).unwrap_or_default();
    let changed = match stored {
        Some(stored) => content(stored) != known,
        None => hold_back || !known.is_empty(),
    };
    changed.then(|| record.unwrap_or_else(|| bds_structures::NOTHING.to_vec()))
}

/// What the database is to have under some keys: a value, or no record.
type Records = BTreeMap<Vec<u8>, Option<Vec<u8>>>;

/// Keys arrive in byte order. Skip unrelated records and treat a gap as an absent key.
fn matches_stored(iter: &mut DBIterator<'_>, key: &[u8], value: Option<&[u8]>) -> bool {
    while let Some(old) = iter.key_bytes() {
        match old.cmp(key) {
            Ordering::Less => iter.next_native(),
            Ordering::Equal => return iter.value_bytes() == value,
            Ordering::Greater => break,
        }
    }
    value.is_none()
}

/// Compare the sorted chunk keys in one forward scan. Actor-only saves skip terrain entirely.
fn write_changed(
    db: &Database,
    terrain: Option<(ChunkPos, i32)>,
    prepare: impl FnOnce(&DB, &ReadOptions) -> StorageResult<Records>,
) -> StorageResult<()> {
    let mut batch = WriteBatch::new();
    let changed = db.read(|db| {
        let read = ReadOptions::new();
        let records = prepare(db, &read)?;
        let mut scan = terrain.map(|(pos, dim)| {
            let range = keys::biome_key(pos, dim)..=keys::bds_structures_key(pos, dim);
            let mut iter = db.iter(&read);
            iter.seek(range.start());
            (range, iter)
        });
        let mut changed = false;
        for (key, value) in records {
            let same = if let Some((range, iter)) = &mut scan
                && range.contains(&key)
            {
                matches_stored(iter, &key, value.as_deref())
            } else {
                db.get(&key, &read).map_err(StorageError::Database)? == value
            };
            if !same {
                changed = true;
                match value {
                    Some(value) => batch.put(&key, &value),
                    None => batch.delete(&key),
                }
            }
        }
        if let Some((_, iter)) = scan {
            iter.status().map_err(StorageError::Database)?;
        }
        Ok(changed)
    })?;
    if changed { db.write(&batch) } else { Ok(()) }
}

/// Puts the structures `known` of the chunk at `pos` into `records`: those BDS lists into
/// BDS's record, the others into ours. A record of BDS that cannot be read stays for
/// who can read it, and ours has them all.
fn put_structures(
    db: &DB,
    read: &ReadOptions,
    records: &mut Records,
    pos: ChunkPos,
    dim: i32,
    known: &[KnownStructure],
) -> StorageResult<()> {
    let get = |key: Vec<u8>| db.get(&key, read).map_err(StorageError::Database);
    let key = keys::bds_structures_key(pos, dim);
    let stored = db.get(&key, read).map_err(StorageError::Database)?;
    let readable = stored
        .as_deref()
        .is_none_or(|record| bds_structures::decode(pos, record).is_some());
    let ours: Vec<_> = known
        .iter()
        .filter(|structure| !readable || !bds_structures::lists(structure))
        .cloned()
        .collect();
    records.insert(
        keys::structures_key(pos, dim),
        Some(known_structures::encode(&ours)),
    );
    if !readable {
        return Ok(());
    }
    // A chunk BDS made has what its seed says already, and no record BDS made in the
    // End was seen.
    let mut hold_back = stored.is_none()
        && !matches!(Dimension::try_from(dim), Ok(Dimension::TheEnd))
        && !has_key_of_bds(get, pos, dim)?;
    if hold_back && has_version_of_bds(get, pos, dim)? {
        // This save takes the version away.
        records.insert(keys::of_bds_key(pos, dim), Some(vec![1]));
        hold_back = false;
    }
    if let Some(record) = new_bds_record(pos, stored.as_deref(), known, hold_back) {
        records.insert(key, Some(record));
    }
    Ok(())
}

/// The waits in `record` of the chunk at `pos`. One that cannot be read is none: the
/// blocks are all there, and go on at a change or a random tick.
fn waiting(record: &[u8], pos: ChunkPos) -> Vec<PendingTick> {
    pending_ticks::decode(record, (pos.x, pos.z)).unwrap_or_else(|error| {
        tracing::warn!(chunk = ?(pos.x, pos.z), error, "unreadable waiting ticks; skipping them");
        Vec::new()
    })
}

#[async_trait]
impl WorldProvider for LevelDBWorldProvider {
    async fn load_column(&self, pos: ChunkPos, dim: i32) -> StorageResult<Option<ChunkColumn>> {
        self.wait_for_column(pos, dim).await;
        let db = self.db.clone();
        let other_keys = self.other_keys.clone();

        let read = move |db: &DB| -> StorageResult<Option<ChunkColumn>> {
            let read_opts = ReadOptions::new();

            let get = |key: Vec<u8>| db.get(&key, &read_opts).map_err(StorageError::Database);
            match is_stored(get, pos, dim) {
                Ok(true) => {
                    // Chunk exists - load all chunk-prefixed records in one scan.
                    let mut chunk = Chunk::new(pos.x, pos.z);
                    let bounds = chunk.block_bounds();
                    let section_y_range = (bounds.start >> 4)..(bounds.end >> 4);
                    let records = scan_chunk_prefix(db, &read_opts, pos, dim, section_y_range)?;

                    // A fresh chunk spans all physical storage, so this reads
                    // every section any dimension can have stored. A missing
                    // subchunk is air. One that can't be read or
                    // decoded fails the whole load (as BlazeDB does): loading
                    // it as air would let the next save of the column write
                    // air over the stored blocks.
                    for (y_index, data) in &records.subchunks {
                        chunk
                            .decode_subchunk(i32::from(*y_index), data)
                            .map_err(|e| {
                                StorageError::Deserialization(format!(
                                    "chunk ({}, {}) subchunk y={y_index}: {e}",
                                    pos.x, pos.z
                                ))
                            })?;
                    }

                    // Missing Data3D keeps the default biomes; an unreadable or
                    // malformed value fails the load rather than losing biomes.
                    if let Some(data) = records.data_3d.as_deref() {
                        // Legacy: unastar used to store `Chunk::encode_biomes()` (the
                        // LevelChunk network layout) under Data3D. A real Data3D value
                        // starts with a 512-byte height map, so a shorter value is read
                        // as that legacy layout, and only if it parses exactly (24
                        // storages, a zero border count, no other bytes).
                        let decoded = if data.len() < DATA3D_HEIGHTMAP_LEN {
                            chunk.decode_biomes_network(data).map_err(|e| {
                                format!(
                                    "{} bytes is shorter than the {DATA3D_HEIGHTMAP_LEN}-byte height map and not unastar's legacy network layout: {e}",
                                    data.len()
                                )
                            })
                        } else {
                            chunk.decode_biomes_disk_of(data, &height_of(dim))
                        };
                        decoded.map_err(|e| {
                            StorageError::Deserialization(format!(
                                "chunk ({}, {}) Data3D: {e}",
                                pos.x, pos.z
                            ))
                        })?;
                    } else if let Some(data) = records.data_2d.as_deref() {
                        chunk.decode_biomes_2d(data).map_err(|e| {
                            StorageError::Deserialization(format!(
                                "chunk ({}, {}) Data2D: {e}",
                                pos.x, pos.z
                            ))
                        })?;
                    }

                    if let Some(data) = records.block_entities.as_deref() {
                        for entity in decode_block_entities(data, pos)? {
                            let position = entity.position();
                            if !chunk.set_block_entity(entity) {
                                return Err(StorageError::Deserialization(format!(
                                    "block entity {position:?} is outside chunk ({}, {})",
                                    pos.x, pos.z
                                )));
                            }
                        }
                    }

                    if let Some(known) = structures(get, &records, pos, dim)? {
                        chunk.set_known_structures(known);
                    }

                    chunk.name_old_skulls();
                    if let Some([mark]) = get(keys::unshaped_key(pos, dim))?.as_deref() {
                        chunk.read_unshaped_mark(*mark);
                    }
                    let queued = records
                        .queued_ticks
                        .as_deref()
                        .map_or_else(Vec::new, |data| waiting(data, pos));
                    let random = records
                        .random_ticks
                        .as_deref()
                        .map_or_else(Vec::new, |data| waiting(data, pos));
                    chunk.set_pending_ticks(PendingTicks { queued, random });

                    let mut column = ChunkColumn::new(chunk);
                    // Actors live under `actorprefix<key>` records listed by the
                    // chunk's `digp` digest of concatenated 8-byte keys.
                    column.actors =
                        actors_with_old(get, &other_keys, pos, dim, records.old_actors.as_deref())?
                            .unwrap_or_default();
                    Ok(Some(column))
                }
                Ok(false) => Ok(None),
                Err(e) => Err(e),
            }
        };
        task::spawn_blocking(move || db.read(read))
            .await
            .map_err(|e| StorageError::Database(format!("Join error: {e}")))?
    }

    async fn load_groundless(&self, pos: ChunkPos, dim: i32) -> StorageResult<Groundless> {
        self.wait_for_column(pos, dim).await;
        let (db, other_keys) = (self.db.clone(), self.other_keys.clone());
        let read = move |db: &DB| {
            let options = ReadOptions::new();
            let get = |key: Vec<u8>| db.get(&key, &options).map_err(StorageError::Database);
            Ok(Groundless {
                actors: actors_at(get, &other_keys, pos, dim)?,
                block_entities: block_entities_at(get, pos, dim)?,
            })
        };
        task::spawn_blocking(move || db.read(read))
            .await
            .map_err(|e| StorageError::Database(format!("Join error: {e}")))?
    }

    async fn some_columns(
        &self,
        dim: i32,
        bounds: WorldBounds,
        most: usize,
    ) -> StorageResult<Vec<ChunkPos>> {
        let find = move |db: &DB| {
            let read = ReadOptions::new();
            let mut entries = db.iter(&read);
            entries.seek_to_first();
            let mut found = Vec::new();
            while found.len() < most && entries.valid() {
                let key = entries.key_bytes();
                let chunk = key.and_then(|key| keys::chunk_of_version_key(key, dim));
                found.extend(chunk.filter(|pos| bounds.contains(*pos)));
                entries.next_native();
            }
            entries.status().map_err(StorageError::Database)?;
            Ok(found)
        };
        let db = self.db.clone();
        task::spawn_blocking(move || db.read(find))
            .await
            .map_err(|e| StorageError::Database(format!("Join error: {e}")))?
    }

    async fn save_column(&self, pos: ChunkPos, dim: i32, col: &ChunkColumn) -> StorageResult<()> {
        if let Some(state) = col.chunk.unknown_block_state() {
            return Err(StorageError::Serialization(format!(
                "chunk ({}, {}) holds block state {state}, which is not a canonical state",
                pos.x, pos.z
            )));
        }
        let pending = self.pending_save(pos, dim);
        let mut records = Records::new();
        // What the chunk had where older versions keep it is in the records of
        // today now; left behind, an actor would be there twice.
        for old in [
            keys::KEY_OLD_VERSION,
            keys::KEY_2D_DATA,
            keys::KEY_OLD_ACTORS,
        ] {
            records.insert(keys::chunk_key(pos, dim, &[old]), None);
        }
        records.insert(keys::version_key(pos, dim), Some(vec![keys::CHUNK_VERSION]));
        // Finalisation (2 = populated)
        let populated = 2u32.to_le_bytes().to_vec();
        records.insert(keys::finalisation_key(pos, dim), Some(populated));

        if !col.terrain_stored {
            let biomes = col.chunk.encode_biomes_disk_of(&height_of(dim));
            records.insert(keys::biome_key(pos, dim), Some(biomes));
            // Every section of the column: its record as BDS saves it, or none for
            // a section of air (BDS keeps no record for one, so an older record of
            // a section cleared since is deleted).
            for (y_index, record) in col.chunk.stored_sections() {
                records.insert(keys::subchunk_key(pos, dim, y_index), record);
            }
        }

        let mut block_entities = Vec::new();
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
            entity
                .write_disk_nbt(&mut block_entities)
                .map_err(|e| StorageError::Serialization(format!("block entity: {e}")))?;
        }
        let some = |list: Vec<u8>| Some(list).filter(|list| !list.is_empty());
        records.insert(keys::block_entities_key(pos, dim), some(block_entities));

        let unshaped = col.chunk.unshaped_mark().map(|mark| vec![mark]);
        records.insert(keys::unshaped_key(pos, dim), unshaped);

        // What waits now is all that waits.
        let waits = col.chunk.pending_ticks();
        let waits = [&waits.queued, &waits.random].map(|ticks| pending_ticks::encode(ticks));
        records.extend(keys::pending_ticks_keys(pos, dim).into_iter().zip(waits));

        // The digest replaces the chunk's actor list; records of actors
        // that are gone for good are deleted.
        for &id in &col.removed_actors {
            records.insert(keys::entity_data_key(keys::actor_key(id)), None);
        }
        let mut written = Vec::with_capacity(col.actors.len() + col.removed_actors.len());
        let mut actor_digest = Vec::with_capacity(col.actors.len() * 8);
        for actor in &col.actors {
            let key = keys::actor_key(actor.unique_id);
            actor_digest.extend_from_slice(&key);
            records.insert(keys::entity_data_key(key), Some(actor.nbt.clone()));
            written.push(actor.unique_id);
        }
        records.insert(keys::entity_ids_key(pos, dim), some(actor_digest));
        written.extend_from_slice(&col.removed_actors);
        let other_keys = self.other_keys.clone();
        let known = col.chunk.known_structures().map(<[_]>::to_vec);

        let terrain = (!col.terrain_stored).then_some((pos, dim));
        self.ordered_write(move |db| {
            let _pending = pending;
            let former = keys_to_leave(&other_keys, &written);
            write_changed(db, terrain, |db, read| {
                if let Some(known) = known {
                    put_structures(db, read, &mut records, pos, dim, &known)?;
                }
                let get = |key: Vec<u8>| db.get(&key, read).map_err(StorageError::Database);
                for (unique_id, key) in former {
                    // A replacement in storage or in this batch takes precedence.
                    if is_of(get, key, unique_id)? {
                        records.entry(keys::entity_data_key(key)).or_insert(None);
                    }
                }
                Ok(records)
            })?;
            let mut other_keys = other_keys.lock();
            for unique_id in &written {
                other_keys.remove(unique_id);
            }
            Ok(())
        })
        .await
    }

    async fn flush(&self) -> StorageResult<()> {
        self.ordered_write(Database::compact).await
    }

    /// Nothing to do: a finished write is in LevelDB's log, which the next
    /// open replays. ([`Self::flush`] compacts the whole database.)
    async fn checkpoint(&self) -> StorageResult<()> {
        Ok(())
    }

    async fn hold_files(&self) -> StorageResult<()> {
        self.blocking(Database::hold).await
    }

    async fn release_files(&self) -> StorageResult<()> {
        self.blocking(|db| {
            db.release();
            Ok(())
        })
        .await
    }

    async fn close(&self) -> StorageResult<()> {
        self.ordered_write(|db| {
            db.release();
            db.sync()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::leveldb::logged_writes;
    use crate::world::chunk::blocks;
    use crate::world::generator::QuartBiomes;

    fn put(provider: &LevelDBWorldProvider, key: &[u8], value: &[u8]) {
        let mut batch = WriteBatch::new();
        batch.put(key, value);
        provider.db.write(&batch).expect("write");
    }

    /// Save an empty column, replace its Data3D value with `data3d` and load it back.
    async fn load_with_data3d(data3d: &[u8]) -> StorageResult<Option<ChunkColumn>> {
        let dir = std::env::temp_dir().join(format!("unastar-leveldb-{}", uuid::Uuid::new_v4()));
        let provider = LevelDBWorldProvider::open(&dir).expect("open leveldb");
        let pos = ChunkPos::new(1, 2);
        provider
            .save_column(pos, 0, &ChunkColumn::new(Chunk::new(pos.x, pos.z)))
            .await
            .expect("save column");
        put(&provider, &keys::biome_key(pos, 0), data3d);
        let loaded = provider.load_column(pos, 0).await;
        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
        loaded
    }

    #[tokio::test]
    async fn legacy_network_data3d_loads_with_its_biomes() {
        let mut quarts = QuartBiomes::filled(1);
        for qz in 0..4 {
            for qx in 0..4 {
                for qy in 40..44 {
                    quarts.set(qx, qy, qz, 2);
                }
            }
        }
        let mut chunk = Chunk::new(1, 2);
        chunk.set_biomes_from_quarts(&quarts, u32::from);
        let network = chunk.encode_biomes();
        assert!(network.len() < DATA3D_HEIGHTMAP_LEN);

        let loaded = load_with_data3d(&network)
            .await
            .expect("legacy Data3D loads")
            .expect("column exists");
        assert_eq!(loaded.chunk.biome_at(0, 95, 0), Some(1));
        assert_eq!(loaded.chunk.biome_at(0, 96, 0), Some(2));
        assert_eq!(loaded.chunk.biome_at(15, 111, 15), Some(2));
        assert_eq!(loaded.chunk.biome_at(15, 112, 15), Some(1));
    }

    #[tokio::test]
    async fn short_garbage_data3d_is_an_error() {
        // 15 single-value network storages: parses until it runs out of sections.
        let garbage = [1u8, 2].repeat(15);
        assert!(matches!(
            load_with_data3d(&garbage).await,
            Err(StorageError::Deserialization(_))
        ));
    }

    #[tokio::test]
    async fn actors_are_stored_under_a_chunk_digest_and_removed_records_are_deleted() {
        let dir = std::env::temp_dir().join(format!("unastar-leveldb-{}", uuid::Uuid::new_v4()));
        let provider = LevelDBWorldProvider::open(&dir).expect("open leveldb");
        let pos = ChunkPos::new(-3, 4);
        let actor = |unique_id: i64| StoredActor {
            unique_id,
            nbt: vec![10, 0, 0, 0, unique_id as u8],
        };
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        column.actors = vec![actor(-4294967295), actor(7)];
        provider.save_column(pos, 0, &column).await.unwrap();

        let digest = provider
            .db
            .get(&keys::entity_ids_key(pos, 0))
            .unwrap()
            .expect("digp record");
        let mut expected = keys::actor_key(-4294967295).to_vec();
        expected.extend_from_slice(&keys::actor_key(7));
        assert_eq!(digest, expected);
        let loaded = provider.load_column(pos, 0).await.unwrap().unwrap();
        assert_eq!(loaded.actors, column.actors);

        column.actors = vec![actor(7)];
        column.removed_actors = vec![-4294967295];
        provider.save_column(pos, 0, &column).await.unwrap();
        let loaded = provider.load_column(pos, 0).await.unwrap().unwrap();
        assert_eq!(loaded.actors, [actor(7)]);
        assert!(
            provider
                .db
                .get(&keys::entity_data_key(keys::actor_key(-4294967295)))
                .unwrap()
                .is_none()
        );

        column.actors.clear();
        column.removed_actors = vec![7];
        provider.save_column(pos, 0, &column).await.unwrap();
        assert!(
            provider
                .db
                .get(&keys::entity_ids_key(pos, 0))
                .unwrap()
                .is_none()
        );
        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Comparing a full column takes one database read guard, even for absent sections.
    #[tokio::test]
    async fn column_comparison_work_budget() -> StorageResult<()> {
        use std::sync::atomic::Ordering::Relaxed;

        let dir = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(dir.path())?;
        let pos = ChunkPos::new(-7, 3);
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        column.chunk.fill_layers(-64..192, *blocks::STONE);
        column.chunk.set_known_structures(Known::default());
        provider.save_column(pos, 0, &column).await?;
        assert_eq!(provider.db.reads.load(Relaxed), 1);
        // This dimension's keys sort between two Overworld sections.
        let other = keys::version_key(pos, i32::from(keys::KEY_SUBCHUNK));
        put(&provider, &other, &[keys::CHUNK_VERSION]);
        provider.flush().await?;
        let before = provider.db.reads.load(Relaxed);
        column.chunk.set_block(1, -60, 2, *blocks::DIRT);
        provider.save_column(pos, 0, &column).await?;
        assert_eq!(provider.db.reads.load(Relaxed) - before, 1);
        drop(provider);

        let reopened = LevelDBWorldProvider::open(dir.path())?;
        assert_eq!(reopened.db.get(&other)?, Some(vec![keys::CHUNK_VERSION]));
        let loaded = reopened.load_column(pos, 0).await?.unwrap();
        assert!(
            loaded
                .chunk
                .stored_sections()
                .eq(column.chunk.stored_sections())
        );
        assert_eq!(
            loaded.chunk.encode_biomes_disk(),
            column.chunk.encode_biomes_disk()
        );
        let before = logged_writes(dir.path());
        reopened.save_column(pos, 0, &loaded).await?;
        assert_eq!(logged_writes(dir.path()), before);
        Ok(())
    }

    /// A single blocking worker makes the order of submitted jobs observable.
    fn one_worker(test: impl Future<Output = StorageResult<()>>) -> StorageResult<()> {
        tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()?
            .block_on(test)
    }

    /// Submit work once and leave the future parked until the test polls it again.
    fn poll_once<F: Future + Unpin>(future: &mut F) -> std::task::Poll<F::Output> {
        use std::task::{Context, Waker};

        std::pin::Pin::new(future).poll(&mut Context::from_waker(Waker::noop()))
    }

    /// Keep the first write in flight until the sender drops.
    fn pause_worker() -> tokio::sync::oneshot::Sender<()> {
        let (resume, wait) = tokio::sync::oneshot::channel();
        task::spawn_blocking(move || wait.blocking_recv());
        resume
    }

    /// A released read must finish in one worker turn, even with other saves still parked.
    async fn finish_read<F: Future + Unpin>(read: &mut F) -> F::Output {
        use std::task::Poll;

        if let Poll::Ready(result) = poll_once(read) {
            return result;
        }
        task::spawn_blocking(|| ()).await.unwrap();
        let Poll::Ready(result) = poll_once(read) else {
            panic!("read still blocked after its saves ended");
        };
        result
    }

    /// Only reads of a queued column wait for it, including reads of actors without terrain.
    #[test]
    fn queued_saves_work_budget() -> StorageResult<()> {
        use std::task::Poll;

        one_worker(async {
            let dir = tempfile::tempdir().unwrap();
            let provider = LevelDBWorldProvider::open(dir.path())?;
            let mut columns: Vec<_> = (0..16)
                .map(|x| ChunkColumn::new(Chunk::new(x, 0)))
                .collect();
            let pos = ChunkPos::new(1, 0);
            columns[1].actors.push(cow(42));
            columns[1].chunk.set_block(3, 64, 5, *blocks::STONE);
            let mut saves: Vec<_> = columns
                .iter()
                .map(|column| provider.save_column(ChunkPos::new(column.chunk.x, 0), 0, column))
                .collect();

            let pause = pause_worker();
            for save in &mut saves {
                assert!(poll_once(save).is_pending());
            }
            let mut same = provider.load_column(pos, 0);
            let mut actors = provider.load_groundless(pos, 0);
            let mut elsewhere = provider.load_column(ChunkPos::new(1, 1), 0);
            let mut nether = provider.load_column(pos, 1);
            assert!(poll_once(&mut same).is_pending());
            assert!(poll_once(&mut actors).is_pending());
            assert!(poll_once(&mut elsewhere).is_pending());
            assert!(poll_once(&mut nether).is_pending());
            drop(pause);

            // This scan finishes after every read already submitted to the worker.
            let before_read = provider
                .some_columns(0, WorldBounds::Infinite, columns.len())
                .await?;
            assert_eq!(before_read, [ChunkPos::new(0, 0)]);
            assert!(matches!(poll_once(&mut elsewhere), Poll::Ready(Ok(None))));
            assert!(matches!(poll_once(&mut nether), Poll::Ready(Ok(None))));
            assert!(poll_once(&mut same).is_pending());
            assert!(poll_once(&mut actors).is_pending());
            for save in saves.drain(..2) {
                save.await?;
            }
            let loaded = finish_read(&mut same).await?.unwrap();
            assert_eq!(loaded.chunk.get_block(3, 64, 5), *blocks::STONE);
            assert_eq!(
                finish_read(&mut actors).await?.actors.unwrap(),
                columns[1].actors
            );
            for save in saves {
                save.await?;
            }
            let all = provider
                .some_columns(0, WorldBounds::Infinite, columns.len())
                .await?;
            assert_eq!(all.len(), columns.len());
            Ok(())
        })
    }

    /// A cancelled queued save must release its readers, but a detached worker still owes a write.
    #[test]
    fn cancelled_saves_release_readers_after_the_last_write() -> StorageResult<()> {
        one_worker(async {
            let dir = tempfile::tempdir().unwrap();
            let provider = LevelDBWorldProvider::open(dir.path())?;
            let pos = ChunkPos::new(-3, 2);
            let first = column_of(pos, &[cow(42)]);
            let second = column_of(pos, &[]);
            let pause = pause_worker();
            let mut active = provider.save_column(pos, 0, &first);
            let mut queued = provider.save_column(pos, 0, &second);
            assert!(poll_once(&mut active).is_pending());
            assert!(poll_once(&mut queued).is_pending());
            let mut read = provider.load_column(pos, 0);
            assert!(poll_once(&mut read).is_pending());
            drop(active);
            drop(pause);
            task::spawn_blocking(|| ()).await.unwrap();
            assert!(poll_once(&mut read).is_pending());

            drop(queued);
            assert_eq!(finish_read(&mut read).await?.unwrap().actors, first.actors);
            Ok(())
        })
    }

    /// Neither compaction nor close may finish before an already submitted save.
    fn queued_save_barrier(close: bool) -> StorageResult<()> {
        one_worker(async {
            let dir = tempfile::tempdir().unwrap();
            let provider = LevelDBWorldProvider::open(dir.path())?;
            let a = ChunkPos::new(0, 0);
            let b = ChunkPos::new(1, 0);
            let first = column_of(a, &[]);
            let second = column_of(b, &[]);
            let pause = pause_worker();
            let mut active = provider.save_column(a, 0, &first);
            let mut queued = provider.save_column(b, 0, &second);
            let mut barrier = if close {
                provider.close()
            } else {
                provider.flush()
            };
            assert!(poll_once(&mut active).is_pending());
            assert!(poll_once(&mut queued).is_pending());
            assert!(poll_once(&mut barrier).is_pending());
            drop(pause);
            active.await?;

            // Close can release a backup hold and sync in separate jobs.
            for _ in 0..2 {
                task::spawn_blocking(|| ()).await.unwrap();
                assert!(poll_once(&mut barrier).is_pending());
            }
            queued.await?;
            barrier.await?;
            assert!(provider.db.get(&keys::version_key(b, 0))?.is_some());
            Ok(())
        })
    }

    #[test]
    fn flush_waits_for_queued_saves() -> StorageResult<()> {
        queued_save_barrier(false)
    }

    #[test]
    fn close_waits_for_queued_saves() -> StorageResult<()> {
        queued_save_barrier(true)
    }

    /// A new chunk is written whole. After that a save writes only what changed: the actor
    /// that moved, or the section a block was placed in.
    #[tokio::test]
    async fn a_save_writes_only_the_records_that_changed() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(5, -6);
        let section = |y| keys::subchunk_key(pos, 0, y);
        let record = |id| keys::entity_data_key(keys::actor_key(id));
        let writes = async |column: &ChunkColumn| {
            let before = logged_writes(directory.path()).len();
            provider.save_column(pos, 0, column).await.unwrap();
            let mut written = logged_writes(directory.path()).split_off(before);
            written.sort();
            written
                .into_iter()
                .map(|(key, value)| (key, value.is_some()))
                .collect::<Vec<_>>()
        };
        let sorted = |mut keys: Vec<(Vec<u8>, bool)>| {
            keys.sort();
            keys
        };

        let mut quarts = QuartBiomes::filled(1);
        quarts.set(2, 40, 3, 2);
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        column.chunk.fill_layers(-64..200, *blocks::STONE);
        column.chunk.set_biomes_from_quarts(&quarts, u32::from);
        column.actors = vec![cow(1), cow(2)];
        let mut whole: Vec<_> = (-4..=12).map(|y| (section(y), true)).collect();
        whole.extend([
            (keys::version_key(pos, 0), true),
            (keys::finalisation_key(pos, 0), true),
            (keys::biome_key(pos, 0), true),
            (keys::entity_ids_key(pos, 0), true),
            (record(1), true),
            (record(2), true),
        ]);
        let first = writes(&column).await;
        for written in whole {
            assert!(first.contains(&written), "{written:?} is not written");
        }

        let moved: NBTTag = zuri_nbt::tag::Compound::builder()
            .with_string("identifier", "minecraft:cow")
            .with_long("UniqueID", 1)
            .with_long("moved", 1)
            .build()
            .into();
        column.actors[0].nbt.clear();
        moved.write(&mut column.actors[0].nbt, DiskNbt).unwrap();
        assert_eq!(writes(&column).await, [(record(1), true)]);
        assert_eq!(writes(&column).await, []);

        // Below the surface, so the height map in the biomes' record stays.
        column.chunk.set_block(3, 70, 5, *blocks::DIRT);
        assert_eq!(writes(&column).await, [(section(4), true)]);

        // A section cleared to air has no record, and the surface is lower.
        for cell in 0..16 * 16 * 8 {
            let (x, y, z) = (cell & 15, 192 + (cell >> 8), cell >> 4 & 15);
            let (x, y, z) = (x as u8, y as i16, z as u8);
            column.chunk.set_block(x, y, z, *blocks::AIR);
        }
        let cleared = vec![(section(12), false), (keys::biome_key(pos, 0), true)];
        assert_eq!(writes(&column).await, sorted(cleared));

        drop(provider);
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert!(
            loaded
                .chunk
                .stored_sections()
                .eq(column.chunk.stored_sections())
        );
        assert_eq!(
            loaded.chunk.encode_biomes_disk(),
            column.chunk.encode_biomes_disk()
        );
        assert_eq!(loaded.chunk.get_block(3, 70, 5), *blocks::DIRT);
        assert_eq!(loaded.actors, column.actors);
        Ok(())
    }

    /// Saves of one chunk at once leave all that one of them had, not the records one
    /// changed beside those another did.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn saves_of_a_chunk_at_once_do_not_mix() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = Arc::new(LevelDBWorldProvider::open(directory.path())?);
        let pos = ChunkPos::new(2, 3);
        let mut flat = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        flat.chunk.fill_layers(-64..200, *blocks::STONE);
        // They are compared after the ground, so the saves are sure to overlap.
        flat.actors = (1..=1000).map(cow).collect();
        // Each changes a section of its own, the last the height map too.
        let edits = [-60, 20, 100, 200].map(|y| {
            let mut column = flat.clone();
            column.chunk.set_block(1, y, 1, *blocks::DIRT);
            Arc::new(column)
        });
        let ground = |column: &ChunkColumn| {
            let sections: Vec<_> = column.chunk.stored_sections().collect();
            (sections, column.chunk.encode_biomes_disk())
        };
        let whole = edits.each_ref().map(|column| ground(column));
        for round in 0..10 {
            provider.save_column(pos, 0, &flat).await?;
            let saves = edits.clone().map(|column| {
                let provider = provider.clone();
                tokio::spawn(async move { provider.save_column(pos, 0, &column).await })
            });
            for save in saves {
                save.await.unwrap()?;
            }
            let stored = provider.load_column(pos, 0).await?.unwrap();
            assert!(whole.contains(&ground(&stored)), "mixed in round {round}");
        }
        drop(provider);
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let stored = provider.load_column(pos, 0).await?.unwrap();
        assert!(whole.contains(&ground(&stored)));
        Ok(())
    }

    /// The record of a cow with the unique ID `unique_id`.
    fn cow(unique_id: i64) -> StoredActor {
        let cow: NBTTag = zuri_nbt::tag::Compound::builder()
            .with_string("identifier", "minecraft:cow")
            .with_long("UniqueID", unique_id)
            .build()
            .into();
        let mut nbt = Vec::new();
        cow.write(&mut nbt, DiskNbt).unwrap();
        StoredActor { unique_id, nbt }
    }

    fn column_of(pos: ChunkPos, actors: &[StoredActor]) -> ChunkColumn {
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        column.actors = actors.to_vec();
        column
    }

    /// The chunk at `pos` with `actors` as this server stored them before it used
    /// BDS's keys.
    async fn put_former(provider: &LevelDBWorldProvider, pos: ChunkPos, actors: &[StoredActor]) {
        let empty = column_of(pos, &[]);
        provider.save_column(pos, 0, &empty).await.unwrap();
        let mut list = Vec::new();
        for actor in actors {
            let key = keys::former_actor_key(actor.unique_id);
            put(provider, &keys::entity_data_key(key), &actor.nbt);
            list.extend(key);
        }
        put(provider, &keys::entity_ids_key(pos, 0), &list);
    }

    fn has(provider: &LevelDBWorldProvider, key: [u8; 8]) -> bool {
        let record = provider.db.get(&keys::entity_data_key(key)).unwrap();
        record.is_some()
    }

    /// One whose former key a list names, and who is dead since, does not come back.
    #[tokio::test]
    async fn a_dead_actor_an_old_list_names_stays_dead() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let (home, away) = (ChunkPos::new(0, 0), ChunkPos::new(1, 0));
        let cow = cow(IDS[0]);
        put_former(&provider, home, std::slice::from_ref(&cow)).await;
        provider.load_column(home, 0).await?;
        let mut column = column_of(away, std::slice::from_ref(&cow));
        provider.save_column(away, 0, &column).await?;
        column.actors.clear();
        column.removed_actors = vec![cow.unique_id];
        provider.save_column(away, 0, &column).await?;
        assert!(
            provider
                .load_column(home, 0)
                .await?
                .unwrap()
                .actors
                .is_empty()
        );
        Ok(())
    }

    const IDS: [i64; 4] = [1_721_553_966_012_522_895, -7, 5, -8_589_934_392];

    /// A world of ours from before: read whole, and moved to BDS's keys by the save.
    #[tokio::test]
    async fn actors_under_our_former_keys_move_with_their_next_save() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(3, -9);
        let cows = IDS.map(cow);
        put_former(&provider, pos, &cows).await;
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.actors, cows);
        // Reading changes nothing.
        for id in IDS {
            assert!(has(&provider, keys::former_actor_key(id)));
            assert!(!has(&provider, keys::actor_key(id)));
        }
        // One died before it was ever saved again.
        let mut column = column_of(pos, &cows[1..]);
        column.removed_actors = vec![IDS[0]];
        provider.save_column(pos, 0, &column).await?;
        for (id, lives) in IDS.into_iter().zip([false, true, true, true]) {
            assert!(!has(&provider, keys::former_actor_key(id)), "{id}");
            assert_eq!(has(&provider, keys::actor_key(id)), lives, "{id}");
        }
        assert!(provider.other_keys.lock().is_empty());
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.actors, cows[1..]);
        Ok(())
    }

    /// An actor under a former key walked into another chunk. Whichever of the two is
    /// written first, and also when the server stops after the first, there is never
    /// a second copy of it, and its record stays until the new one is there.
    #[tokio::test]
    async fn an_actor_that_changes_its_chunk_is_stored_once() -> StorageResult<()> {
        for left_first in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let provider = LevelDBWorldProvider::open(directory.path())?;
            let (left, entered) = (ChunkPos::new(0, 0), ChunkPos::new(1, 0));
            let cow = cow(IDS[0]);
            put_former(&provider, left, std::slice::from_ref(&cow)).await;
            provider.load_column(left, 0).await?;
            let former = keys::former_actor_key(cow.unique_id);
            let right = keys::actor_key(cow.unique_id);
            if left_first {
                provider.save_column(left, 0, &column_of(left, &[])).await?;
                assert!(has(&provider, former), "nobody has written it yet");
            }
            let column = column_of(entered, std::slice::from_ref(&cow));
            provider.save_column(entered, 0, &column).await?;
            assert!(!has(&provider, former) && has(&provider, right));
            // The server stops here and starts again.
            drop(provider);
            let provider = LevelDBWorldProvider::open(directory.path())?;
            let mut found = Vec::new();
            for pos in [left, entered] {
                found.extend(provider.load_column(pos, 0).await?.unwrap().actors);
            }
            // Both lists may name it, as they may in every world after a stop: whoever
            // is in the world is not loaded a second time. It is one record.
            assert_eq!(found.len(), if left_first { 1 } else { 2 });
            assert!(found.iter().all(|actor| *actor == cow), "{left_first}");
        }
        Ok(())
    }

    /// The same, but it comes back before the chunk it left was written, and the one
    /// it had entered is written without it. Then the server stops: only the old list
    /// names it, by the key that is gone.
    #[tokio::test]
    async fn an_actor_that_comes_back_before_a_stop_is_found_by_its_old_list() -> StorageResult<()>
    {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let (home, away) = (ChunkPos::new(0, 0), ChunkPos::new(1, 0));
        let cow = cow(IDS[0]);
        put_former(&provider, home, std::slice::from_ref(&cow)).await;
        provider.load_column(home, 0).await?;
        let with_it = column_of(away, std::slice::from_ref(&cow));
        provider.save_column(away, 0, &with_it).await?;
        provider.save_column(away, 0, &column_of(away, &[])).await?;
        drop(provider);

        let provider = LevelDBWorldProvider::open(directory.path())?;
        assert!(
            provider
                .load_column(away, 0)
                .await?
                .unwrap()
                .actors
                .is_empty()
        );
        let loaded = provider.load_column(home, 0).await?.unwrap();
        assert_eq!(loaded.actors, std::slice::from_ref(&cow));
        // Its next save puts the list right.
        provider.save_column(home, 0, &loaded).await?;
        let list = provider.db.get(&keys::entity_ids_key(home, 0))?;
        assert_eq!(list, Some(keys::actor_key(cow.unique_id).to_vec()));
        Ok(())
    }

    /// Migrating an actor must keep a second actor taking its former key in the same batch.
    #[tokio::test]
    async fn a_former_key_can_be_reused_in_the_same_save() -> StorageResult<()> {
        let dir = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(dir.path())?;
        let pos = ChunkPos::new(0, 0);
        let old = cow(IDS[0]);
        put_former(&provider, pos, std::slice::from_ref(&old)).await;
        let mut column = provider.load_column(pos, 0).await?.unwrap();
        let former = keys::former_actor_key(old.unique_id);
        column.actors.push(cow(keys::actor_of_key(former)));
        let before = provider.db.reads.load(std::sync::atomic::Ordering::Relaxed);
        provider.save_column(pos, 0, &column).await?;
        assert_eq!(
            provider.db.reads.load(std::sync::atomic::Ordering::Relaxed) - before,
            1
        );
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.actors, column.actors);
        Ok(())
    }

    /// A key that another actor's record is under by now is not deleted.
    #[tokio::test]
    async fn a_former_key_taken_by_another_actor_stays() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(0, 0);
        let old = cow(IDS[0]);
        put_former(&provider, pos, std::slice::from_ref(&old)).await;
        provider.load_column(pos, 0).await?;
        let former = keys::former_actor_key(old.unique_id);
        let other = cow(keys::actor_of_key(former));
        let elsewhere = ChunkPos::new(8, 8);
        let column = column_of(elsewhere, std::slice::from_ref(&other));
        provider.save_column(elsewhere, 0, &column).await?;
        provider
            .save_column(pos, 0, &column_of(pos, std::slice::from_ref(&old)))
            .await?;
        let loaded = provider.load_column(elsewhere, 0).await?.unwrap();
        assert_eq!(loaded.actors, [other]);
        Ok(())
    }

    /// A chunk a BDS from before 1.16.100 saved, as its records are: the version under
    /// its old key, a biome a column, the actors in one record.
    fn put_old_chunk(provider: &LevelDBWorldProvider, pos: ChunkPos) -> [Vec<u8>; 2] {
        let key = |key| keys::chunk_key(pos, 0, &[key]);
        put(provider, &key(keys::KEY_OLD_VERSION), &[19]);
        // Stone in the lowest section, one block state for all of it.
        let mut stone = Chunk::new(pos.x, pos.z);
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            for y in 0..16 {
                stone.set_block(x, y, z, *crate::world::chunk::blocks::STONE);
            }
        }
        let (_, section) = stone.stored_sections().find(|(y, _)| *y == 0).unwrap();
        put(provider, &keys::subchunk_key(pos, 0, 0), &section.unwrap());
        let mut flat = vec![0; DATA3D_HEIGHTMAP_LEN];
        flat.extend((0..256).map(|column| if column == 16 * 3 + 5 { 2 } else { 4 }));
        put(provider, &key(keys::KEY_2D_DATA), &flat);
        let actors = [11i64, -12].map(|id| {
            let actor: NBTTag = zuri_nbt::tag::Compound::builder()
                .with_string("identifier", "minecraft:cow")
                .with_long("UniqueID", id)
                .build()
                .into();
            let mut out = Vec::new();
            actor.write(&mut out, DiskNbt).unwrap();
            out
        });
        put(provider, &key(keys::KEY_OLD_ACTORS), &actors.concat());
        actors
    }

    /// It is there: nothing is generated in its place. Saved again it has everything
    /// where BDS keeps it today, and once.
    #[tokio::test]
    async fn a_chunk_from_before_1_16_100_is_read_and_moved() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(-7, 30);
        let actors = put_old_chunk(&provider, pos);
        let check = |column: &ChunkColumn| {
            let stone = *crate::world::chunk::blocks::STONE;
            assert_eq!(column.chunk.get_block(9, 15, 9), stone);
            for y in [-60, 0, 100, 319] {
                assert_eq!(column.chunk.biome_at(5, y, 3), Some(2));
                assert_eq!(column.chunk.biome_at(3, y, 5), Some(4));
            }
            let ids = column.actors.iter().map(|actor| actor.unique_id);
            assert_eq!(ids.collect::<Vec<_>>(), [11, -12]);
            assert_eq!(column.actors[0].nbt, actors[0]);
            assert_eq!(column.actors[1].nbt, actors[1]);
            // BDS made it: no structures are guessed for it.
            assert_eq!(column.chunk.known_structures(), Some(&[][..]));
        };
        let loaded = provider.load_column(pos, 0).await?.expect("it is stored");
        check(&loaded);
        // Reading changes nothing.
        let old = |key| provider.db.get(&keys::chunk_key(pos, 0, &[key])).unwrap();
        assert_eq!(old(keys::KEY_OLD_VERSION), Some(vec![19]));
        assert_eq!(old(keys::KEY_VERSION), None);

        provider.save_column(pos, 0, &loaded).await?;
        for key in [
            keys::KEY_OLD_VERSION,
            keys::KEY_2D_DATA,
            keys::KEY_OLD_ACTORS,
        ] {
            assert_eq!(old(key), None, "{key:#x}");
        }
        check(&provider.load_column(pos, 0).await?.expect("saved"));
        Ok(())
    }

    /// The actors of an old chunk without its ground are read as those of one with it: the
    /// save after the ground is made takes their record away.
    #[tokio::test]
    async fn old_actors_without_ground_are_read_too() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(-7, 30);
        let actors = put_old_chunk(&provider, pos);
        let mut batch = WriteBatch::new();
        batch.delete(&keys::chunk_key(pos, 0, &[keys::KEY_OLD_VERSION]));
        batch.delete(&keys::subchunk_key(pos, 0, 0));
        provider.db.write(&batch)?;
        assert!(provider.load_column(pos, 0).await?.is_none());
        let mut made = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        crate::storage::people(&mut made, &provider, 0).await?;
        assert!(made.chunk.is_populated());
        let read = |column: &ChunkColumn| -> Vec<Vec<u8>> {
            column
                .actors
                .iter()
                .map(|actor| actor.nbt.clone())
                .collect()
        };
        assert_eq!(read(&made), actors);
        provider.save_column(pos, 0, &made).await?;
        assert_eq!(read(&provider.load_column(pos, 0).await?.unwrap()), actors);
        Ok(())
    }

    /// An actor of an old chunk that was saved with another chunk before the server stopped
    /// is what it was then, in whichever of the two it is found.
    #[tokio::test]
    async fn an_old_actor_saved_elsewhere_is_what_it_became() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let (old, entered) = (ChunkPos::new(-7, 30), ChunkPos::new(-6, 30));
        let [_, second] = put_old_chunk(&provider, old);
        let named: NBTTag = zuri_nbt::tag::Compound::builder()
            .with_string("identifier", "minecraft:cow")
            .with_string("CustomName", "Bella")
            .with_long("UniqueID", 11i64)
            .build()
            .into();
        let mut nbt = Vec::new();
        named.write(&mut nbt, DiskNbt).unwrap();
        let bella = StoredActor { unique_id: 11, nbt };
        let column = column_of(entered, std::slice::from_ref(&bella));
        provider.save_column(entered, 0, &column).await?;

        let loaded = provider.load_column(old, 0).await?.unwrap();
        assert_eq!(loaded.actors.len(), 2);
        assert_eq!(loaded.actors[0], bella);
        assert_eq!(loaded.actors[1].nbt, second);
        Ok(())
    }

    /// A block nobody knows, in both layers: `minecraft:unknown` while the world runs,
    /// and what it was in the world. Once it is replaced it is gone.
    #[tokio::test]
    async fn unknown_blocks_are_saved_as_they_were() -> StorageResult<()> {
        use crate::registry::BlockRegistry;
        use crate::world::chunk::blocks;
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(3, 3);
        let mut chunk = Chunk::new(pos.x, pos.z);
        chunk.set_block_layers(1, 2, 3, *blocks::STONE, Some(*blocks::WATER));
        chunk.set_block(4, 5, 6, *blocks::DIRT);
        provider
            .save_column(pos, 0, &ChunkColumn::new(chunk))
            .await?;
        // Of a newer game: names of ours, made into others of the same length.
        let key = keys::subchunk_key(pos, 0, 0);
        let mut record = provider.db.get(&key)?.unwrap();
        let mut rename = |from: &[u8], to: &[u8]| {
            let found = record.windows(from.len()).position(|part| part == from);
            let at = found.expect("the name is in the record");
            record[at..at + to.len()].copy_from_slice(to);
        };
        rename(b"minecraft:stone", b"minecraft:zzone");
        rename(b"minecraft:water", b"minecraft:zzter");
        put(&provider, &key, &record);

        let mut column = provider.load_column(pos, 0).await?.unwrap();
        let name = |state: u32| {
            let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
            entry.string_id.to_string()
        };
        let (block, layer) = (
            column.chunk.get_block(1, 2, 3),
            column.chunk.get_block_layer(1, 2, 3, 1),
        );
        assert_eq!(name(block), "minecraft:unknown");
        assert_eq!(name(layer), "minecraft:unknown");
        assert_ne!(block, layer, "each keeps its own name");
        assert_eq!(column.chunk.get_block(4, 5, 6), *blocks::DIRT);

        // Another block changes, and the chunk is saved.
        column.chunk.set_block(4, 5, 6, *blocks::GRASS_BLOCK);
        provider.save_column(pos, 0, &column).await?;
        let saved = provider.db.get(&key)?.unwrap();
        let has = |saved: &[u8], name: &[u8]| saved.windows(name.len()).any(|part| part == name);
        assert!(has(&saved, b"minecraft:zzone") && has(&saved, b"minecraft:zzter"));
        assert!(!has(&saved, b"minecraft:unknown"));
        let mut column = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(column.chunk.get_block(1, 2, 3), block);
        assert_eq!(column.chunk.get_block_layer(1, 2, 3, 1), layer);

        column
            .chunk
            .set_block_layers(1, 2, 3, *blocks::DIRT, Some(*blocks::AIR));
        provider.save_column(pos, 0, &column).await?;
        let column = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(column.chunk.get_block(1, 2, 3), *blocks::DIRT);
        assert_eq!(column.chunk.get_block_layer(1, 2, 3, 1), *blocks::AIR);
        Ok(())
    }

    /// What cannot be read is an error, never a missing chunk.
    #[tokio::test]
    async fn an_old_chunk_that_cannot_be_read_is_not_missing() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let before_1_0 = ChunkPos::new(1, 1);
        put(
            &provider,
            &keys::chunk_key(before_1_0, 0, &[keys::KEY_OLD_TERRAIN]),
            &[0; 16],
        );
        let short = ChunkPos::new(2, 1);
        put_old_chunk(&provider, short);
        put(
            &provider,
            &keys::chunk_key(short, 0, &[keys::KEY_2D_DATA]),
            &[0; 700],
        );
        // Blocks by number that end too early.
        let numbers = ChunkPos::new(3, 1);
        put_old_chunk(&provider, numbers);
        put(&provider, &keys::subchunk_key(numbers, 0, 0), &[0; 6144]);
        let actor = ChunkPos::new(4, 1);
        put_old_chunk(&provider, actor);
        put(
            &provider,
            &keys::chunk_key(actor, 0, &[keys::KEY_OLD_ACTORS]),
            &[10, 0, 0, 0],
        );
        for pos in [before_1_0, short, numbers, actor] {
            let loaded = provider.load_column(pos, 0).await;
            assert!(
                matches!(loaded, Err(StorageError::Deserialization(_))),
                "{pos:?}"
            );
        }
        let nothing = provider.load_column(ChunkPos::new(5, 1), 0).await?;
        assert!(nothing.is_none());
        Ok(())
    }

    /// A chunk BDS made has the structures BDS wrote, or none, never ones to be
    /// guessed; its record stays when the chunk is saved again.
    #[tokio::test]
    async fn a_chunk_of_bds_has_the_structures_bds_wrote() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        for recorded in bds_structures::tests::recorded() {
            let (pos, dim) = (recorded.pos(), recorded.dimension);
            let bytes = recorded.bytes();
            let key = keys::bds_structures_key(pos, dim);
            put(&provider, &keys::version_key(pos, dim), &[41]);
            put(&provider, &key, &bytes);
            let loaded = provider.load_column(pos, dim).await?.unwrap();
            let written = bds_structures::decode(pos, &bytes).unwrap();
            assert!(!written.is_empty());
            assert_eq!(loaded.chunk.known_structures(), Some(&written[..]));
            provider.save_column(pos, dim, &loaded).await?;
            assert_eq!(provider.db.get(&key).unwrap(), Some(bytes));
            let again = provider.load_column(pos, dim).await?.unwrap();
            assert_eq!(again.chunk.known_structures(), Some(&written[..]));
        }
        let pos = ChunkPos::new(50, 50);
        put(&provider, &keys::version_key(pos, 0), &[41]);
        let unknown = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(unknown.chunk.known_structures(), None);
        let hash = keys::chunk_key(pos, 0, &[keys::KEY_METADATA_HASH]);
        put(&provider, &hash, &[0; 8]);
        let by_bds = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(by_bds.chunk.known_structures(), Some(&[][..]));
        // Nothing holds BDS back in a chunk it made.
        provider.save_column(pos, 0, &by_bds).await?;
        let key = keys::bds_structures_key(pos, 0);
        assert_eq!(provider.db.get(&key).unwrap(), None);
        Ok(())
    }

    /// BDS adds the structures of its seed to a chunk without a record, so one of ours
    /// that has none says so, once, and where BDS has any.
    #[tokio::test]
    async fn a_chunk_of_ours_without_structures_says_so_to_bds() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(4, -9);
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        let of_bds = |dim| provider.db.get(&keys::bds_structures_key(pos, dim));
        // Nobody knows yet what the chunk has.
        provider.save_column(pos, 0, &column).await?;
        assert_eq!(of_bds(0).unwrap(), None);
        column.chunk.set_known_structures(Known::default());
        for (dim, record) in [
            (0, Some(bds_structures::NOTHING)),
            (1, Some(bds_structures::NOTHING)),
            (2, None),
        ] {
            provider.save_column(pos, dim, &column).await?;
            assert_eq!(of_bds(dim).unwrap().as_deref(), record);
        }
        Ok(())
    }

    /// A chunk saved while its record of BDS could not be read has the structures once
    /// it can be, and keeps those only our record names.
    #[tokio::test]
    async fn a_record_of_bds_is_not_hidden_by_ours() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let recorded = &bds_structures::tests::recorded()[0];
        let (pos, dim) = (recorded.pos(), recorded.dimension);
        let good = recorded.bytes();
        let written = bds_structures::decode(pos, &good).unwrap();
        // Of a version we do not know.
        let mut unknown = good.clone();
        unknown[0] = 9;
        let key = keys::chunk_key(pos, dim, &[keys::KEY_BDS_STRUCTURES]);
        put(&provider, &keys::version_key(pos, dim), &[41]);
        put(&provider, &key, &unknown);
        let loaded = provider.load_column(pos, dim).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&[][..]));
        provider.save_column(pos, dim, &loaded).await?;
        assert_eq!(provider.db.get(&key).unwrap(), Some(unknown));

        put(&provider, &key, &good);
        let mut loaded = provider.load_column(pos, dim).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&written[..]));

        let mut all = written.clone();
        all.push(known_structures::KnownStructure {
            name: "minecraft:mineshaft".into(),
            ..written[0].clone()
        });
        loaded.chunk.set_known_structures(all.clone().into());
        provider.save_column(pos, dim, &loaded).await?;
        let loaded = provider.load_column(pos, dim).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&all[..]));
        Ok(())
    }

    /// A record of BDS that cannot be read keeps its bytes also when the chunk knows
    /// structures of the kinds in it, which our record has then.
    #[tokio::test]
    async fn an_unreadable_record_of_bds_is_never_written_over() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(3, 4);
        let known = known_structures::tests::reaching(pos);
        let key = keys::bds_structures_key(pos, 1);
        put(&provider, &key, &[9; 40]);
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        column.chunk.set_known_structures(known.clone().into());
        for _ in 0..2 {
            provider.save_column(pos, 1, &column).await?;
            assert_eq!(provider.db.get(&key).unwrap(), Some(vec![9; 40]));
            column = provider.load_column(pos, 1).await?.unwrap();
            assert_eq!(column.chunk.known_structures(), Some(&known[..]));
        }
        Ok(())
    }

    /// A chunk of a BDS from before the hash is known by its version, and is not taken
    /// for ours after we saved it either.
    #[tokio::test]
    async fn a_chunk_of_an_old_bds_is_not_ours() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(-8, 1);
        put(&provider, &keys::version_key(pos, 0), &[22]);
        for _ in 0..3 {
            let loaded = provider.load_column(pos, 0).await?.unwrap();
            assert_eq!(loaded.chunk.known_structures(), Some(&[][..]));
            provider.save_column(pos, 0, &loaded).await?;
            let record = provider.db.get(&keys::bds_structures_key(pos, 0));
            assert_eq!(record.unwrap(), None);
        }
        Ok(())
    }

    /// What waits is written under BDS's keys and read from there, one that waits no more
    /// is gone with the next save, and an unreadable record costs nothing but the waits.
    #[tokio::test]
    async fn waiting_ticks_have_the_keys_of_bds() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(-2, 3);
        for dim in [0, 1] {
            let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
            let tick = |y, ticks| PendingTick {
                pos: glam::IVec3::new(-20, y, 50),
                state: *crate::world::chunk::blocks::LAVA,
                ticks,
            };
            let waits = PendingTicks {
                queued: vec![tick(5, 3), tick(6, 30)],
                random: vec![tick(7, 8)],
            };
            column.chunk.set_pending_ticks(waits.clone());
            provider.save_column(pos, dim, &column).await?;
            let loaded = provider.load_column(pos, dim).await?.unwrap();
            assert_eq!(loaded.chunk.pending_ticks(), &waits);
            let [queued, random] = keys::pending_ticks_keys(pos, dim);
            assert!(queued.ends_with(&[0x33]) && random.ends_with(&[0x3a]));
            put(&provider, &queued, &[10, 0, 0]);
            let loaded = provider.load_column(pos, dim).await?.unwrap();
            assert_eq!(loaded.chunk.pending_ticks().random, waits.random);
            assert!(loaded.chunk.pending_ticks().queued.is_empty());
            column.chunk.set_pending_ticks(PendingTicks::default());
            provider.save_column(pos, dim, &column).await?;
            for key in [queued, random] {
                assert_eq!(provider.db.get(&key).unwrap(), None);
            }
        }
        Ok(())
    }

    /// The structures of a chunk are kept under a key of ours. An unreadable
    /// record is as none, and saving a chunk that knows none leaves it alone.
    /// Those BDS lists are under BDS's key and not under ours, and BDS's word counts.
    #[tokio::test]
    async fn structures_are_kept_beside_the_chunk() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(-2, 7);
        let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        for dim in [0, 1] {
            for known in [Vec::new(), known_structures::tests::reaching(pos)] {
                column.chunk.set_known_structures(known.clone().into());
                provider.save_column(pos, dim, &column).await?;
                let loaded = provider.load_column(pos, dim).await?.unwrap();
                assert_eq!(loaded.chunk.known_structures(), Some(&known[..]));
            }
        }
        let ours = known_structures::tests::reaching(pos).pop().unwrap();
        let shipwreck = known_structures::KnownStructure {
            name: "minecraft:shipwreck".into(),
            ..ours.clone()
        };
        let both = [ours, shipwreck];
        column.chunk.set_known_structures(both.to_vec().into());
        provider.save_column(pos, 0, &column).await?;
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&both[..]));
        let (key, of_bds) = (
            keys::structures_key(pos, 0),
            keys::bds_structures_key(pos, 0),
        );
        let written = provider.db.get(&key).unwrap().unwrap();
        let written = known_structures::decode(pos, &written).unwrap();
        assert_eq!(written[..], both[1..]);
        assert!(provider.db.get(&of_bds).unwrap().is_some());

        // BDS took the fortress away.
        let mut batch = WriteBatch::new();
        batch.delete(&of_bds);
        provider.db.write(&batch).unwrap();
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&both[1..]));

        // Made again without one, the chunk has the record that holds BDS back.
        provider.save_column(pos, 0, &column).await?;
        let mut other = ChunkColumn::new(Chunk::new(pos.x, pos.z));
        other.chunk.set_known_structures(Known::default());
        provider.save_column(pos, 0, &other).await?;
        let nothing = provider.db.get(&of_bds).unwrap();
        assert_eq!(nothing.as_deref(), Some(bds_structures::NOTHING));
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&[][..]));

        // A world saved before BDS's record was written has all in ours.
        let mut batch = WriteBatch::new();
        batch.delete(&of_bds);
        provider.db.write(&batch).unwrap();
        put(&provider, &key, &known_structures::encode(&both));
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), Some(&both[..]));

        put(&provider, &key, &[1, 9, 9]);
        let loaded = provider.load_column(pos, 0).await?.unwrap();
        assert_eq!(loaded.chunk.known_structures(), None);
        provider.save_column(pos, 0, &loaded).await?;
        let kept = provider.db.get(&key).unwrap();
        assert_eq!(kept.as_deref(), Some(&[1, 9, 9][..]));
        Ok(())
    }

    /// A stored subchunk the loader can't decode fails the column load, so the
    /// chunk is never created with that section as air (and then saved over it).
    #[tokio::test]
    async fn undecodable_subchunk_fails_the_column_load() {
        let dir = std::env::temp_dir().join(format!("unastar-leveldb-{}", uuid::Uuid::new_v4()));
        let provider = LevelDBWorldProvider::open(&dir).expect("open leveldb");
        let pos = ChunkPos::new(5, -6);
        let mut chunk = Chunk::new(pos.x, pos.z);
        chunk.fill_subchunk_solid(4, *crate::world::chunk::blocks::STONE);
        provider
            .save_column(pos, 0, &ChunkColumn::new(chunk))
            .await
            .expect("save column");
        // There is no version 10, and what follows the 1 is not laid out as in version 1.
        let original = provider
            .db
            .get(&keys::subchunk_key(pos, 0, 0))
            .unwrap()
            .expect("stone subchunk stored");
        for version in [1, 10] {
            let mut unsupported = original.clone();
            unsupported[0] = version;
            put(&provider, &keys::subchunk_key(pos, 0, 0), &unsupported);

            let loaded = provider.load_column(pos, 0).await;
            assert!(
                matches!(loaded, Err(StorageError::Deserialization(_))),
                "undecodable subchunk must fail the load, got {:?}",
                loaded.map(|column| column.is_some())
            );
        }
        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A world that ran the Nether alone has blocks and chests below y 0. Cut to
    /// the Nether's heights they are out of the game, and still there after the
    /// column was saved again, twice, by either provider.
    #[tokio::test]
    async fn what_is_cut_from_a_column_is_saved_again() {
        use crate::storage::BlazeDBProvider;
        use crate::world::chunk::blocks;
        let folder = tempfile::tempdir().unwrap();
        let providers: [Arc<dyn WorldProvider>; 2] = [
            Arc::new(LevelDBWorldProvider::open(folder.path().join("level")).unwrap()),
            BlazeDBProvider::open(folder.path().join("blaze"), None).unwrap(),
        ];
        let pos = ChunkPos::new(-2, 5);
        let chest = |y| BlockEntity::generated([-31, y, 82], "Chest", &[], None, None);
        let nether = 0..128;
        for provider in providers {
            let mut chunk = Chunk::new(pos.x, pos.z);
            for y in [-10, 4, 200] {
                chunk.set_block(3, y, 4, *blocks::STONE).unwrap();
                assert!(chunk.set_block_entity(chest(i32::from(y))));
            }
            let mut column = ChunkColumn::new(chunk);
            for _ in 0..2 {
                provider.save_column(pos, 1, &column).await.unwrap();
                column = provider.load_column(pos, 1).await.unwrap().unwrap();
                assert!(column.chunk.confine_stored(&nether));
                assert_eq!(column.chunk.get_block(3, 4, 4), *blocks::STONE);
                assert_eq!(column.chunk.get_block(3, -10, 4), *blocks::AIR);
                assert_eq!(column.chunk.block_entities().len(), 1);
            }
            provider.save_column(pos, 1, &column).await.unwrap();
            let whole = provider.load_column(pos, 1).await.unwrap().unwrap().chunk;
            for y in [-10, 4, 200] {
                assert_eq!(whole.get_block(3, y, 4), *blocks::STONE, "y {y}");
                let at = [-31, i32::from(y), 82];
                let there = whole
                    .block_entities()
                    .iter()
                    .any(|one| one.position() == at);
                assert!(there, "the chest at y {y}");
            }
        }
    }

    /// A column unastar saved before it wrote BDS's form (palette entries as
    /// runtime ids, header bit 1, a record for every section, air included)
    /// still loads, and its next save rewrites every section by name and
    /// states and drops the records of air sections.
    #[tokio::test]
    async fn runtime_id_sections_load_and_are_rewritten_by_name_on_the_next_save() {
        use crate::registry::block::BlockNetworkIds;
        use crate::world::chunk::blocks;
        let dir = std::env::temp_dir().join(format!("unastar-leveldb-{}", uuid::Uuid::new_v4()));
        let provider = LevelDBWorldProvider::open(&dir).expect("open leveldb");
        let pos = ChunkPos::new(-2, 7);
        let mut chunk = Chunk::new(pos.x, pos.z);
        chunk.set_block(1, 0, 1, *blocks::STONE);
        chunk.set_block(2, 3, 4, *blocks::DIRT);
        chunk
            .set_block_layers(3, 20, 5, *blocks::OAK_LOG, Some(*blocks::WATER))
            .unwrap();
        provider
            .save_column(pos, 0, &ChunkColumn::new(chunk.clone()))
            .await
            .expect("save column");
        // The records as unastar wrote them before: the runtime form the
        // network carries (no actors here), for every section.
        for y in chunk.section_y_indices() {
            let legacy = chunk
                .encode_subchunk(i32::from(y), BlockNetworkIds::Sequential)
                .unwrap();
            assert_eq!(legacy[3] & 1, 1, "runtime-form header");
            put(&provider, &keys::subchunk_key(pos, 0, y), &legacy);
        }

        let loaded = provider.load_column(pos, 0).await.unwrap().unwrap();
        for (x, y, z) in [(1, 0, 1), (2, 3, 4), (3, 20, 5), (9, 9, 9)] {
            for layer in 0..2 {
                assert_eq!(
                    loaded.chunk.get_block_layer(x, y, z, layer),
                    chunk.get_block_layer(x, y, z, layer)
                );
            }
        }
        provider.save_column(pos, 0, &loaded).await.unwrap();
        for y in chunk.section_y_indices() {
            let stored = provider.db.get(&keys::subchunk_key(pos, 0, y)).unwrap();
            assert_eq!(stored, chunk.encode_subchunk_disk(i32::from(y)), "y {y}");
            if let Some(record) = stored {
                assert_eq!(record[3] & 1, 0, "y {y}: persistent-form header");
            }
        }
        assert!(
            provider
                .db
                .get(&keys::subchunk_key(pos, 0, 5))
                .unwrap()
                .is_none()
        );
        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A column holding an id that is not a canonical block state (only a
    /// plugin can write one) is refused with a serialization error, so the
    /// chunk stays loaded and nothing is written, instead of a panic while
    /// its palette entries are named.
    #[tokio::test]
    async fn a_column_with_an_unknown_block_state_is_not_saved() {
        let dir = std::env::temp_dir().join(format!("unastar-leveldb-{}", uuid::Uuid::new_v4()));
        let provider = LevelDBWorldProvider::open(&dir).expect("open leveldb");
        let pos = ChunkPos::new(3, -1);
        let mut chunk = Chunk::new(pos.x, pos.z);
        let unknown = 4_000_000;
        chunk.set_block(1, 2, 3, unknown);
        let error = provider
            .save_column(pos, 0, &ChunkColumn::new(chunk))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, StorageError::Serialization(message) if message.contains("4000000")),
            "{error:?}"
        );
        assert!(provider.load_column(pos, 0).await.unwrap().is_none());
        drop(provider);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every file of the database but the lock, with its contents.
    fn files(dir: &Path) -> std::collections::BTreeMap<std::ffi::OsString, Vec<u8>> {
        let entries = std::fs::read_dir(dir).unwrap().map(Result::unwrap);
        entries
            .filter(|entry| entry.file_name() != "LOCK")
            .map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()))
            .collect()
    }

    /// Loading chunks makes LevelDB merge files, and delete the old ones,
    /// which a backup may be copying.
    #[tokio::test]
    async fn loading_chunks_changes_no_file_while_they_are_held() {
        const COLUMNS: i32 = 64;
        let dir = tempfile::tempdir().unwrap();
        let column = |x: i32, y: i16| {
            let mut chunk = Chunk::new(x, 0);
            chunk.set_block(1, y, 1, *crate::world::chunk::blocks::STONE);
            ChunkColumn::new(chunk)
        };
        let provider = LevelDBWorldProvider::open(dir.path()).unwrap();
        for x in 0..COLUMNS {
            let pos = ChunkPos::new(x, 0);
            provider.save_column(pos, 0, &column(x, 70)).await.unwrap();
        }
        provider.flush().await.unwrap();
        // Of these two the next open makes a table that spans all the others.
        for x in [0, COLUMNS - 1] {
            let pos = ChunkPos::new(x, 0);
            provider.save_column(pos, 0, &column(x, 80)).await.unwrap();
        }
        drop(provider);
        let provider = LevelDBWorldProvider::open(dir.path()).unwrap();

        provider.hold_files().await.unwrap();
        let held = files(dir.path());
        for _ in 0..3 {
            for x in 0..COLUMNS {
                let loaded = provider.load_column(ChunkPos::new(x, 0), 0).await;
                assert!(loaded.unwrap().is_some());
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(files(dir.path()) == held, "a file changed");

        // They did make a merge due: it comes with the release.
        provider.release_files().await.unwrap();
        let (manifest, bytes) = held
            .iter()
            .find(|(name, _)| name.to_string_lossy().starts_with("MANIFEST-"))
            .unwrap();
        let unchanged = || {
            std::fs::metadata(dir.path().join(manifest))
                .is_ok_and(|file| file.len() == bytes.len() as u64)
        };
        let started = std::time::Instant::now();
        while unchanged() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60));
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        // A close ends a hold instead of waiting for its end.
        provider.hold_files().await.unwrap();
        provider.close().await.unwrap();
    }

    /// A chest of a ruined portal in a chunk BDS 1.26.51 saved without its ground: `0, 70,
    /// 942` in the Nether.
    const LONE_CHEST: &str = "0a0000031200426c6f636b456e7469747956657273696f6e0000000001080046696e6461626c65000905004974656d7300000000000809004c6f6f745461626c6525006c6f6f745f7461626c65732f6368657374732f7275696e65645f706f7274616c2e6a736f6e030d004c6f6f745461626c6553656564c90c127a080200696405004368657374030100780000000003010079460000000301007aae03000000";

    /// It counts where the ground that is made has the same chest, with BDS's seed for its
    /// loot, and nowhere else.
    #[tokio::test]
    async fn a_chest_without_its_ground_needs_the_same_chest() -> StorageResult<()> {
        let directory = tempfile::tempdir().unwrap();
        let provider = LevelDBWorldProvider::open(directory.path())?;
        let pos = ChunkPos::new(0, 58);
        let chest: Vec<u8> = (0..LONE_CHEST.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&LONE_CHEST[at..at + 2], 16).unwrap())
            .collect();
        let mut batch = WriteBatch::new();
        batch.put(&keys::block_entities_key(pos, 1), &chest);
        provider.database().write(&batch)?;
        assert!(provider.load_column(pos, 1).await?.is_none());
        let stored = BlockEntity::read_disk_nbt(&mut &chest[..]).unwrap();
        let made = |id: &str| {
            let mut fields = stored.bedrock_compound().unwrap().unwrap();
            fields.0.insert("id".into(), NBTTag::String(id.into()));
            fields
                .0
                .insert("LootTableSeed".into(), NBTTag::Int(1.into()));
            BlockEntity::from_bedrock_compound(fields).unwrap()
        };
        for (there, kept) in [
            (Some(made("Chest")), Some(&stored)),
            (Some(made("Barrel")), Some(&made("Barrel"))),
            (None, None),
        ] {
            let mut column = ChunkColumn::new(Chunk::new(pos.x, pos.z));
            if let Some(there) = there {
                assert!(column.chunk.set_block_entity(there));
            }
            crate::storage::people(&mut column, &provider, 1).await?;
            // By their fields: the bytes have them in any order.
            let fields = |entity: &BlockEntity| entity.bedrock_compound().unwrap().unwrap();
            let there = column.chunk.block_entities().first();
            assert_eq!(there.map(fields), kept.map(fields));
            // Without a list of actors the chunk gets its own animals.
            assert!(!column.chunk.is_populated());
        }
        Ok(())
    }

    /// Normal shutdown syncs the WAL and releases any file hold without
    /// rewriting the entire database via full compaction.
    #[tokio::test]
    async fn close_does_not_force_full_compaction() -> StorageResult<()> {
        let dir = tempfile::tempdir().unwrap();
        let pos = ChunkPos::new(2, -3);
        let stone = *crate::world::chunk::blocks::STONE;
        {
            let provider = LevelDBWorldProvider::open(dir.path())?;
            let mut chunk = Chunk::new(pos.x, pos.z);
            chunk.set_block(3, 64, 5, stone);
            provider
                .save_column(pos, 0, &ChunkColumn::new(chunk))
                .await?;
            provider.hold_files().await?;
            provider.close().await?;
        }
        let ldb_count = std::fs::read_dir(dir.path())
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("ldb"))
            .count();
        assert_eq!(
            ldb_count, 0,
            "normal close must not force full-DB compaction into .ldb SSTables"
        );

        let reopened = LevelDBWorldProvider::open(dir.path())?;
        let loaded = reopened
            .load_column(pos, 0)
            .await?
            .expect("chunk persisted");
        assert_eq!(loaded.chunk.get_block(3, 64, 5), stone);
        Ok(())
    }

    /// Prefix-scanned chunk loads return identical data across Overworld,
    /// Nether, and The End even when all three dimensions share the exact same
    /// `(x, z)` coordinates (positive and negative), including subchunks,
    /// biomes, block entities, actors, pending ticks, partial/empty chunks,
    /// and out-of-range subchunk keys.
    #[tokio::test]
    async fn prefix_scan_roundtrips_all_dimensions_and_records_identically() -> StorageResult<()> {
        let dir = tempfile::tempdir().unwrap();
        let stone = *crate::world::chunk::blocks::STONE;
        let dirt = *crate::world::chunk::blocks::DIRT;
        let bedrock = *crate::world::chunk::blocks::BEDROCK;
        let coords = [ChunkPos::new(0, 0), ChunkPos::new(-5, -11)];
        let dims = [
            (0_i32, stone, -48_i16, 200_i16, 4_u16, 1001_i64),
            (1_i32, dirt, 16_i16, 112_i16, 8_u16, 2002_i64),
            (2_i32, bedrock, 32_i16, 144_i16, 9_u16, 3003_i64),
        ];

        {
            let provider = LevelDBWorldProvider::open(dir.path())?;
            for (coord_idx, pos) in coords.iter().copied().enumerate() {
                for &(dim, block, low_y, high_y, biome, base_actor_id) in &dims {
                    let mut chunk = Chunk::new(pos.x, pos.z);
                    chunk.set_block(1, low_y, 2, block);
                    chunk.set_block(14, high_y, 13, block);
                    chunk.set_biomes_from_quarts(&QuartBiomes::filled(biome), u32::from);

                    let wx = pos.x * 16 + 3;
                    let wz = pos.z * 16 + 4;
                    let chest_nbt = zuri_nbt::tag::Compound::builder()
                        .with_string("id", "Chest")
                        .with_int("x", wx)
                        .with_int("y", i32::from(high_y))
                        .with_int("z", wz)
                        .build();
                    let chest = BlockEntity::from_bedrock_compound(chest_nbt).unwrap();
                    assert!(chunk.set_block_entity(chest));

                    chunk.set_pending_ticks(PendingTicks {
                        queued: vec![PendingTick {
                            pos: glam::IVec3::new(wx, i32::from(high_y), wz),
                            state: block,
                            ticks: 7 + i64::from(dim),
                        }],
                        random: vec![],
                    });

                    let mut column = ChunkColumn::new(chunk);
                    column.actors = vec![cow(base_actor_id + coord_idx as i64 * 10)];
                    provider.save_column(pos, dim, &column).await?;

                    // Out-of-range subchunk key (y = 25) must be ignored identically
                    // to `Chunk::section_y_indices()` point lookups.
                    put(
                        &provider,
                        &keys::subchunk_key(pos, dim, 25),
                        b"not-a-subchunk",
                    );
                }
            }

            // Partial/empty chunk: version key only, no subchunks or biomes.
            let empty_pos = ChunkPos::new(7, -2);
            put(
                &provider,
                &keys::version_key(empty_pos, 0),
                &[keys::CHUNK_VERSION],
            );

            // Explicit flush writes SSTables with the configured Bloom filter.
            provider.flush().await?;
            provider.close().await?;
        }

        // Verify the flushed world SSTable carries the Bloom filter metaindex.
        let has_bloom = std::fs::read_dir(dir.path())
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("ldb"))
            .any(|e| {
                let bytes = std::fs::read(e.path()).unwrap();
                bytes
                    .windows(b"filter.leveldb.BuiltinBloomFilter2".len())
                    .any(|w| w == b"filter.leveldb.BuiltinBloomFilter2")
            });
        assert!(
            has_bloom,
            "world SSTables should include the 10-bit Bloom filter"
        );

        let provider = LevelDBWorldProvider::open(dir.path())?;
        for (coord_idx, pos) in coords.iter().copied().enumerate() {
            for &(dim, block, low_y, high_y, biome, base_actor_id) in &dims {
                let loaded = provider
                    .load_column(pos, dim)
                    .await?
                    .expect("chunk must exist");
                assert_eq!(loaded.chunk.get_block(1, low_y, 2), block);
                assert_eq!(loaded.chunk.get_block(14, high_y, 13), block);
                // Ensure no cross-dimension bleed at a block belonging only to another dim.
                for &(other_dim, _, other_low, _, _, _) in &dims {
                    if other_dim != dim {
                        assert_ne!(
                            loaded.chunk.get_block(1, other_low, 2),
                            dims[other_dim as usize].1
                        );
                    }
                }
                assert_eq!(loaded.chunk.biome_at(8, 64, 8), Some(u32::from(biome)));
                assert_eq!(loaded.chunk.block_entities().len(), 1);
                assert_eq!(
                    loaded.chunk.block_entities()[0].position(),
                    [pos.x * 16 + 3, i32::from(high_y), pos.z * 16 + 4]
                );
                assert_eq!(loaded.chunk.pending_ticks().queued.len(), 1);
                assert_eq!(
                    loaded.chunk.pending_ticks().queued[0].ticks,
                    7 + i64::from(dim)
                );
                assert_eq!(loaded.actors.len(), 1);
                assert_eq!(
                    loaded.actors[0].unique_id,
                    base_actor_id + coord_idx as i64 * 10
                );
            }
        }

        // Empty/partial chunk loads cleanly as air.
        let empty = provider
            .load_column(ChunkPos::new(7, -2), 0)
            .await?
            .expect("version-only chunk exists");
        assert!(empty.chunk.block_entities().is_empty());
        assert!(empty.actors.is_empty());

        // Missing chunk in all dimensions returns Ok(None).
        for dim in [0, 1, 2] {
            assert!(
                provider
                    .load_column(ChunkPos::new(999, -999), dim)
                    .await?
                    .is_none()
            );
        }

        provider.close().await?;
        Ok(())
    }
}
