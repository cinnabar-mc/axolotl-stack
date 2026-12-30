//! Bounded load-before-generate pool.
//!
//! Storage reads and stack-heavy generation run outside the ECS tick on a fixed set of
//! worker threads (16 MiB stacks for Windows terrain generation). Only an explicit storage
//! miss permits generation; read errors never produce replacement terrain. Generation is a
//! pure function of `(seed, position)` (see `world::generator::pipeline`), so the number
//! of workers and the order they take requests in never change the output. Positions
//! outside `world.bounds` are generated as all-air by [`ChunkPipeline::generate_within`],
//! the same helper the inline path and the spawn search use.
//!
//! A worker takes its next request as soon as it finished the last. The queue can
//! therefore be deep; [`ChunkGenerationWorker::rank`] keeps it in the order the world
//! wants its chunks now and drops what nobody wants any more. Requests are served in
//! that order, except that a worker skips ahead (a bounded distance, among requests
//! of equal need) past those close to ones already in flight: neighbouring chunks share
//! decorations, and workers on them mostly wait for each other.
//!
//! One pool serves every dimension of a server: a request brings its generator
//! ([`ColumnSource`]), and chunks of different dimensions share nothing.

use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;

use crate::storage::{ChunkColumn, StorageResult, WorldProvider};
use crate::world::generator::ChunkPipeline;
use crate::world::{ChunkPos, WorldBounds};

/// The chunk column (with its stored actors) plus its storage provenance
/// (`true` means loaded, not generated).
pub type ChunkLoadResult = StorageResult<(ChunkColumn, bool)>;

const CHUNK_GENERATION_STACK_SIZE: usize = 16 * 1024 * 1024;

/// Most worker threads picked automatically: each has a stack of its own, and
/// they share the bounded chunk caches of a generator.
const MAX_AUTO_THREADS: usize = 32;

/// Chebyshev distance at which two requests share no decoration: a finished
/// chunk needs those of the 3x3 around it. The outermost terrain they read may
/// still be shared; asking for more distance leaves workers without a request.
const INDEPENDENT_DISTANCE: u32 = 3;

/// How many requests from the queue front on a worker may look at for one
/// independent of those in flight. A skipped front waits for at most the 24
/// requests around it, so it is never starved.
const LOOKAHEAD: usize = 64;

/// Where a dimension's chunks come from when storage has none.
#[derive(Clone)]
pub struct ColumnSource {
    pub dimension: i32,
    pub pipeline: Arc<ChunkPipeline>,
    /// Chunks outside are all air.
    pub bounds: WorldBounds,
}

/// A chunk of a dimension.
type Place = (i32, ChunkPos);

/// Why a chunk is wanted, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    /// The game waits for its blocks.
    Requested,
    /// In a player's view.
    InView,
    /// In the view a player moves towards.
    Ahead,
    /// Kept loaded without a player.
    Kept,
    /// Asked for since the last ranking.
    Unranked,
}

/// Place of a request in the queue, lowest first: by need, then distance, then
/// position, so equal requests have one order however they were made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    need: Need,
    distance: [u32; 2],
    pos: (i32, i32),
}

impl Rank {
    /// `distance` must not be negative; its second part breaks ties.
    pub const fn new(need: Need, distance: (f32, f32), pos: (i32, i32)) -> Self {
        // The bits of floats that are not negative sort as the floats do.
        Self {
            need,
            distance: [distance.0.to_bits(), distance.1.to_bits()],
            pos,
        }
    }

    #[cfg(test)]
    pub(crate) fn distance(&self) -> [u32; 2] {
        self.distance
    }
}

/// Request to load or generate a chunk.
struct ChunkGenRequest {
    id: u64,
    pos: ChunkPos,
    rank: Rank,
    provider: Option<Arc<dyn WorldProvider>>,
    source: ColumnSource,
    response_tx: oneshot::Sender<ChunkLoadResult>,
}

impl ChunkGenRequest {
    fn place(&self) -> Place {
        (self.source.dimension, self.pos)
    }
}

