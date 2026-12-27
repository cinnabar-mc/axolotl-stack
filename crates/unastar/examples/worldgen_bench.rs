//! Cold fixture cost, exclusive stage allocations/times, and real-pool throughput.
//!
//! See tools/worldgen-perf/README.md for affinity, A/B and profiling recipes.
//! Stage instrumentation requires `--features worldgen-profile`; normal builds have
//! no stage timers. Use normal builds for throughput and A/B wall-time comparisons.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unastar::world::ecs::generation_worker::{
    ChunkGenerationWorker, ColumnSource, generation_threads,
};
use unastar::world::generator::{ChunkPipeline, FlatGenerator, Generator};
use unastar::world::{Chunk, ChunkPos, WorldBounds, WorldGenerator};
use unastar_noise::profile::{self, Stage};

struct CountingAlloc;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
// Throughput must not serialize workers on allocation-counter cache lines.
static COUNTING: AtomicBool = AtomicBool::new(false);

fn allocation(bytes: usize, ptr: *mut u8) {
    if !ptr.is_null() && COUNTING.load(Ordering::Relaxed) {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
        profile::allocation(bytes);
    }
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        allocation(layout.size(), ptr);
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        allocation(layout.size(), ptr);
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let ptr = unsafe { System.realloc(ptr, layout, new_size) };
        allocation(new_size, ptr);
        ptr
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[derive(Deserialize)]
struct Fixture {
    seed: i64,
    chunks: Vec<FixturePos>,
}
#[derive(Deserialize)]
struct FixturePos {
    x: i32,
    z: i32,
}

struct Options {
    kind: String,
    mode: String,
    workers: Vec<usize>,
    json: bool,
    ratchet: Option<String>,
    seed: Option<i64>,
    side: Option<i32>,
    /// Only for the runtime modes.
    runtime: RuntimeOptions,
}

/// The seed of Calcite's published generation benchmark.
const RUNTIME_SEED: i64 = 114_862_964_781_274_189;

/// Chunks between the warmup square and the measured one: more than a chunk's
/// decoration reads, so warmup never fills a cache the measurement uses.
const WARMUP_GAP: i32 = 64;

#[derive(Default, PartialEq)]
struct RuntimeOptions {
    center: (i32, i32),
    chunks: Option<usize>,
    warmup: usize,
    threads: Option<usize>,
    hash: bool,
}

/// Side of the square of `chunks` chunks, which must be even so that it can be
/// centered on a chunk corner.
fn even_side(name: &str, chunks: usize) -> Result<i32> {
    let side = chunks.isqrt();
    ensure!(
        side * side == chunks && side.is_multiple_of(2),
        "{name} must be the square of an even number, such as 16384"
    );
    Ok(i32::try_from(side)?)
}

/// Chunks around a square that its generation may read.
const MARGIN: i64 = 64;

/// Row-major positions of the even-sided square whose middle is the north-west
/// corner of chunk `center`. Fails if a block of it, or next to it, has no
/// coordinate.
fn square(
    name: &'static str,
    center: (i64, i64),
    side: i32,
) -> Result<impl Iterator<Item = ChunkPos>> {
    let half = i64::from(side / 2);
    let span = |center: i64| -> Result<Range<i32>> {
        if side == 0 {
            return Ok(0..0);
        }
        let (start, end) = (center - half, center + half);
        for edge in [start - MARGIN, end + MARGIN] {
            let block = edge.checked_mul(16).map(i32::try_from);
            ensure!(
                matches!(block, Some(Ok(_))),
                "{name} reaches too far: chunk {edge} has no block coordinates"
            );
        }
        Ok(i32::try_from(start)?..i32::try_from(end)?)
    };
    let (xs, zs) = (span(center.0)?, span(center.1)?);
    Ok(zs.flat_map(move |z| xs.clone().map(move |x| ChunkPos::new(x, z))))
}

impl Options {
    fn is_runtime(&self) -> bool {
        matches!(self.mode.as_str(), "runtime-java" | "runtime-bedrock")
    }

    fn parse() -> Result<Self> {
        let mut options = Self {
            kind: "java".into(),
            mode: "serial".into(),
            workers: vec![1, 4, 8, 16],
            json: false,
            ratchet: None,
            seed: None,
            side: None,
            runtime: RuntimeOptions::default(),
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--json" => options.json = true,
                "--kind" => options.kind = args.next().context("--kind needs a value")?,
                "--mode" => options.mode = args.next().context("--mode needs a value")?,
                "--seed" => {
                    options.seed = Some(args.next().context("--seed needs a value")?.parse()?);
                }
                "--side" => {
                    let side = args
                        .next()
                        .context("--side needs a value")?
                        .parse::<i32>()?;
                    ensure!(side > 0 && side % 2 == 1, "--side must be positive and odd");
                    options.side = Some(side);
                }
                "--center-x" => {
                    options.runtime.center.0 =
                        args.next().context("--center-x needs a chunk")?.parse()?;
                }
                "--center-z" => {
                    options.runtime.center.1 =
                        args.next().context("--center-z needs a chunk")?.parse()?;
                }
                "--chunks" => {
                    let chunks = args.next().context("--chunks needs a count")?.parse()?;
                    ensure!(chunks > 0, "--chunks must be positive");
                    even_side("--chunks", chunks)?;
                    options.runtime.chunks = Some(chunks);
                }
                "--warmup" => {
                    options.runtime.warmup =
                        args.next().context("--warmup needs a count")?.parse()?;
                    even_side("--warmup", options.runtime.warmup)?;
                }
                "--threads" => {
                    let threads = args.next().context("--threads needs a count")?.parse()?;
                    ensure!(threads > 0, "--threads must be positive");
                    options.runtime.threads = Some(threads);
                }
                "--hash" => options.runtime.hash = true,
                "--ratchet" => {
                    options.ratchet = Some(args.next().context("--ratchet needs a path")?)
                }
                "--workers" => {
                    options.workers = args
                        .next()
                        .context("--workers needs a comma-separated list")?
                        .split(',')
                        .map(str::parse)
                        .collect::<std::result::Result<_, _>>()?;
                    ensure!(
                        options.workers.iter().all(|n| (1..=64).contains(n)),
                        "workers must be in 1..=64"
                    );
                }
                "--help" | "-h" => {
                    println!(
                        "worldgen_bench [--kind java|bedrock|flat] [--mode serial|throughput|spawn|area|network] [--workers 1,4,8,16] [--json] [--ratchet path]\nArea mode: [--seed N] [--side 101], a cold row-major square centered on chunk 0,0.\nRuntime modes: --mode runtime-java|runtime-bedrock [--seed N] [--center-x X] [--center-z Z] [--chunks 1024] [--warmup 0] [--threads N] [--hash]\n  read UNASTAR_JAVA_JAR, UNASTAR_BDS_DIR, UNASTAR_DATA_DIR and UNASTAR_CLIMATE_REPORT; no features needed.\nStage breakdown: build with --features worldgen-profile. Ratchets only accept serial stage-enabled runs."
                    );
                    std::process::exit(0);
                }
                _ => bail!("unknown argument {arg}"),
            }
        }
        ensure!(
            matches!(
                options.mode.as_str(),
                "serial" | "throughput" | "spawn" | "area" | "network"
            ) || options.is_runtime(),
            "unknown mode {}",
            options.mode
        );
        ensure!(
            options.mode == "area" || options.side.is_none(),
            "--side requires --mode area"
        );
        ensure!(
            options.mode == "area" || options.is_runtime() || options.seed.is_none(),
            "--seed requires --mode area or a runtime mode"
        );
        ensure!(
            options.is_runtime() || options.runtime == RuntimeOptions::default(),
            "--center-x, --center-z, --chunks, --warmup, --threads and --hash require a runtime mode"
        );
        ensure!(
            options.ratchet.is_none() || (options.mode == "serial" && profile::ENABLED),
            "--ratchet requires serial mode and --features worldgen-profile"
        );
        Ok(options)
    }
}

