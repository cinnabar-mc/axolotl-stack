//! Generator trait and the chunk pipeline shared by every world generator.
//!
//! Independent generators cache per-chunk terrain and origin-relative decoration
//! write lists, replaying the nine origins that can affect each target.
//!
//! Native Java instead retains one mutable source world. Each FEATURES origin
//! completes once, observing all preceding writes; snapshots preserve the current
//! request boundary. Full native generation completes the target's nine-origin
//! halo before the explicit, fallible Bedrock conversion.
//!
//! Native biome ties retain the calling thread's previous search candidate.
//! Request order, worker assignment and source-cache history are part of the
//! comparison context, not normalized into seed-only deterministic output.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use super::proto::{NativeBiome, ProtoChunk};
use super::region::{DecorationRegion, DecorationWrites, SLOT_OFFSETS, slot_of};
use unastar_packs::cache::{Cache, Key};

use crate::world::chunk::Chunk;
use crate::world::known_structures::KnownStructure;
use crate::world::{ChunkPos, WorldBounds};

mod native;
mod replay;
use native::NativeSession;
use replay::{Lease, ReplayCache};

/// A spawn position chosen by a generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnPoint {
    /// Block x.
    pub x: i32,
    /// Block y of the block the player stands in (one above the floor).
    pub y: i32,
    /// Block z.
    pub z: i32,
}

impl SpawnPoint {
    /// The point `cache` has for `key`, or else what `search` finds, for the next start.
    pub(crate) fn kept(cache: &Cache, key: &Key, search: impl FnOnce() -> Self) -> Self {
        const KIND: &str = "spawn";
        if let Some(kept) = cache.read(KIND, key, 12)
            && let ([x, y, z], []) = kept.as_chunks()
        {
            let [x, y, z] = [*x, *y, *z].map(i32::from_le_bytes);
            return Self { x, y, z };
        }
        let found = search();
        let bytes = [found.x, found.y, found.z].map(i32::to_le_bytes).concat();
        cache.keep(KIND, key, bytes);
        found
    }
}

/// A world generator: terrain stages per chunk plus an optional 3x3 decoration stage.
///
/// Stateful source-native sampling must retain its original history semantics.
/// In particular, Java climate ties depend on the calling thread's previous
/// candidate; `(seed, position)` alone does not describe that native context.
pub trait Generator: Send + Sync + 'static {
    /// World seed.
    fn seed(&self) -> i64;

    /// Legal build/storage blocks. The default preserves Bedrock/flat Overworld geometry.
    fn world_bounds(&self) -> std::ops::Range<i32> {
        crate::world::chunk::MIN_Y..crate::world::chunk::MIN_Y + super::proto::WORLD_HEIGHT
    }

    /// Terrain stages for one chunk: noise, aquifers, ore veins, 3D biomes, surface, carvers.
    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk;

    /// Unpacked Bedrock terrain for a following surface pass, without actors or extra layers.
    fn dense_terrain(
        &self,
        _pos: ChunkPos,
    ) -> Option<(super::proto::DenseBlocks, super::QuartBiomes)> {
        None
    }

    /// Whether [`Generator::decorate`] places anything. Generators without decoration
    /// (flat, void) skip the 3x3 stage entirely.
    fn decorates(&self) -> bool;

    /// Decorate the region's origin chunk (features and structure pieces).
    fn decorate(&self, region: &mut DecorationRegion<'_>);

    /// Native decoration mutates its source world: later origins must observe
    /// earlier neighbor writes. Independent generators keep cached replay.
    fn decorates_in_order(&self) -> bool {
        false
    }

    /// Block-class flags (`unastar_noise::block_class`) indexed by native state id, used for
    /// the region's heightmaps. Non-decorating generators can return an empty slice.
    fn block_classes(&self) -> &'static [u8];

    /// Bedrock biome id for a generator-native biome.
    fn bedrock_biome(&self, biome: NativeBiome) -> u32;

    /// Bedrock biome ids of a chunk by block column (`z * 16 + x`), from a
    /// generator whose biomes are finer than the quarts of its protos and the
    /// same at every height.
    fn column_biomes(&self, _pos: ChunkPos) -> Option<[u32; 256]> {
        None
    }

    /// The chunk of the nearest stronghold to a block, if this generator makes
    /// any. Reads thousands of biomes: not for the tick.
    fn nearest_stronghold(&self, _x: i32, _z: i32) -> Option<(i32, i32)> {
        None
    }

    /// World spawn inside `bounds`. `chunk_at` returns finished chunks (decorated, with
    /// biomes, all air outside `bounds`) for generators that search the generated
    /// terrain; a search centres itself inside `bounds`.
    fn find_spawn(&self, chunk_at: &dyn Fn(ChunkPos) -> Chunk, bounds: WorldBounds) -> SpawnPoint;

    /// What this generator knows of places it has not generated, if it can be
    /// searched.
    fn finder(&self) -> Option<&dyn super::Finder> {
        None
    }

    /// The structures that reach into a chunk, from the seed alone; none by
    /// default. For a chunk this generator has just made it is a look at what it
    /// knows already, for another it may read the biomes of many chunks: not for
    /// the tick.
    fn structures_in(&self, _pos: ChunkPos) -> Vec<KnownStructure> {
        Vec::new()
    }
}