struct Queue {
    next_id: u64,
    /// Sorted by rank, except for requests made since the last ranking.
    pending: VecDeque<ChunkGenRequest>,
    in_flight: Vec<Place>,
    /// Every handle is gone: workers exit once `pending` drains.
    closed: bool,
    /// Workers still running; none left means requests can never complete.
    workers: usize,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl Shared {
    /// The queue is consistent whenever its lock is released, so a worker
    /// that panicked elsewhere does not stop the others.
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Closes the queue when the last handle drops.
struct Closer(Arc<Shared>);

impl Drop for Closer {
    fn drop(&mut self) {
        self.0.lock().closed = true;
        self.0.ready.notify_all();
    }
}

/// Counts a worker out even if it unwinds.
struct WorkerExit<'a>(&'a Shared);

impl Drop for WorkerExit<'_> {
    fn drop(&mut self) {
        self.0.lock().workers -= 1;
    }
}

/// Index of the request to serve: the first of the next [`LOOKAHEAD`] positions
/// independent of every in-flight position, else the front.
fn pick(pending: impl IntoIterator<Item = Place>, in_flight: &[Place]) -> usize {
    pending
        .into_iter()
        .take(LOOKAHEAD)
        .position(|(dimension, pos)| {
            in_flight.iter().all(|(other, busy)| {
                *other != dimension
                    || busy.x.abs_diff(pos.x).max(busy.z.abs_diff(pos.z)) >= INDEPENDENT_DISTANCE
            })
        })
        .unwrap_or(0)
}

/// Marks a position in flight until the worker is done with it (or unwinds).
struct InFlight<'a> {
    shared: &'a Shared,
    place: Place,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        if let Some(index) = queue
            .in_flight
            .iter()
            .position(|&place| place == self.place)
        {
            queue.in_flight.swap_remove(index);
        }
    }
}

/// Handle to the chunk generation pool. Dropping every handle stops the workers once
/// the queued requests somebody still waits for are done.
#[derive(Clone)]
pub struct ChunkGenerationWorker {
    shared: Arc<Shared>,
    _closer: Arc<Closer>,
    threads: usize,
}

/// Worker count for a configured value (0 = every core but the one the tick needs,
/// 1..=32).
pub fn generation_threads(configured: usize) -> usize {
    if configured > 0 {
        return configured;
    }
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    cores.saturating_sub(1).clamp(1, MAX_AUTO_THREADS)
}