fn generator(kind: &str, _seed: i64) -> Result<Arc<dyn Generator>> {
    Ok(match kind {
        #[cfg(feature = "java-worldgen")]
        "java" => Arc::new(unastar::world::generator::JavaGenerator::new(_seed)),
        #[cfg(not(feature = "java-worldgen"))]
        "java" => {
            bail!("--kind java requires --features java-worldgen and UNASTAR_JAVA_SERVER_JAR")
        }
        "flat" => Arc::new(FlatGenerator::BDS),
        #[cfg(feature = "bedrock-worldgen")]
        "bedrock" => Arc::new(unastar::world::generator::bedrock::BedrockGenerator::new(
            _seed,
        )),
        #[cfg(not(feature = "bedrock-worldgen"))]
        "bedrock" => {
            bail!("--kind bedrock requires --features bedrock-worldgen and UNASTAR_BDS_DIR")
        }
        other => bail!("unknown kind {other}"),
    })
}

fn counters() -> (u64, u64) {
    (
        ALLOCS.load(Ordering::Relaxed),
        BYTES.load(Ordering::Relaxed),
    )
}

#[derive(Serialize, Deserialize)]
struct StageResult {
    calls: u64,
    allocations: u64,
    bytes: u64,
    ms: f64,
}

#[derive(Serialize, Deserialize)]
struct SerialResult {
    kind: String,
    profile: String,
    instrumented: bool,
    seed: i64,
    chunks: usize,
    setup_ms: f64,
    proto_ms: f64,
    finished_ms: f64,
    cached_protos: usize,
    allocations: u64,
    bytes: u64,
    stages: BTreeMap<String, StageResult>,
}

