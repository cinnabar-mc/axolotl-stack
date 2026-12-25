//! Tables of chunks the official Java Edition 1.21.11 server generated, and the comparison of
//! the Java-style generator with them, block by block. `tools/java-worldgen` writes the tables.
//!
//! A decorated chunk depends on the order in which the chunks around it were decorated, which
//! Java leaves to its scheduler. A site therefore holds the order the server recorded, and the
//! generator decorates in the same one.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use unastar::world::ChunkPos;
use unastar::world::generator::{
    ChunkPipeline, JavaDimension, JavaGenerationOptions, JavaGenerator, JavaTerrainStage,
};
use unastar_noise::features::{JavaBlock, JavaState};
use unastar_noise::java_biomes::JavaBiome;

#[derive(Deserialize)]
pub struct Table {
    pub version: String,
    /// Java block states with every property.
    pub palette: Vec<String>,
    pub biomes: Vec<String>,
    pub worlds: Vec<World>,
}

#[derive(Deserialize)]
pub struct World {
    pub seed: i64,
    pub dimension: String,
    /// False: no features and no structures, the terrain, surface and carvers alone.
    pub features: bool,
    pub sites: Vec<Site>,
}

/// Chunks whose decoration depends on one another, and on no other site's.
#[derive(Deserialize)]
pub struct Site {
    /// The chunks decorated (`x, z, 0`) and those whose light storage then became visible to
    /// the features of others (`x, z, 1`), in the server's order.
    pub order: Vec<[i32; 3]>,
    pub chunks: Vec<Column>,
}

#[derive(Deserialize)]
pub struct Column {
    pub pos: [i32; 2],
    /// `state, run length` pairs in (y, z, x) order from the bottom. Empty: only the biomes
    /// are compared.
    pub blocks: Vec<usize>,
    /// `biome, run length` pairs of the 4 x 4 x 4 cells, in the same order.
    pub biomes: Vec<usize>,
    /// The parity rows this chunk is evidence for, without `java/`.
    #[serde(default)]
    #[allow(dead_code)]
    pub rows: Vec<String>,
}

#[derive(Serialize)]
pub struct Outcome {
    pub pos: [i32; 2],
    pub blocks: usize,
    pub biomes: usize,
    /// `x y z: Java's state, ours`, the first of them.
    pub examples: Vec<String>,
    /// Which generator entries wrote into the chunk (`worldgen-coverage` builds).
    pub entries: BTreeSet<String>,
}

pub fn load<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut text = String::new();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn state(text: &str) -> JavaState {
    let (name, properties) = text.split_once('[').unwrap_or((text, "]"));
    let block = JavaBlock::by_name(name).unwrap_or_else(|| panic!("unknown block {name}"));
    let properties = properties.strip_suffix(']').unwrap();
    let mut state = block.default_state();
    let mut count = 0;
    for property in properties.split(',').filter(|p| !p.is_empty()) {
        let (key, value) = property.split_once('=').unwrap();
        state = state.with(key, value);
        count += 1;
    }
    assert_eq!(count, block.def().props.len(), "incomplete state {text}");
    state
}

pub fn dimension(name: &str) -> JavaDimension {
    match name {
        "overworld" => JavaDimension::Overworld,
        "nether" => JavaDimension::Nether,
        "end" => JavaDimension::End,
        other => panic!("unknown dimension {other}"),
    }
}

fn runs(pairs: &[usize]) -> impl Iterator<Item = usize> + '_ {
    pairs
        .chunks_exact(2)
        .flat_map(|run| std::iter::repeat_n(run[0], run[1]))
}

/// Runs `work` for `0..count` on every core, each thread with room for deep generation.
pub fn each(count: usize, work: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            return;
                        }
                        work(index);
                    }
                })
                .unwrap();
        }
    });
}

/// Every chunk of the world, ours against the table.
pub fn compare(table: &Table, world: &World) -> Vec<Outcome> {
    assert_eq!(table.version, unastar_noise::java_blocks::JAVA_VERSION);
    let palette: Vec<JavaState> = table.palette.iter().map(|text| state(text)).collect();
    let generator = Arc::new(JavaGenerator::with_options(
        world.seed,
        JavaGenerationOptions {
            dimension: dimension(&world.dimension),
            generate_structures: world.features,
            biome_features: world.features,
        },
    ));
    #[cfg(feature = "worldgen-coverage")]
    unastar_noise::coverage::set_targets(
        world
            .sites
            .iter()
            .flat_map(|site| site.chunks.iter().map(|c| (c.pos[0], c.pos[1]))),
    );
    let outcomes = Mutex::new(Vec::new());
    each(world.sites.len(), |index| {
        let site = &world.sites[index];
        let found = compare_site(table, &palette, world, site, &generator);
        outcomes.lock().unwrap().extend(found);
    });
    #[allow(unused_mut)]
    let mut outcomes = outcomes.into_inner().unwrap();
    #[cfg(feature = "worldgen-coverage")]
    {
        let mut entries: BTreeMap<[i32; 2], BTreeSet<String>> = BTreeMap::new();
        for ((x, z), kind, name) in unastar_noise::coverage::take_chunk_hits() {
            let entry = format!("{} {name}", kind.key());
            entries.entry([x, z]).or_default().insert(entry);
        }
        for outcome in &mut outcomes {
            outcome.entries = entries.remove(&outcome.pos).unwrap_or_default();
        }
    }
    outcomes
}