/// Bounded single-flight cache keyed by chunk position (FIFO eviction).
pub(crate) struct ChunkCache<V> {
    capacity: usize,
    inner: Mutex<CacheInner<V>>,
}

struct CacheInner<V> {
    map: HashMap<ChunkPos, Arc<OnceLock<Arc<V>>>>,
    order: VecDeque<ChunkPos>,
}

impl<V> ChunkCache<V> {
    pub(crate) fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "chunk cache capacity must be positive");
        Self {
            capacity,
            inner: Mutex::new(CacheInner {
                map: HashMap::with_capacity(capacity),
                order: VecDeque::with_capacity(capacity),
            }),
        }
    }

    pub(crate) fn get_or_compute(&self, pos: ChunkPos, compute: impl FnOnce() -> V) -> Arc<V> {
        let cell = {
            let mut inner = self.inner.lock().expect("chunk cache poisoned");
            if let Some(cell) = inner.map.get(&pos) {
                cell.clone()
            } else {
                if inner.order.len() >= self.capacity
                    && let Some(oldest) = inner.order.pop_front()
                {
                    inner.map.remove(&oldest);
                }
                let cell = Arc::new(OnceLock::new());
                inner.map.insert(pos, cell.clone());
                inner.order.push_back(pos);
                cell
            }
        };
        cell.get_or_init(|| Arc::new(compute())).clone()
    }

    fn len(&self) -> usize {
        self.inner.lock().expect("chunk cache poisoned").map.len()
    }
}

/// Runs `work` for every item, on as many threads as there are cores to run them.
fn on_all_cores<T: Send>(items: Vec<T>, work: impl Fn(T) + Sync) {
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let threads = cores.min(items.len());
    let items = Mutex::new(items.into_iter());
    let next = || items.lock().expect("a worker panicked").next();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(item) = next() {
                    work(item);
                }
            });
        }
    });
}

/// Ordered terrain and its biome history use the original 32×32 window.
pub const DEFAULT_PROTO_CACHE: usize = 1024;

// Per dimension, each replay cache limits idle entries and their estimated
// payload bytes. Active readers pin their data outside the idle byte budget.
const REPLAY_CAPACITY: usize = 16_384;
const PROTO_BYTES: usize = 256 << 20;
const JOURNAL_BYTES: usize = 64 << 20;
const FINAL_TARGET: u16 = 1 << SLOT_OFFSETS.len();
const NEIGHBOURS: u16 = FINAL_TARGET - 1;

/// Drives a [`Generator`] through proto, decoration and finalisation with caches.
pub struct ChunkPipeline {
    generator: Arc<dyn Generator>,
    protos: ReplayCache<Arc<ProtoChunk>>,
    decorations: ReplayCache<DecorationWrites>,
    native: Option<NativeSession>,
}

impl ChunkPipeline {
    /// Pipeline with the default cache sizes.
    pub fn new(generator: Arc<dyn Generator>) -> Self {
        let capacity = if generator.decorates_in_order() {
            DEFAULT_PROTO_CACHE
        } else {
            REPLAY_CAPACITY
        };
        Self::with_capacity(generator, capacity)
    }

    /// Independent replay limits each idle cache by count and payload bytes.
    /// Ordered sessions use the entry count for their history window.
    pub fn with_capacity(generator: Arc<dyn Generator>, proto_capacity: usize) -> Self {
        let native = generator
            .decorates_in_order()
            .then(|| NativeSession::new(proto_capacity));
        Self {
            generator,
            protos: ReplayCache::new(
                proto_capacity,
                PROTO_BYTES,
                NEIGHBOURS | FINAL_TARGET,
                |proto: &Arc<ProtoChunk>| {
                    size_of::<ProtoChunk>()
                        + proto.chunk.terrain_heap_bytes()
                        + size_of::<[NativeBiome; super::proto::QUARTS_PER_CHUNK]>()
                },
            ),
            decorations: ReplayCache::new(
                proto_capacity,
                JOURNAL_BYTES,
                NEIGHBOURS,
                DecorationWrites::cache_bytes,
            ),
            native,
        }
    }