fn serial(options: &Options, fixture: &Fixture) -> Result<()> {
    let started = Instant::now();
    let generator = generator(&options.kind, fixture.seed)?;
    let setup_ms = started.elapsed().as_secs_f64() * 1e3;
    let started = Instant::now();
    for pos in &fixture.chunks {
        std::hint::black_box(generator.generate_proto(ChunkPos::new(pos.x, pos.z)));
    }
    let proto_ms = started.elapsed().as_secs_f64() * 1e3;
    // Match the historical workload: noise globals are warm, both pipeline caches
    // and structure state are cold. Setup and proto allocations are not in the gate.
    let pipeline = ChunkPipeline::new(generator);
    profile::reset();
    let (a0, b0) = counters();
    COUNTING.store(true, Ordering::Relaxed);
    let started = Instant::now();
    {
        let _scope = profile::scope(Stage::Pipeline);
        for pos in &fixture.chunks {
            std::hint::black_box(
                pipeline
                    .generate(ChunkPos::new(pos.x, pos.z))
                    .expect("worldgen benchmark produced an unrepresentable native actor"),
            );
        }
    }
    let finished_ms = started.elapsed().as_secs_f64() * 1e3;
    let (a1, b1) = counters();
    COUNTING.store(false, Ordering::Relaxed);
    let snapshot = profile::snapshot();
    let result = SerialResult {
        kind: options.kind.clone(),
        profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
        .into(),
        instrumented: profile::ENABLED,
        seed: fixture.seed,
        chunks: fixture.chunks.len(),
        setup_ms,
        proto_ms,
        finished_ms,
        cached_protos: pipeline.cached_protos(),
        allocations: a1 - a0,
        bytes: b1 - b0,
        stages: if profile::ENABLED {
            Stage::ALL
                .into_iter()
                .map(|stage| {
                    let c = snapshot[stage as usize];
                    (
                        stage.name().to_owned(),
                        StageResult {
                            calls: c.calls,
                            allocations: c.allocations,
                            bytes: c.bytes,
                            ms: c.elapsed.as_secs_f64() * 1e3,
                        },
                    )
                })
                .collect()
        } else {
            BTreeMap::new()
        },
    };
    if let Some(path) = &options.ratchet {
        let baseline: SerialResult = serde_json::from_slice(&std::fs::read(path)?)?;
        ensure!(
            baseline.kind == result.kind
                && baseline.seed == result.seed
                && baseline.chunks == result.chunks
                && baseline.instrumented
                && baseline.profile == result.profile,
            "ratchet workload/build mismatch"
        );
        ensure!(
            result.allocations <= baseline.allocations && result.bytes <= baseline.bytes,
            "finished allocations/bytes regressed: {}/{} > {}/{}",
            result.allocations,
            result.bytes,
            baseline.allocations,
            baseline.bytes
        );
        for (name, stage) in &result.stages {
            let base = baseline
                .stages
                .get(name)
                .with_context(|| format!("ratchet missing {name}"))?;
            ensure!(
                stage.allocations <= base.allocations && stage.bytes <= base.bytes,
                "{name} allocations/bytes regressed: {}/{} > {}/{}",
                stage.allocations,
                stage.bytes,
                base.allocations,
                base.bytes
            );
        }
    }
    if options.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        let n = result.chunks as f64;
        println!(
            "| kind | profile | instrumented | chunks | setup ms | proto ms/chunk | finished ms/chunk | protos | allocs/chunk | KiB/chunk |"
        );
        println!("|---|---|---|---:|---:|---:|---:|---:|---:|---:|");
        println!(
            "| {} | {} | {} | {} | {:.1} | {:.3} | {:.3} | {} | {:.2} | {:.2} |",
            result.kind,
            result.profile,
            result.instrumented,
            result.chunks,
            result.setup_ms,
            result.proto_ms / n,
            result.finished_ms / n,
            result.cached_protos,
            result.allocations as f64 / n,
            result.bytes as f64 / n / 1024.0
        );
        if profile::ENABLED {
            println!(
                "\n| exclusive stage | calls | ms/requested chunk | allocations/requested chunk | bytes/requested chunk |"
            );
            println!("|---|---:|---:|---:|---:|");
            for (name, c) in &result.stages {
                println!(
                    "| {name} | {} | {:.3} | {:.2} | {:.2} |",
                    c.calls,
                    c.ms / n,
                    c.allocations as f64 / n,
                    c.bytes as f64 / n
                );
            }
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct ThroughputResult {
    kind: String,
    seed: i64,
    instrumented: bool,
    workers: usize,
    workload: &'static str,
    chunks: usize,
    elapsed_ms: f64,
    chunks_per_second: f64,
    generation_ms: f64,
    generation_chunks_per_second: f64,
    cached_protos: usize,
    spawn: Option<(i32, i32, i32)>,
}

fn pool_run(
    options: &Options,
    fixture: &Fixture,
    workers: usize,
    spawn: bool,
) -> Result<ThroughputResult> {
    // Cold-world wall time includes generator setup, spawn search, worker startup,
    // requests, all neighbour generation, and completion of the final requested chunk.
    let started = Instant::now();
    let pipeline = Arc::new(ChunkPipeline::new(generator(&options.kind, fixture.seed)?));
    let center = spawn.then(|| pipeline.find_spawn());
    let positions: Vec<_> = if let Some(center) = center {
        let (cx, cz) = (center.x.div_euclid(16), center.z.div_euclid(16));
        // Center outward, matching the server's distance-prioritized load queue.
        let mut positions: Vec<_> = (-8..=8)
            .flat_map(|dx| (-8..=8).map(move |dz| (dx, dz)))
            .collect();
        positions.sort_by_key(|&(dx, dz)| (dx * dx + dz * dz, dx, dz));
        positions
            .into_iter()
            .map(|(dx, dz)| (cx + dx, cz + dz))
            .collect()
    } else {
        fixture.chunks.iter().map(|p| (p.x, p.z)).collect()
    };
    let mut generation_elapsed = std::time::Duration::ZERO;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let pool = ChunkGenerationWorker::spawn(workers);
        let source = ColumnSource {
            dimension: 0,
            pipeline: pipeline.clone(),
            bounds: WorldBounds::Infinite,
        };
        let generation_started = Instant::now();
        let receivers: Vec<_> = positions
            .iter()
            .map(|&(x, z)| {
                pool.generate(x, z, None, source.clone())
                    .context("generation pool stopped")
            })
            .collect::<Result<_>>()?;
        for receiver in receivers {
            let (chunk, loaded) = receiver.await.context("generation worker panicked")??;
            ensure!(!loaded, "cold benchmark unexpectedly loaded storage");
            std::hint::black_box(chunk);
        }
        generation_elapsed = generation_started.elapsed();
        Ok::<_, anyhow::Error>(())
    })?;
    let elapsed = started.elapsed();
    Ok(ThroughputResult {
        kind: options.kind.clone(),
        seed: fixture.seed,
        instrumented: profile::ENABLED,
        workers,
        workload: if spawn {
            "cold_spawn_radius_8_square"
        } else if options.mode == "area" {
            "cold_origin_square"
        } else {
            "cold_fixture"
        },
        chunks: positions.len(),
        elapsed_ms: elapsed.as_secs_f64() * 1e3,
        chunks_per_second: positions.len() as f64 / elapsed.as_secs_f64(),
        generation_ms: generation_elapsed.as_secs_f64() * 1e3,
        generation_chunks_per_second: positions.len() as f64 / generation_elapsed.as_secs_f64(),
        cached_protos: pipeline.cached_protos(),
        spawn: center.map(|p| (p.x, p.y, p.z)),
    })
}