impl ChunkGenerationWorker {
    /// Spawn `threads` workers. Storage reads run on the current tokio runtime
    /// (this must be called inside one).
    pub fn spawn(threads: usize) -> Self {
        assert!(threads > 0, "generation pool needs at least one thread");
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                next_id: 0,
                pending: VecDeque::new(),
                in_flight: Vec::with_capacity(threads),
                closed: false,
                workers: threads,
            }),
            ready: Condvar::new(),
        });
        let runtime = tokio::runtime::Handle::current();
        for index in 0..threads {
            let shared = shared.clone();
            let runtime = runtime.clone();
            std::thread::Builder::new()
                .name(format!("unastar-chunk-gen-{index}"))
                .stack_size(CHUNK_GENERATION_STACK_SIZE)
                .spawn(move || Self::run_worker(&shared, &runtime))
                .expect("spawn chunk generation worker");
        }
        Self {
            _closer: Arc::new(Closer(shared.clone())),
            shared,
            threads,
        }
    }

    /// Number of worker threads.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Queue a chunk of `source`'s dimension; the receiver yields the loaded or
    /// generated chunk.
    /// Returns `None` if the pool has shut down.
    pub fn generate(
        &self,
        x: i32,
        z: i32,
        provider: Option<Arc<dyn WorldProvider>>,
        source: ColumnSource,
    ) -> Option<oneshot::Receiver<ChunkLoadResult>> {
        let (response_tx, response_rx) = oneshot::channel();
        {
            let mut queue = self.shared.lock();
            if queue.workers == 0 {
                return None;
            }
            let id = queue.next_id;
            queue.next_id += 1;
            queue.pending.push_back(ChunkGenRequest {
                id,
                pos: ChunkPos::new(x, z),
                // All equal, so they stay in the order they were made.
                rank: Rank::new(Need::Unranked, (0.0, 0.0), (0, 0)),
                provider,
                source,
                response_tx,
            });
        }
        self.shared.ready.notify_one();
        Some(response_rx)
    }

    /// Reorders the waiting requests of `dimension` by `rank`, and drops those
    /// without one: their receivers fail, and their positions are returned.
    /// Requests a worker has started are not affected.
    pub fn rank(
        &self,
        dimension: i32,
        mut rank: impl FnMut(ChunkPos) -> Option<Rank>,
    ) -> Vec<ChunkPos> {
        // A worker may take a request, or a storage miss enqueue another
        // for the same place, while we consult the players' views.
        let waiting: Vec<_> = self
            .shared
            .lock()
            .pending
            .iter()
            .filter(|request| request.source.dimension == dimension)
            .map(|request| (request.id, request.pos))
            .collect();
        if waiting.is_empty() {
            return Vec::new();
        }
        let ranks: FxHashMap<_, _> = waiting
            .into_iter()
            .map(|(id, pos)| (id, rank(pos)))
            .collect();
        let mut dropped = Vec::new();
        let mut queue = self.shared.lock();
        queue.pending.retain_mut(|request| {
            match ranks.get(&request.id) {
                Some(Some(rank)) => request.rank = *rank,
                Some(None) => {
                    dropped.push(request.pos);
                    return false;
                }
                None => {}
            }
            true
        });
        let pending = queue.pending.make_contiguous();
        pending.sort_by_key(|request| request.rank);
        dropped
    }

    /// Requests no worker has taken yet.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.shared.lock().pending.len()
    }

    /// Those of them that somebody still waits for.
    #[cfg(test)]
    pub(crate) fn wanted(&self) -> usize {
        let queue = self.shared.lock();
        let open = |request: &&ChunkGenRequest| !request.response_tx.is_closed();
        queue.pending.iter().filter(open).count()
    }

    /// The next request to serve, marked in flight; `None` once closed and drained.
    /// Requests nobody waits for any more are discarded.
    fn next_request(shared: &Shared) -> Option<(ChunkGenRequest, InFlight<'_>)> {
        let mut queue = shared.lock();
        loop {
            if let Some(front) = queue.pending.front() {
                // Never ahead of a chunk that is needed more.
                let need = front.rank.need;
                let equal = queue.pending.iter().take_while(|r| r.rank.need == need);
                let index = pick(equal.map(ChunkGenRequest::place), &queue.in_flight);
                let request = queue
                    .pending
                    .remove(index)
                    .expect("picked a queued request");
                if request.response_tx.is_closed() {
                    continue;
                }
                let place = request.place();
                queue.in_flight.push(place);
                return Some((request, InFlight { shared, place }));
            }
            if queue.closed {
                return None;
            }
            queue = shared
                .ready
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn run_worker(shared: &Shared, runtime: &tokio::runtime::Handle) {
        let _exit = WorkerExit(shared);
        while let Some((req, _in_flight)) = Self::next_request(shared) {
            let pos = req.pos;
            let ColumnSource {
                dimension,
                pipeline,
                bounds,
            } = &req.source;
            let result = (|| {
                if let Some(provider) = &req.provider
                    && let Some(mut column) =
                        runtime.block_on(provider.load_column(pos, *dimension))?
                {
                    tracing::debug!(chunk = ?(pos.x, pos.z), dimension, "Loaded chunk from storage");
                    pipeline.complete(*bounds, &mut column.chunk);
                    return Ok((column, true));
                }
                tracing::debug!(chunk = ?(pos.x, pos.z), dimension, "Generating missing chunk");
                let chunk = pipeline.generate_within(*bounds, pos).map_err(|error| {
                    crate::storage::StorageError::Serialization(format!(
                        "chunk {pos:?}: native Bedrock adaptation failed: {error}"
                    ))
                })?;
                let mut column = ChunkColumn::new(chunk);
                if let Some(provider) = &req.provider {
                    runtime.block_on(crate::storage::people(
                        &mut column,
                        &**provider,
                        *dimension,
                    ))?;
                }
                Ok((column, false))
            })();
            let _ = req.response_tx.send(result);
        }
        tracing::debug!("Chunk generation worker shutting down");
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::world::Chunk;
    use crate::world::generator::{
        DecorationRegion, FlatGenerator, Generator, NativeBiome, ProtoChunk, SpawnPoint,
    };

    /// Flat terrain that nobody gets before [`Self::open`], with a record of the
    /// chunks begun.
    #[derive(Default)]
    pub(crate) struct GatedGenerator {
        gate: Mutex<Gate>,
        changed: Condvar,
    }

    #[derive(Default)]
    struct Gate {
        open: bool,
        made: Vec<(i32, i32)>,
    }

    impl GatedGenerator {
        pub(crate) fn open(&self) {
            self.gate.lock().unwrap().open = true;
            self.changed.notify_all();
        }

        /// The chunks begun so far, in order.
        pub(crate) fn made(&self) -> Vec<(i32, i32)> {
            self.gate.lock().unwrap().made.clone()
        }

        /// Waits until a worker holds a chunk.
        pub(crate) fn wait_for_start(&self) {
            let gate = self.gate.lock().unwrap();
            drop(self.changed.wait_while(gate, |gate| gate.made.is_empty()));
        }
    }

    impl Generator for GatedGenerator {
        fn seed(&self) -> i64 {
            0
        }
        fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
            let mut gate = self.gate.lock().unwrap();
            gate.made.push((pos.x, pos.z));
            self.changed.notify_all();
            drop(self.changed.wait_while(gate, |gate| !gate.open));
            FlatGenerator::BDS.generate_proto(pos)
        }
        fn decorates(&self) -> bool {
            false
        }
        fn decorate(&self, _: &mut DecorationRegion<'_>) {}
        fn block_classes(&self) -> &'static [u8] {
            &[]
        }
        fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
            biome.into()
        }
        fn find_spawn(&self, _: &dyn Fn(ChunkPos) -> Chunk, _: WorldBounds) -> SpawnPoint {
            SpawnPoint { x: 0, y: 0, z: 0 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::GatedGenerator;
    use super::*;
    use crate::world::generator::FlatGenerator;

    /// Flat terrain within `bounds`, in the Overworld.
    fn flat(bounds: WorldBounds) -> ColumnSource {
        ColumnSource {
            dimension: 0,
            pipeline: Arc::new(ChunkPipeline::new(Arc::new(FlatGenerator::BDS))),
            bounds,
        }
    }

    #[tokio::test]
    async fn pool_generates_requested_chunks() {
        let source = flat(WorldBounds::Infinite);
        let worker = ChunkGenerationWorker::spawn(2);

        let receivers: Vec<_> = [(0, 0), (1, 0), (0, 1), (-3, 7)]
            .into_iter()
            .map(|(x, z)| (x, z, worker.generate(x, z, None, source.clone()).unwrap()))
            .collect();
        for (x, z, receiver) in receivers {
            let (column, loaded) = receiver.await.unwrap().unwrap();
            assert_eq!((column.chunk.x, column.chunk.z), (x, z));
            assert!(!loaded);
        }
    }

    /// The pool honours `world.bounds` like the inline path: chunks outside are air,
    /// chunks inside are generated terrain.
    #[tokio::test]
    async fn pool_generates_air_outside_world_bounds() {
        let source = flat(WorldBounds::Radius { radius_chunks: 1 });
        let worker = ChunkGenerationWorker::spawn(2);

        for (x, z, inside) in [(1, -1, true), (2, 0, false), (0, -5, false)] {
            let (column, loaded) = worker
                .generate(x, z, None, source.clone())
                .unwrap()
                .await
                .unwrap()
                .unwrap();
            assert!(!loaded);
            assert_eq!(
                column.chunk.highest_subchunk() == 0,
                !inside,
                "chunk ({x}, {z}) inside bounds: {inside}"
            );
        }
    }

    #[test]
    fn pick_skips_requests_sharing_decorations_with_in_flight_work() {
        let queue = [(1, 0), (2, 2), (3, 0), (0, 9)].map(|(x, z)| (0, ChunkPos::new(x, z)));
        let busy = (0, ChunkPos::new(0, 0));
        // (1, 0) and (2, 2) share decorations with `busy`; (3, 0) does not.
        assert_eq!(pick(queue, &[busy]), 2);
        // Nothing independent: serve the front.
        assert_eq!(pick(queue[..2].to_vec(), &[busy]), 0);
        assert_eq!(pick(queue, &[busy, (0, ChunkPos::new(5, 0))]), 3);
        // An idle pool keeps queue order.
        assert_eq!(pick(queue, &[]), 0);
        // Work on the same chunk of another dimension holds nothing up.
        assert_eq!(pick(queue, &[(1, ChunkPos::new(1, 0))]), 0);
        assert_eq!(pick(queue, &[busy, (1, ChunkPos::new(3, 0))]), 2);
        // The search is bounded.
        let far = |near: usize| {
            let near = std::iter::repeat_n((0, ChunkPos::new(1, 0)), near);
            pick(near.chain([(0, ChunkPos::new(9, 0))]), &[busy])
        };
        assert_eq!((far(LOOKAHEAD - 1), far(LOOKAHEAD)), (LOOKAHEAD - 1, 0));
    }

    /// Columns further apart than `i32` can say are not taken for neighbours.
    #[test]
    fn columns_at_opposite_ends_of_the_world_are_independent() {
        for (low, high) in [(i32::MIN, i32::MAX), (-1_073_741_824, 1_073_741_824)] {
            for (busy, near, far) in [(high, high - 1, low), (low, low + 1, high)] {
                let along_x = |at| (0, ChunkPos::new(at, 0));
                let along_z = |at| (0, ChunkPos::new(0, at));
                assert_eq!(pick([near, far].map(along_x), &[along_x(busy)]), 1);
                assert_eq!(pick([near, far].map(along_z), &[along_z(busy)]), 1);
            }
        }
    }

    /// Workers that take requests at the same time get columns without a common
    /// decoration while there are any of equal need, and those skipped come first
    /// once the work beside them is done, also if it panicked.
    #[test]
    fn concurrent_workers_take_independent_columns_of_the_most_needed() {
        let source = flat(WorldBounds::Infinite);
        let mut receivers = Vec::new();
        let mut request = |need, (x, z): (i32, i32)| {
            let (response_tx, receiver) = oneshot::channel();
            receivers.push(receiver);
            ChunkGenRequest {
                id: receivers.len() as u64,
                pos: ChunkPos::new(x, z),
                rank: Rank::new(need, (0.0, 0.0), (0, 0)),
                provider: None,
                source: source.clone(),
                response_tx,
            }
        };
        let mut pending = VecDeque::new();
        pending.extend([(0, 0), (1, 0)].map(|pos| request(Need::Requested, pos)));
        // Rows of adjacent columns, as a view asks for them.
        let view = (0..4).flat_map(|z| (10..22).map(move |x| (x, z)));
        pending.extend(view.map(|pos| request(Need::InView, pos)));
        pending.push_back(request(Need::Ahead, (-50, 0)));
        let shared = Shared {
            queue: Mutex::new(Queue {
                next_id: 0,
                pending,
                in_flight: Vec::new(),
                closed: true,
                workers: 0,
            }),
            ready: Condvar::new(),
        };
        let take = || {
            let (request, guard) = ChunkGenerationWorker::next_request(&shared).unwrap();
            ((request.pos.x, request.pos.z), guard)
        };

        // The second waits for the first, but nothing in view goes ahead of it.
        let requested = [take(), take()];
        assert_eq!(requested.each_ref().map(|taken| taken.0), [(0, 0), (1, 0)]);
        drop(requested);

        let mut busy: Vec<_> = (0..8).map(|_| take()).collect();
        let taken: Vec<_> = busy.iter().map(|taken| taken.0).collect();
        let rows = [0, 3].map(|z| [10, 13, 16, 19].map(|x| (x, z)));
        assert_eq!(taken, rows.concat());
        // All of the view is beside them now: its front, not the column further ahead.
        let beside = take();
        assert_eq!(beside.0, (11, 0));
        drop(beside);

        // Whoever was skipped is next as soon as its neighbours are done.
        let (done, rest): (Vec<_>, Vec<_>) = busy.drain(..).partition(|taken| taken.0.0 < 16);
        busy = rest;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _done = done;
            panic!("a generator failed");
        }))
        .unwrap_err();
        assert_eq!(shared.lock().in_flight.len(), busy.len());
        busy.push(take());
        assert_eq!(busy.last().unwrap().0, (12, 0));

        // Nobody is left out, and the least needed goes last.
        drop(busy);
        let mut last = None;
        while let Some((request, _guard)) = ChunkGenerationWorker::next_request(&shared) {
            last = Some((request.pos.x, request.pos.z));
        }
        assert_eq!(last, Some((-50, 0)));
        assert!(shared.lock().in_flight.is_empty());
    }

    #[test]
    fn auto_thread_count_leaves_a_core_to_the_tick() {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert_eq!(generation_threads(0), (cores - 1).clamp(1, 32));
        assert_eq!(generation_threads(3), 3);
    }

    /// A closed pool still serves who waits, and nobody else.
    #[tokio::test]
    async fn requests_without_a_receiver_are_not_generated() {
        let generator = Arc::new(GatedGenerator::default());
        let source = ColumnSource {
            dimension: 0,
            pipeline: Arc::new(ChunkPipeline::new(generator.clone())),
            bounds: WorldBounds::Infinite,
        };
        let worker = ChunkGenerationWorker::spawn(1);
        let ask = |x| worker.generate(x, 0, None, source.clone()).unwrap();
        let first = ask(1000);
        generator.wait_for_start();
        // 20 chunks apart, so none is skipped for being close to another.
        let (kept, orphaned): (Vec<_>, Vec<_>) = (0..40)
            .map(|i| (i, ask(i * 20)))
            .partition(|(i, _)| i % 10 == 9);
        drop(orphaned);
        drop(worker);
        generator.open();
        first.await.unwrap().unwrap();
        for (_, request) in kept {
            request.await.unwrap().unwrap();
        }
        assert_eq!(generator.made(), [1000, 180, 380, 580, 780].map(|x| (x, 0)));
    }

    /// A deep queue follows the latest ranking, whatever order it was filled in,
    /// and what has no rank any more is never generated.
    #[tokio::test]
    async fn waiting_requests_follow_the_latest_ranking() {
        let generator = Arc::new(GatedGenerator::default());
        let source = |dimension| ColumnSource {
            dimension,
            pipeline: Arc::new(ChunkPipeline::new(generator.clone())),
            bounds: WorldBounds::Infinite,
        };
        let worker = ChunkGenerationWorker::spawn(1);
        let first = worker.generate(100, 0, None, source(0)).unwrap();
        generator.wait_for_start();

        // 20 chunks apart, so none is skipped for being close to another.
        let requests: Vec<_> = [3, 0, 4, 1, 2]
            .map(|x| (x, worker.generate(x * 20, 0, None, source(0)).unwrap()))
            .into();
        let elsewhere = worker.generate(0, 0, None, source(1)).unwrap();
        let near = |pos: ChunkPos| Rank::new(Need::InView, (pos.x as f32, 0.0), (pos.x, pos.z));
        let ranked = worker.rank(0, |pos| {
            assert!(worker.shared.queue.try_lock().is_ok());
            Some(near(pos))
        });
        assert!(ranked.is_empty());
        let far = worker.rank(0, |pos| (pos.x < 60).then(|| near(pos)));
        assert_eq!(far, [ChunkPos::new(60, 0), ChunkPos::new(80, 0)]);

        generator.open();
        first.await.unwrap().unwrap();
        for (x, request) in requests {
            assert_eq!(request.await.is_ok(), x < 3, "request {x}");
        }
        elsewhere.await.unwrap().unwrap();
        // The other dimension's request has no rank, so it goes last.
        assert_eq!(
            generator.made(),
            [(100, 0), (0, 0), (20, 0), (40, 0), (0, 0)]
        );
    }
}