    /// The generator this pipeline drives.
    pub fn generator(&self) -> &Arc<dyn Generator> {
        &self.generator
    }

    /// Cached (or freshly generated) proto chunk.
    pub fn proto(&self, pos: ChunkPos) -> Arc<ProtoChunk> {
        if let Some(native) = &self.native {
            return native.protos.get_or_compute(pos, || self.build_proto(pos));
        }
        Arc::clone(&self.proto_for(pos, 0))
    }

    /// The legal height range applies to both terrain and biome lookups.
    fn build_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let mut proto = self.generator.generate_proto(pos);
        proto.chunk.set_block_bounds(self.generator.world_bounds());
        proto.biomes.set_block_bounds(self.generator.world_bounds());
        proto
    }

    /// A probe or warm-up passes zero and consumes no neighbour's turn.
    fn proto_for(&self, pos: ChunkPos, consumer: u16) -> Lease<'_, Arc<ProtoChunk>> {
        self.protos
            .get(pos, consumer, || Arc::new(self.build_proto(pos)))
    }

    /// Independent-generator decoration, evaluated over unmodified proto chunks.
    fn decoration(&self, origin: ChunkPos, target: u16) -> Lease<'_, DecorationWrites> {
        self.decorations.get(origin, target, || {
            let protos = SLOT_OFFSETS.map(|(dx, dz)| {
                let pos = ChunkPos::new(origin.x + dx, origin.z + dz);
                self.proto_for(pos, 1 << slot_of(-dx, -dz))
            });
            let refs = protos.each_ref().map(|proto| proto.as_ref());
            let mut region = {
                let _region_stage =
                    unastar_noise::profile::scope(unastar_noise::profile::Stage::Region);
                DecorationRegion::new_with_bounds(
                    self.generator.seed(),
                    origin,
                    refs,
                    self.generator.block_classes(),
                    self.generator.world_bounds(),
                )
            };
            self.generator.decorate(&mut region);
            region.into_writes()
        })
    }

    /// Complete precisely one FEATURES origin. Native origins mutate their
    /// shared source world once; repeated requests preserve the existing state.
    pub fn decorate_origin(&self, origin: ChunkPos) -> std::io::Result<()> {
        if let Some(session) = &self.native {
            session.decorate(&*self.generator, origin)
        } else {
            self.decoration(origin, 0);
            Ok(())
        }
    }

    /// Observe native state at the current request boundary, without completing
    /// new neighboring feature origins. Independent replay has no such world.
    pub fn native_snapshot(&self, pos: ChunkPos) -> std::io::Result<Option<Chunk>> {
        let Some(session) = &self.native else {
            return Ok(None);
        };
        session.snapshot(&*self.generator, pos)
    }

    /// Observe a native chunk as Java's FULL status saves it: the current
    /// request boundary with pending ProtoChunk actors promoted from the block
    /// now at their position. Completes no new feature origins.
    pub fn native_full_snapshot(&self, pos: ChunkPos) -> std::io::Result<Option<Chunk>> {
        let chunk = self.native_snapshot(pos)?;
        #[cfg(feature = "java-data")]
        let chunk = chunk.map(|mut chunk| {
            if chunk.state_space().is_java() {
                chunk.promote_java_pending_actors();
            }
            chunk
        });
        Ok(chunk)
    }

    /// WG maps freeze when CARVERS commits, while native FEATURES and later
    /// neighbor writes update the four final maps. Do not rescan finished blocks
    /// to invent new WG values at an observation boundary.
    pub fn native_worldgen_heightmaps(
        &self,
        pos: ChunkPos,
    ) -> std::io::Result<Option<[[i16; 256]; 2]>> {
        let Some(session) = &self.native else {
            return Ok(None);
        };
        session.worldgen_heightmaps(pos)
    }

    /// Finished chunk converted once to Bedrock state ids for storage/network consumers.
    pub fn generate(&self, pos: ChunkPos) -> std::io::Result<Chunk> {
        let mut chunk = self.generate_native(pos)?;
        chunk.convert_to_bedrock()?;
        chunk.set_known_structures(self.generator.structures_in(pos).into());
        Ok(chunk)
    }

    /// Finished source-native chunk, before any lossy Java-to-Bedrock block mapping.
    ///
    /// Blocks, biome ids and actor recipes retain their source-edition identities.
    /// Native chunks complete their FEATURES halo and FULL actor promotion here.
    /// All lossy adaptation happens in the final `generate` boundary.
    pub fn generate_native(&self, pos: ChunkPos) -> std::io::Result<Chunk> {
        if let Some(session) = &self.native {
            // The target first, then its 3x3 halo in slot order.
            let origins: [ChunkPos; 10] = std::array::from_fn(|i| match i {
                0 => pos,
                _ => {
                    let (dx, dz) = SLOT_OFFSETS[i - 1];
                    ChunkPos::new(pos.x + dx, pos.z + dz)
                }
            });
            session.decorate_all(&*self.generator, origins)?;
            return self.native_full_snapshot(pos)?.ok_or_else(|| {
                std::io::Error::other("completed native origin has no source chunk")
            });
        }
        let generator = &self.generator;
        if !generator.decorates() {
            let mut proto = generator.generate_proto(pos);
            proto.chunk.set_block_bounds(generator.world_bounds());
            proto.biomes.set_block_bounds(generator.world_bounds());
            return Ok(self.finish(pos, proto.chunk, &proto.biomes));
        }
        let proto = self.proto_for(pos, FINAL_TARGET);
        let mut chunk = proto.chunk.clone();
        let classes = generator.block_classes();
        for (dx, dz) in SLOT_OFFSETS {
            let origin = ChunkPos::new(pos.x + dx, pos.z + dz);
            let writes = self.decoration(origin, 1 << slot_of(-dx, -dz));
            // `pos` seen from `origin` is at (-dx, -dz).
            writes.apply_merged(-dx, -dz, &mut chunk, &proto.chunk, classes);
        }
        Ok(self.finish(pos, chunk, &proto.biomes))
    }

    /// Column biomes take precedence even when the pack has no active feature rules.
    fn finish(&self, pos: ChunkPos, mut chunk: Chunk, quarts: &super::QuartBiomes) -> Chunk {
        if let Some(biomes) = self.generator.column_biomes(pos) {
            chunk.set_column_biomes(&biomes);
        } else if chunk.state_space().is_java() {
            chunk.set_biomes_from_quarts(quarts, u32::from);
        } else {
            chunk.set_biomes_from_quarts(quarts, |biome| self.generator.bedrock_biome(biome));
        }
        chunk.x = pos.x;
        chunk.z = pos.z;
        chunk
    }

    /// The finished chunk at `pos`, or an all-air chunk when `pos` lies outside `bounds`.
    ///
    /// Every bounded generation path (inline, the generation pool and the spawn search)
    /// goes through here. Out-of-bounds chunks still exist (as air) so the client can
    /// mesh the border.
    pub fn generate_within(&self, bounds: WorldBounds, pos: ChunkPos) -> std::io::Result<Chunk> {
        if !bounds.contains(pos) {
            tracing::debug!(chunk = ?(pos.x, pos.z), ?bounds, "Chunk outside world bounds - generating air");
            return Ok(Chunk::new(pos.x, pos.z));
        }
        self.generate(pos)
    }

    /// Tells a chunk that was saved without them which structures reach into it.
    pub fn complete(&self, bounds: WorldBounds, chunk: &mut Chunk) {
        let pos = ChunkPos::new(chunk.x, chunk.z);
        if chunk.known_structures().is_none() && bounds.contains(pos) {
            chunk.set_known_structures(self.generator.structures_in(pos).into());
        }
    }

    /// World spawn chosen by the generator over this pipeline's finished chunks, with no
    /// bounds.
    pub fn find_spawn(&self) -> SpawnPoint {
        self.find_spawn_within(WorldBounds::Infinite)
    }

    /// World spawn chosen by the generator inside `bounds`: the search is centred inside
    /// them and sees air outside them.
    pub fn find_spawn_within(&self, bounds: WorldBounds) -> SpawnPoint {
        self.generator.find_spawn(
            &|pos| {
                if bounds.contains(pos) {
                    self.make_inputs(pos);
                }
                self.generate_within(bounds, pos)
                    .expect("spawn chunk contains an unrepresentable native actor")
            },
            bounds,
        )
    }

    /// Makes what [`Self::generate`] needs for `pos` on all cores, into the caches. Only one
    /// chunk is wanted here, so the generation pool could not share the work.
    fn make_inputs(&self, pos: ChunkPos) {
        if self.native.is_some() || !self.generator.decorates() {
            return;
        }
        let around = |p: ChunkPos| SLOT_OFFSETS.map(|(dx, dz)| ChunkPos::new(p.x + dx, p.z + dz));
        let origins = around(pos);
        // Cached journals have already consumed their protos. Warming the
        // full 5×5 square would rebuild retired neighbours on every step.
        let mut protos = vec![pos];
        for origin in origins {
            if !self.decorations.contains(origin) {
                protos.extend(around(origin));
            }
        }
        protos.sort_unstable_by_key(|p| (p.x, p.z));
        protos.dedup();
        on_all_cores(protos, |pos| drop(self.proto(pos)));
        on_all_cores(origins.to_vec(), |origin| drop(self.decoration(origin, 0)));
    }

    /// Number of cached protos (for benchmarks and tests).
    pub fn cached_protos(&self) -> usize {
        self.native
            .as_ref()
            .map_or_else(|| self.protos.len(), |native| native.protos.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new chunk knows what its generator says, and so does one that was saved
    /// without it; what a chunk knows already is not asked, nor is anything outside
    /// the world.
    #[test]
    fn a_chunk_learns_its_structures_once() {
        use crate::world::known_structures::tests::reaching;
        let pipeline = ChunkPipeline::new(Arc::new(PillarGenerator::new()));
        let pos = ChunkPos::new(3, -2);
        let expected = reaching(pos);
        let made = pipeline.generate(pos).unwrap();
        assert_eq!(made.known_structures(), Some(&expected[..]));
        let mut saved = Chunk::new(pos.x, pos.z);
        pipeline.complete(WorldBounds::Infinite, &mut saved);
        assert_eq!(saved.known_structures(), Some(&expected[..]));
        let mut told = Chunk::new(pos.x, pos.z);
        told.set_known_structures(Vec::new().into());
        pipeline.complete(WorldBounds::Infinite, &mut told);
        assert_eq!(told.known_structures(), Some(&[][..]));
        let mut nowhere = Chunk::new(9, 0);
        pipeline.complete(WorldBounds::Radius { radius_chunks: 4 }, &mut nowhere);
        assert_eq!(nowhere.known_structures(), None);
    }

    /// Every chunk a start of Java's reaches into knows it, with its box. Most of
    /// its structures need the templates.
    #[cfg(feature = "java-data")]
    #[test]
    fn a_chunk_knows_the_structures_that_reach_into_it() {
        use crate::world::generator::JavaGenerator;
        if !unastar_noise::structures::template_data::TEMPLATES_EMBEDDED {
            return;
        }
        let java = JavaGenerator::new(12345);
        let pipeline = ChunkPipeline::new(Arc::new(JavaGenerator::new(12345)));
        let mut found = 0;
        for x in 0..24 {
            for z in 0..24 {
                for start in java.structure_starts(x, z).iter() {
                    let first = start.pieces[0].bbox();
                    let at = ChunkPos::new(first.min_x >> 4, first.min_z >> 4);
                    let mut chunk = Chunk::new(at.x, at.z);
                    pipeline.complete(WorldBounds::Infinite, &mut chunk);
                    let inside = glam::IVec3::new(first.min_x, first.min_y, first.min_z);
                    let known = chunk.known_structures().unwrap();
                    let known = known
                        .iter()
                        .find(|known| {
                            *known.name == *start.def().name && known.has_piece_at(inside)
                        })
                        .expect("the start");
                    assert_eq!(known.bounds.min.x, start.bbox.min_x);
                    assert_eq!(known.bounds.max.z, start.bbox.max_z);
                    found += 1;
                }
            }
        }
        assert!(found > 3, "{found} starts");
    }
    use crate::world::chunk::blocks;
    use crate::world::generator::region::{HeightmapKind, WorldGenRegion};
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Air is air, everything else blocks motion.
    static TEST_CLASSES: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let mut classes = vec![unastar_noise::block_class::BLOCKS_MOTION; 65536];
        classes[*blocks::AIR as usize] = unastar_noise::block_class::AIR;
        classes
    });

    /// Stone floor at y=0; decoration puts a 3-block pillar of dirt on the origin's
    /// (15, 15) corner column and a marker block just across the +x/+z border.
    struct PillarGenerator {
        native: bool,
        protos_made: AtomicUsize,
    }

    impl PillarGenerator {
        fn new() -> Self {
            Self {
                native: false,
                protos_made: AtomicUsize::new(0),
            }
        }
    }

    impl Generator for PillarGenerator {
        fn decorates_in_order(&self) -> bool {
            self.native
        }

        fn seed(&self) -> i64 {
            7
        }
        fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
            self.protos_made.fetch_add(1, Ordering::SeqCst);
            let mut proto = ProtoChunk::empty(pos, 1);
            proto.chunk.fill_floor(1, *blocks::STONE);
            proto
        }
        fn decorates(&self) -> bool {
            true
        }
        fn decorate(&self, region: &mut DecorationRegion<'_>) {
            let origin = region.origin();
            let (x, z) = (origin.x * 16 + 15, origin.z * 16 + 15);
            let top = region.heightmap(HeightmapKind::WorldSurfaceWg, x, z);
            for y in top..top + 3 {
                region.set_block(x, y, z, *blocks::DIRT);
            }
            // Spill into the +x/+z neighbour on top of the floor.
            let spill = region.heightmap(HeightmapKind::WorldSurfaceWg, x + 1, z + 1);
            region.set_block(x + 1, spill, z + 1, *blocks::GRASS_BLOCK);
        }
        fn structures_in(&self, pos: ChunkPos) -> Vec<KnownStructure> {
            crate::world::known_structures::tests::reaching(pos)
        }
        fn block_classes(&self) -> &'static [u8] {
            &TEST_CLASSES
        }
        fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
            biome as u32
        }
        fn find_spawn(
            &self,
            _chunk_at: &dyn Fn(ChunkPos) -> Chunk,
            _bounds: WorldBounds,
        ) -> SpawnPoint {
            SpawnPoint { x: 0, y: 1, z: 0 }
        }
    }

    fn snapshot(chunk: &Chunk) -> Vec<u32> {
        let mut out = Vec::new();
        for y in -1..5i16 {
            for z in 0..16u8 {
                for x in 0..16u8 {
                    out.push(chunk.get_block(x, y, z));
                }
            }
        }
        out
    }

    #[test]
    fn sustained_native_exploration_bounds_residency_and_preserves_neighbours() {
        let generator = || {
            Arc::new(PillarGenerator {
                native: true,
                ..PillarGenerator::new()
            })
        };
        let small = ChunkPipeline::with_capacity(generator(), 25);
        let reference = ChunkPipeline::new(generator());
        let session = small.native.as_ref().unwrap();
        let origin = ChunkPos::new(-1, -1);
        for pipeline in [&small, &reference] {
            pipeline.decorate_origin(origin).unwrap();
        }
        let path = (1..=48).map(|x| ChunkPos::new(x, 2)).chain([
            ChunkPos::new(0, 0),
            origin,
            ChunkPos::new(1, 2),
        ]);
        for pos in path {
            let expected = reference.generate_native(pos).unwrap();
            let actual = small.generate_native(pos).unwrap();
            assert_eq!(
                actual.stored_sections().collect::<Vec<_>>(),
                expected.stored_sections().collect::<Vec<_>>()
            );
            assert_eq!(actual.encode_biomes_disk(), expected.encode_biomes_disk());
            assert_eq!(
                small.native_worldgen_heightmaps(pos).unwrap(),
                reference.native_worldgen_heightmaps(pos).unwrap()
            );
            assert!(
                session.resident_chunks() <= 25,
                "{} resident chunks",
                session.resident_chunks()
            );
        }
    }

    #[test]
    fn decoration_spills_into_neighbours_and_is_order_independent() {
        let forward = ChunkPipeline::new(Arc::new(PillarGenerator::new()));
        let a = forward.generate(ChunkPos::new(0, 0)).unwrap();
        let b = forward.generate(ChunkPos::new(1, 1)).unwrap();

        let backward = ChunkPipeline::new(Arc::new(PillarGenerator::new()));
        let b2 = backward.generate(ChunkPos::new(1, 1)).unwrap();
        let a2 = backward.generate(ChunkPos::new(0, 0)).unwrap();

        assert_eq!(snapshot(&a), snapshot(&a2));
        assert_eq!(snapshot(&b), snapshot(&b2));
        // Own pillar on top of the y=0 floor.
        assert_eq!(a.get_block(15, 1, 15), *blocks::DIRT);
        assert_eq!(a.get_block(15, 3, 15), *blocks::DIRT);
        // The (-1,-1) origin's spill lands on (0, 0) of chunk (0, 0).
        assert_eq!(a.get_block(0, 1, 0), *blocks::GRASS_BLOCK);
        // And chunk (0,0)'s spill lands on (0, 0) of chunk (1, 1).
        assert_eq!(b.get_block(0, 1, 0), *blocks::GRASS_BLOCK);
    }

    #[test]
    fn protos_are_generated_once_per_position() {
        let generator = Arc::new(PillarGenerator::new());
        let pipeline = ChunkPipeline::new(generator.clone());
        pipeline.generate(ChunkPos::new(0, 0)).unwrap();
        // 5x5 protos for one finished chunk.
        assert_eq!(generator.protos_made.load(Ordering::SeqCst), 25);
        pipeline.generate(ChunkPos::new(1, 0)).unwrap();
        // Only the new column of 5.
        assert_eq!(generator.protos_made.load(Ordering::SeqCst), 30);
    }

    /// Independent tiles share their two-column halo and retire interior journals.
    #[test]
    fn tiled_replay_builds_each_proto_once_and_releases_consumed_journals() {
        const SIDE: i32 = 101;
        const TILE: i32 = 16;
        let generator = Arc::new(ActorGenerator::default());
        let pipeline = ChunkPipeline::new(generator.clone());
        for z in (0..SIDE).step_by(TILE as usize) {
            for x in (0..SIDE).step_by(TILE as usize) {
                for row in z..SIDE.min(z + TILE) {
                    for col in x..SIDE.min(x + TILE) {
                        pipeline.generate_native(ChunkPos::new(col, row)).unwrap();
                    }
                }
            }
        }
        let made = generator.protos_made.load(Ordering::Relaxed);
        let minimum = (SIDE + 4).pow(2) as usize;
        assert!(
            made * 100 < minimum * 105,
            "{made} protos for {minimum} positions"
        );
        let boundary = ((SIDE + 2).pow(2) - (SIDE - 2).pow(2)) as usize;
        assert_eq!(pipeline.decorations.len(), boundary);
        assert_eq!(pipeline.cached_protos(), minimum - SIDE.pow(2) as usize);
    }

    #[test]
    fn a_chunk_made_on_all_cores_is_the_same_and_made_once() {
        let serial = ChunkPipeline::new(Arc::new(PillarGenerator::new()));
        let generator = Arc::new(PillarGenerator::new());
        let parallel = ChunkPipeline::new(generator.clone());
        for pos in [ChunkPos::new(0, 0), ChunkPos::new(1, 0)] {
            parallel.make_inputs(pos);
            let made = generator.protos_made.load(Ordering::SeqCst);
            assert_eq!(
                snapshot(&parallel.generate(pos).unwrap()),
                snapshot(&serial.generate(pos).unwrap())
            );
            assert_eq!(generator.protos_made.load(Ordering::SeqCst), made);
        }
        // As many as `protos_are_generated_once_per_position` counts.
        assert_eq!(generator.protos_made.load(Ordering::SeqCst), 30);
    }

    #[test]
    fn a_kept_spawn_is_found_without_a_search() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path());
        let point = SpawnPoint {
            x: -5,
            y: 71,
            z: i32::MAX,
        };
        let key = Key::new("test");
        assert_eq!(SpawnPoint::kept(&cache, &key, || point), point);
        cache.write().unwrap();
        let kept = SpawnPoint::kept(&cache, &key, || panic!("searched again"));
        assert_eq!(kept, point);
        let other = SpawnPoint { x: 1, y: 2, z: 3 };
        let next = Key::new("another test");
        assert_eq!(SpawnPoint::kept(&cache, &next, || other), other);
    }

    #[test]
    fn heightmap_tracks_writes_in_the_region() {
        let generator = PillarGenerator::new();
        let protos: [ProtoChunk; 9] =
            SLOT_OFFSETS.map(|(dx, dz)| generator.generate_proto(ChunkPos::new(dx, dz)));
        let refs: [&ProtoChunk; 9] = std::array::from_fn(|slot| &protos[slot]);
        let mut region = DecorationRegion::new(7, ChunkPos::new(0, 0), refs, &TEST_CLASSES);
        assert_eq!(region.heightmap(HeightmapKind::WorldSurface, 3, 4), 1);
        region.set_block(3, 10, 4, *blocks::DIRT);
        assert_eq!(region.heightmap(HeightmapKind::WorldSurface, 3, 4), 11);
        region.set_block(3, 10, 4, *blocks::AIR);
        assert_eq!(region.heightmap(HeightmapKind::WorldSurface, 3, 4), 1);
        assert!(!region.set_block(40, 10, 4, *blocks::DIRT));
    }

    #[derive(Default)]
    struct ActorGenerator {
        protos_made: AtomicUsize,
    }

    impl Generator for ActorGenerator {
        fn seed(&self) -> i64 {
            7
        }
        fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
            use crate::world::block_entity::BlockEntity;
            self.protos_made.fetch_add(1, Ordering::Relaxed);
            let mut proto = ProtoChunk::empty(pos, 1);
            let chest = blocks::get_block_id("minecraft:chest");
            proto.chunk.set_block(5, 10, 5, chest);
            proto.chunk.set_block_entity(BlockEntity::generated(
                [pos.x * 16 + 5, 10, pos.z * 16 + 5],
                "Chest",
                &[],
                None,
                None,
            ));
            proto
        }
        fn decorates(&self) -> bool {
            true
        }
        fn decorate(&self, region: &mut DecorationRegion<'_>) {
            use crate::world::block_entity::{BlockEntity, LootTable};
            let pos = region.origin();
            // Metadata-only origin write overwrites its proto actor before any blocks.
            region.set_block_entity(BlockEntity::generated(
                [pos.x * 16 + 5, 10, pos.z * 16 + 5],
                "Chest",
                &[],
                Some(LootTable::Bedrock("loot_tables/chests/test.json", -7)),
                None,
            ));
            // The negative neighbour supplies this chunk's top-height chest.
            let position = [pos.x * 16 + 16, 319, pos.z * 16 + 16];
            region.set_block(
                position[0],
                position[1],
                position[2],
                blocks::get_block_id("minecraft:chest"),
            );
            region.set_block_entity(BlockEntity::generated(position, "Chest", &[], None, None));
            // A later block replacement must clear its actor in final replay.
            let replaced = [pos.x * 16 + 6, -64, pos.z * 16 + 6];
            region.set_block(
                replaced[0],
                replaced[1],
                replaced[2],
                blocks::get_block_id("minecraft:chest"),
            );
            region.set_block_entity(BlockEntity::generated(replaced, "Chest", &[], None, None));
            region.set_block(replaced[0], replaced[1], replaced[2], *blocks::STONE);
        }
        fn block_classes(&self) -> &'static [u8] {
            &TEST_CLASSES
        }
        fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
            biome as u32
        }
        fn find_spawn(
            &self,
            _chunk_at: &dyn Fn(ChunkPos) -> Chunk,
            _bounds: WorldBounds,
        ) -> SpawnPoint {
            SpawnPoint { x: 0, y: 11, z: 0 }
        }
    }

    fn actor_semantics(chunk: &Chunk) -> Vec<([i32; 3], zuri_nbt::NBTTag)> {
        let mut actors: Vec<_> = chunk
            .block_entities()
            .iter()
            .map(|entity| {
                let mut bytes = Vec::new();
                entity.write_disk_nbt(&mut bytes).unwrap();
                (
                    entity.position(),
                    zuri_nbt::NBTTag::read(bytes.as_slice(), zuri_nbt::encoding::LittleEndian)
                        .unwrap(),
                )
            })
            .collect();
        actors.sort_by_key(|(position, _)| *position);
        actors
    }

    #[test]
    fn pipeline_merges_proto_and_cached_neighbor_actors_independent_of_request_order() {
        let pos = ChunkPos::new(-1, -1);
        let next = ChunkPos::new(0, 0);
        let forward = ChunkPipeline::new(Arc::new(ActorGenerator::default()));
        let a = forward.generate(pos).unwrap();
        let b = forward.generate(next).unwrap();
        let backward = ChunkPipeline::new(Arc::new(ActorGenerator::default()));
        let b2 = backward.generate(next).unwrap();
        let a2 = backward.generate(pos).unwrap();
        assert_eq!(actor_semantics(&a), actor_semantics(&a2));
        assert_eq!(actor_semantics(&b), actor_semantics(&b2));
        assert_eq!(
            actor_semantics(&a),
            actor_semantics(&forward.generate(pos).unwrap())
        );
        let positions: Vec<_> = actor_semantics(&a)
            .into_iter()
            .map(|(position, _)| position)
            .collect();
        assert_eq!(positions, vec![[-16, 319, -16], [-11, 10, -11]]);
        assert_eq!(
            a.get_block(0, 319, 0),
            blocks::get_block_id("minecraft:chest")
        );
        assert_eq!(a.get_block(6, -64, 6), *blocks::STONE);
        let (_, zuri_nbt::NBTTag::Compound(fields)) = &actor_semantics(&a)[1] else {
            panic!()
        };
        assert_eq!(
            fields.0.get("LootTableSeed"),
            Some(&zuri_nbt::NBTTag::Long((-7).into()))
        );
    }
}