#[derive(Serialize)]
struct NetworkResult {
    kind: String,
    chunks: usize,
    /// Finished chunk generation (single thread, cold pipeline), per chunk.
    generate_ms: f64,
    /// `Chunk::encode_biomes`: the `LevelChunk` payload, per chunk.
    serialize_ms: f64,
    /// Packet framing without compression, per chunk.
    packet_ms: f64,
    /// Packet framing plus deflate at each level, per chunk.
    compress_ms: BTreeMap<u32, f64>,
    payload_bytes: f64,
    compressed_bytes: BTreeMap<u32, f64>,
    /// `LevelDBWorldProvider::save_column`, per chunk.
    storage_save_ms: f64,
    /// `LevelDBWorldProvider::load_column` of a stored chunk, per chunk
    /// (reopened database: a cold block cache).
    storage_load_ms: f64,
}

/// Saves the chunks to a scratch LevelDB world, reopens it and loads them
/// again: per-chunk save and cold load time.
fn storage(chunks: &[Chunk]) -> Result<(f64, f64)> {
    use unastar::storage::{ChunkColumn, LevelDBWorldProvider, WorldProvider};
    let dir = tempfile::tempdir()?;
    let n = chunks.len() as f64;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let provider = LevelDBWorldProvider::open(dir.path())?;
        let started = Instant::now();
        for chunk in chunks {
            let pos = ChunkPos::new(chunk.x, chunk.z);
            provider
                .save_column(pos, 0, &ChunkColumn::new(chunk.clone()))
                .await?;
        }
        let save_ms = started.elapsed().as_secs_f64() * 1e3 / n;
        drop(provider);
        let provider = LevelDBWorldProvider::open(dir.path())?;
        let started = Instant::now();
        for chunk in chunks {
            let loaded = provider
                .load_column(ChunkPos::new(chunk.x, chunk.z), 0)
                .await?
                .context("stored chunk loads")?;
            std::hint::black_box(loaded);
        }
        let load_ms = started.elapsed().as_secs_f64() * 1e3 / n;
        Ok((save_ms, load_ms))
    })
}