fn compare_site(
    table: &Table,
    palette: &[JavaState],
    world: &World,
    site: &Site,
    generator: &Arc<JavaGenerator>,
) -> Vec<Outcome> {
    let bounds = dimension(&world.dimension).block_bounds();
    let pipeline = ChunkPipeline::with_capacity(generator.clone(), 256);
    for &[x, z, light] in &site.order {
        if light == 1 {
            pipeline.light_origin(ChunkPos::new(x, z));
        } else {
            pipeline.decorate_origin(ChunkPos::new(x, z));
        }
    }
    let mut outcomes = Vec::new();
    for column in &site.chunks {
        let pos = ChunkPos::new(column.pos[0], column.pos[1]);
        let stage = if column.blocks.is_empty() {
            JavaTerrainStage::Biomes
        } else {
            JavaTerrainStage::Carvers
        };
        let proto = (!world.features).then(|| generator.generate_stage(pos, stage));
        let finished = world.features.then(|| {
            pipeline
                .native_full_snapshot(pos)
                .expect("a decorated chunk")
        });
        let chunk = finished
            .as_ref()
            .unwrap_or_else(|| &proto.as_ref().unwrap().chunk);
        let mut outcome = Outcome {
            pos: column.pos,
            blocks: 0,
            biomes: 0,
            examples: Vec::new(),
            entries: BTreeSet::new(),
        };
        let mut compared = 0;
        for (index, java) in runs(&column.blocks).enumerate() {
            let (x, z) = (index % 16, index / 16 % 16);
            let y = bounds.start + (index / 256) as i32;
            let ours = JavaState(chunk.get_block(x as u8, y as i16, z as u8) as u16);
            compared += 1;
            if ours != palette[java] {
                outcome.blocks += 1;
                if outcome.examples.len() < 40 {
                    outcome.examples.push(format!(
                        "{} {y} {}: {}, {ours}",
                        pos.x * 16 + x as i32,
                        pos.z * 16 + z as i32,
                        table.palette[java]
                    ));
                }
            }
        }
        assert!(
            compared == 256 * bounds.len() || column.blocks.is_empty(),
            "incomplete chunk {pos:?}"
        );
        for (index, java) in runs(&column.biomes).enumerate() {
            let (x, z) = (index % 4, index / 4 % 4);
            let y = bounds.start + (index / 16 * 4) as i32;
            let ours = match &proto {
                Some(proto) => {
                    let layer = (y - unastar::world::Chunk::STORAGE.start) as usize / 4;
                    proto.biomes.get(x, layer, z)
                }
                None => chunk
                    .biome_at(x as u8 * 4, y as i16, z as u8 * 4)
                    .expect("a biome") as u16,
            };
            let ours = JavaBiome::from_index(ours).map(|b| b.data().name);
            outcome.biomes += usize::from(ours != Some(table.biomes[java].as_str()));
        }
        outcomes.push(outcome);
    }
    outcomes
}

/// Where the server started structures, and in which chunks it looked for them.
#[derive(Deserialize)]
pub struct Starts {
    pub version: String,
    pub worlds: Vec<StartWorld>,
}

#[derive(Deserialize)]
pub struct StartWorld {
    pub seed: i64,
    pub dimension: String,
    /// `x, first z, chunks` of the rows of chunks the server decided about.
    pub scanned: Vec<[i32; 3]>,
    pub starts: Vec<Start>,
}

#[derive(Deserialize)]
pub struct Start {
    pub structure: String,
    pub pos: [i32; 2],
    /// Java moves some pieces up or down when it builds them: their heights are then not
    /// compared here, but in the blocks.
    pub built: bool,
    /// The boxes: min x, y, z, max x, y, z. Empty: only the start is compared.
    pub pieces: Vec<[i32; 6]>,
}

/// What differs in the starts of the world, one line each, by structure.
pub fn compare_starts(world: &StartWorld) -> BTreeMap<String, Vec<String>> {
    let generator = JavaGenerator::with_options(
        world.seed,
        JavaGenerationOptions {
            dimension: dimension(&world.dimension),
            generate_structures: true,
            biome_features: true,
        },
    );
    let mut java: BTreeMap<([i32; 2], &str), &Start> = BTreeMap::new();
    for start in &world.starts {
        java.insert((start.pos, start.structure.as_str()), start);
    }
    let failures: Mutex<BTreeMap<String, Vec<String>>> = Mutex::default();
    let fail = |structure: &str, line: String| {
        let mut failures = failures.lock().unwrap();
        failures.entry(structure.into()).or_default().push(line);
    };
    each(world.scanned.len(), |index| {
        let [x, first, count] = world.scanned[index];
        for z in first..first + count {
            let mut found = BTreeSet::new();
            for start in generator.structure_starts(x, z).iter() {
                let name = start.def().name.trim_start_matches("minecraft:");
                found.insert(name);
                let Some(java) = java.get(&([x, z], name)) else {
                    fail(name, format!("({x}, {z}): only ours starts"));
                    continue;
                };
                let ours: Vec<[i32; 6]> = start
                    .pieces
                    .iter()
                    .map(|piece| {
                        let b = piece.bbox();
                        [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z]
                    })
                    .collect();
                let flat = |b: &[i32; 6]| {
                    if java.built {
                        [b[0], 0, b[2], b[3], b[4] - b[1], b[5]]
                    } else {
                        *b
                    }
                };
                if !java.pieces.is_empty()
                    && !ours.iter().map(flat).eq(java.pieces.iter().map(flat))
                {
                    let first = ours
                        .iter()
                        .zip(&java.pieces)
                        .find(|(a, b)| flat(a) != flat(b));
                    let (ours, java) = (ours.len(), java.pieces.len());
                    let line = format!("({x}, {z}): {java} pieces, ours {ours}: {first:?}");
                    fail(name, line);
                }
            }
            for (_, name) in java.keys().filter(|(pos, _)| *pos == [x, z]) {
                if !found.contains(name) {
                    fail(name, format!("({x}, {z}): only Java starts"));
                }
            }
        }
    });
    failures.into_inner().unwrap()
}