/// Per-chunk cost of the network stages after generation, single-threaded:
/// serialize the chunk, frame its `LevelChunk` packet, and compress the
/// batch the way a session does (one chunk per batch).
fn network(options: &Options, fixture: &Fixture) -> Result<()> {
    use jolyne::proto::batch::{BatchCodec, BatchCompression, BatchEncoding};
    use jolyne::valentine::types::{ChunkPos as WireChunkPos, DimensionType};
    use jolyne::valentine::{LevelChunkPacket, McpePacket};

    let pipeline = ChunkPipeline::new(generator(&options.kind, fixture.seed)?);
    let n = fixture.chunks.len() as f64;
    let started = Instant::now();
    let chunks: Vec<_> = fixture
        .chunks
        .iter()
        .map(|pos| pipeline.generate(ChunkPos::new(pos.x, pos.z)))
        .collect::<std::io::Result<_>>()?;
    let generate_ms = started.elapsed().as_secs_f64() * 1e3 / n;

    let started = Instant::now();
    let payloads: Vec<Vec<u8>> = chunks.iter().map(|c| c.encode_biomes()).collect();
    let serialize_ms = started.elapsed().as_secs_f64() * 1e3 / n;
    let payload_bytes = payloads.iter().map(Vec::len).sum::<usize>() as f64 / n;
    let packets: Vec<McpePacket> = chunks
        .iter()
        .zip(&payloads)
        .map(|(chunk, payload)| {
            McpePacket::from(LevelChunkPacket {
                chunk_position: WireChunkPos {
                    x: chunk.x,
                    z: chunk.z,
                },
                dimension_id: DimensionType { value: 0 },
                subchunks_count: 0,
                client_request_sub_chunk_limit: Some(chunk.highest_subchunk() as i32),
                cache_enabled: false,
                cache_metadata: vec![],
                serialized_chunk_data: payload.clone().into(),
                is_client_biome_update: false,
            })
        })
        .collect();
    let encode = |algorithm, level| -> Result<(f64, f64)> {
        let mut codec = BatchCodec::new(BatchEncoding {
            enabled: true,
            algorithm,
            level,
            threshold: 1,
            prefix: true,
        })?;
        let mut out = bytes::BytesMut::new();
        let mut total = 0usize;
        let started = Instant::now();
        for packet in &packets {
            out.clear();
            codec.encode_batch_multi_into(std::slice::from_ref(packet), &mut out)?;
            total += out.len();
        }
        Ok((started.elapsed().as_secs_f64() * 1e3 / n, total as f64 / n))
    };
    let (packet_ms, _) = encode(BatchCompression::None, 0)?;
    let mut compress_ms = BTreeMap::new();
    let mut compressed_bytes = BTreeMap::new();
    for level in [1, 4, 7] {
        let (ms, bytes) = encode(BatchCompression::Deflate, level)?;
        compress_ms.insert(level, ms);
        compressed_bytes.insert(level, bytes);
    }
    let (storage_save_ms, storage_load_ms) = storage(&chunks)?;
    let result = NetworkResult {
        kind: options.kind.clone(),
        chunks: chunks.len(),
        generate_ms,
        serialize_ms,
        packet_ms,
        compress_ms,
        payload_bytes,
        compressed_bytes,
        storage_save_ms,
        storage_load_ms,
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

/// A nonempty path from the environment.
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The generator a server with the same local inputs would run. Nothing of
/// Mojang's is in the binary: every table comes from the named paths.
fn runtime_generator(mode: &str, seed: i64) -> Result<Arc<dyn Generator>> {
    unastar_data::runtime::install(env_path("UNASTAR_DATA_DIR").as_deref())
        .map_err(anyhow::Error::msg)?;
    // Only needed until the tables are loaded.
    let report = tempfile::tempdir()?;
    let climate = env_path("UNASTAR_CLIMATE_REPORT");
    if let Some(path) = &climate {
        std::fs::copy(path, report.path().join("biome_parameters_overworld.json"))
            .with_context(|| format!("UNASTAR_CLIMATE_REPORT ({})", path.display()))?;
    }
    let jar = env_path("UNASTAR_JAVA_JAR").or_else(|| env_path("UNASTAR_JAVA_SERVER_JAR"));
    ensure!(
        climate.is_none() || jar.is_some(),
        "UNASTAR_CLIMATE_REPORT needs UNASTAR_JAVA_JAR"
    );
    let dir = climate.is_some().then(|| report.path());
    let mut generator = WorldGenerator::bedrock(seed);
    if mode == "runtime-java" {
        generator = WorldGenerator::RuntimeOverworld { seed };
    } else if let WorldGenerator::Bedrock { bds_dir, .. } = &mut generator {
        let path = env_path("UNASTAR_BDS_DIR").context("runtime-bedrock needs UNASTAR_BDS_DIR")?;
        *bds_dir = Some(path.into());
    }
    generator
        .build_with_data(dir, jar.as_deref())
        .map_err(anyhow::Error::msg)
}

/// Digest of everything a chunk is to a player: both block layers, the biome of
/// every block and the height map.
fn chunk_digest(chunk: &Chunk) -> [u8; 32] {
    let columns = || (0..16).flat_map(|z| (0..16).map(move |x| (x, z)));
    let mut bytes = Vec::with_capacity(16 * 16 * 384 * 12);
    bytes.extend(chunk.x.to_le_bytes());
    bytes.extend(chunk.z.to_le_bytes());
    for y in chunk.block_bounds() {
        let y = y as i16;
        for (x, z) in columns() {
            bytes.extend(chunk.get_block_layer(x, y, z, 0).to_le_bytes());
            bytes.extend(chunk.get_block_layer(x, y, z, 1).to_le_bytes());
            let biome = chunk.biome_at(x, y, z).unwrap_or(u32::MAX);
            bytes.extend(biome.to_le_bytes());
        }
    }
    for (x, z) in columns() {
        bytes.extend(chunk.height_map().at(x, z).to_le_bytes());
    }
    Sha256::digest(&bytes).into()
}

/// Generates `positions` on `pool`, keeping only a few requests per worker in
/// flight so finished chunks never pile up. Returns how many it generated and, if
/// wanted, their digests in the order of `positions`.
async fn generate_all(
    pool: &ChunkGenerationWorker,
    source: &ColumnSource,
    positions: impl Iterator<Item = ChunkPos>,
    hash: bool,
) -> Result<(usize, Vec<[u8; 32]>)> {
    const REQUESTS_PER_WORKER: usize = 8;
    let mut positions = positions.fuse();
    let mut requests = VecDeque::new();
    let mut digests = VecDeque::new();
    let mut done = Vec::new();
    let mut generated = 0;
    loop {
        while requests.len() < pool.threads() * REQUESTS_PER_WORKER
            && let Some(pos) = positions.next()
        {
            requests.push_back(
                pool.generate(pos.x, pos.z, None, source.clone())
                    .context("generation pool stopped")?,
            );
        }
        let Some(request) = requests.pop_front() else {
            break;
        };
        let (column, loaded) = request.await.context("generation worker panicked")??;
        ensure!(!loaded, "cold benchmark unexpectedly loaded storage");
        generated += 1;
        if hash {
            digests.push_back(tokio::task::spawn_blocking(move || {
                chunk_digest(&column.chunk)
            }));
            if digests.len() > pool.threads() * REQUESTS_PER_WORKER
                && let Some(digest) = digests.pop_front()
            {
                done.push(digest.await?);
            }
        } else {
            std::hint::black_box(column);
        }
    }
    for digest in digests {
        done.push(digest.await?);
    }
    Ok((generated, done))
}

#[derive(Serialize)]
struct RuntimeResult {
    mode: String,
    seed: i64,
    center: (i32, i32),
    chunks: usize,
    warmup: usize,
    threads: usize,
    setup_ms: f64,
    warmup_ms: f64,
    generation_ms: f64,
    /// Includes the digests with `--hash`: compare rates without it.
    chunks_per_second: f64,
    /// SHA-256 over the chunks' digests in row-major order.
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
}

/// Generates an even-sided square with the tables a default build loads from
/// local files, on the server's generation pool.
fn runtime(options: &Options) -> Result<()> {
    let RuntimeOptions {
        center,
        chunks,
        warmup,
        threads,
        hash,
    } = options.runtime;
    let chunks = chunks.unwrap_or(1024);
    let threads = threads.unwrap_or_else(|| generation_threads(0));
    let seed = options.seed.unwrap_or(RUNTIME_SEED);
    let (side, warm_side) = (
        even_side("--chunks", chunks)?,
        even_side("--warmup", warmup)?,
    );
    // Before any work, so a square past the edge fails at once.
    let center = (i64::from(center.0), i64::from(center.1));
    let away = i64::from(side / 2 + warm_side / 2) + i64::from(WARMUP_GAP);
    let measured = square("--chunks", center, side)?;
    let warm = square("--warmup", (center.0 + away, center.1), warm_side)?;
    let started = Instant::now();
    let source = ColumnSource {
        dimension: 0,
        pipeline: Arc::new(ChunkPipeline::new(runtime_generator(&options.mode, seed)?)),
        bounds: WorldBounds::Infinite,
    };
    let setup_ms = started.elapsed().as_secs_f64() * 1e3;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(threads)
        .build()?;
    let (warmup_ms, generation_ms, digests) = runtime.block_on(async {
        let pool = ChunkGenerationWorker::spawn(threads);
        let started = Instant::now();
        let (warmed, _) = generate_all(&pool, &source, warm, false).await?;
        let warmup_ms = started.elapsed().as_secs_f64() * 1e3;
        ensure!(warmed == warmup, "warmed {warmed} of {warmup} chunks");
        let started = Instant::now();
        let (generated, digests) = generate_all(&pool, &source, measured, hash).await?;
        let generation_ms = started.elapsed().as_secs_f64() * 1e3;
        ensure!(
            generated == chunks,
            "generated {generated} of {chunks} chunks"
        );
        let expected = if hash { chunks } else { 0 };
        ensure!(digests.len() == expected, "hashed {} chunks", digests.len());
        Ok::<_, anyhow::Error>((warmup_ms, generation_ms, digests))
    })?;
    let result = RuntimeResult {
        mode: options.mode.clone(),
        seed,
        center: options.runtime.center,
        chunks,
        warmup,
        threads,
        setup_ms,
        warmup_ms,
        generation_ms,
        chunks_per_second: chunks as f64 / generation_ms * 1e3,
        hash: hash.then(|| format!("{:x}", Sha256::digest(digests.concat()))),
    };
    if options.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    println!(
        "| mode | seed | center | chunks | warmup | threads | setup ms | generation ms | chunks/s |"
    );
    println!("|---|---:|---|---:|---:|---:|---:|---:|---:|");
    println!(
        "| {} | {} | {:?} | {} | {} | {} | {:.1} | {:.1} | {:.1} |",
        result.mode,
        result.seed,
        result.center,
        result.chunks,
        result.warmup,
        result.threads,
        result.setup_ms,
        result.generation_ms,
        result.chunks_per_second
    );
    if let Some(hash) = result.hash {
        println!("\nhash {hash}");
    }
    Ok(())
}

fn run() -> Result<()> {
    let options = Options::parse()?;
    if options.is_runtime() {
        return runtime(&options);
    }
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bds_1_26_51_seed_12345.json");
    let mut fixture: Fixture = serde_json::from_slice(&std::fs::read(path)?)?;
    if options.mode == "area" {
        let radius = options.side.unwrap_or(101) / 2;
        fixture = Fixture {
            seed: options.seed.unwrap_or(fixture.seed),
            chunks: (-radius..=radius)
                .flat_map(|z| (-radius..=radius).map(move |x| FixturePos { x, z }))
                .collect(),
        };
    }
    match options.mode.as_str() {
        "serial" => serial(&options, &fixture),
        "network" => network(&options, &fixture),
        _ => {
            let mut results = Vec::new();
            for &workers in &options.workers {
                if options.mode != "spawn" {
                    results.push(pool_run(&options, &fixture, workers, false)?);
                }
                if options.mode != "area" {
                    results.push(pool_run(&options, &fixture, workers, true)?);
                }
            }
            if options.json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                println!(
                    "| kind | seed | instrumented | workers | workload | chunks | cold ms | generation ms | generation chunks/s | cached protos | spawn |"
                );
                println!("|---|---:|---|---:|---|---:|---:|---:|---:|---:|---|");
                for r in results {
                    println!(
                        "| {} | {} | {} | {} | {} | {} | {:.2} | {:.2} | {:.2} | {} | {:?} |",
                        r.kind,
                        r.seed,
                        r.instrumented,
                        r.workers,
                        r.workload,
                        r.chunks,
                        r.elapsed_ms,
                        r.generation_ms,
                        r.generation_chunks_per_second,
                        r.cached_protos,
                        r.spawn
                    );
                }
            }
            Ok(())
        }
    }
}

fn main() -> Result<()> {
    // Terrain generation and spawn search need a large debug stack on Windows.
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(run)?
        .join()
        .map_err(|_| anyhow::anyhow!("benchmark thread panicked"))?
}
