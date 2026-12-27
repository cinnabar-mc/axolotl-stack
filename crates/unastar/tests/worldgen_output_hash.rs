//! Optimization gate: exact generated chunk bytes, not statistical vanilla parity.
//!
//! SHA-256 covers coordinates, all 24 block-storage subchunks (framed by length;
//! a section saved with no record, all air, counts as length 0),
//! disk biome/heightmap bytes and network biome bytes in fixture request order.
//! A separate digest covers block actors sorted by position with canonical NBT
//! compound-key order, avoiding persistence hash-map iteration nondeterminism.
//! Goldens must be captured before an optimization; correctness changes require
//! separate evidence and an explicit golden update, never a performance exception.

#![cfg(any(feature = "java-worldgen", feature = "bedrock-worldgen"))]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use unastar::world::generator::{ChunkPipeline, Generator};
use unastar::world::{Chunk, ChunkPos};

#[derive(Deserialize)]
struct Fixture {
    seed: i64,
    chunks: Vec<Position>,
}
#[derive(Deserialize)]
struct Position {
    x: i32,
    z: i32,
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ChunkHash {
    x: i32,
    z: i32,
    sha256: String,
    block_entities_sha256: String,
}

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// The fixture's chunks, generated in its order.
fn generate(make_generator: fn(i64) -> Arc<dyn Generator>) -> Vec<Chunk> {
    let path = fixtures().join("bds_1_26_51_seed_12345.json");
    let fixture: Fixture = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let pipeline = ChunkPipeline::new(make_generator(fixture.seed));
            fixture
                .chunks
                .iter()
                .map(|p| {
                    pipeline
                        .generate(ChunkPos::new(p.x, p.z))
                        .expect("fixture chunk has representable actors")
                })
                .collect()
        })
        .unwrap()
        .join()
        .unwrap()
}

/// The hash of `chunk` whose section at `y` is saved as `section(y)`.
fn hash(chunk: &Chunk, section: impl Fn(i32) -> Vec<u8>) -> ChunkHash {
    let mut digest = Sha256::new();
    digest.update(chunk.x.to_le_bytes());
    digest.update(chunk.z.to_le_bytes());
    for y in -4..20 {
        let bytes = section(y);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    for bytes in [chunk.encode_biomes_disk(), chunk.encode_biomes()] {
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    let mut actors: Vec<_> = chunk.block_entities().iter().collect();
    actors.sort_by_key(|actor| actor.position());
    let mut actor_digest = Sha256::new();
    actor_digest.update((actors.len() as u64).to_le_bytes());
    for actor in actors {
        for coordinate in actor.position() {
            actor_digest.update(coordinate.to_le_bytes());
        }
        let tag = unastar_packs::nbt::read_compound(
            "worldgen output hash",
            actor.network_nbt().0.as_ref(),
            unastar_packs::nbt::Encoding::NetworkLittleEndian,
        )
        .unwrap();
        let bytes = unastar_packs::nbt::encode_java(&tag);
        actor_digest.update((bytes.len() as u64).to_le_bytes());
        actor_digest.update(bytes);
    }
    ChunkHash {
        x: chunk.x,
        z: chunk.z,
        sha256: format!("{:x}", digest.finalize()),
        block_entities_sha256: format!("{:x}", actor_digest.finalize()),
    }
}

fn saved(chunk: &Chunk) -> ChunkHash {
    hash(chunk, |y| chunk.encode_subchunk_disk(y).unwrap_or_default())
}

fn golden(kind: &str) -> Vec<ChunkHash> {
    let path = fixtures().join(format!("worldgen_output_hash_{kind}.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn verify(kind: &str, make_generator: fn(i64) -> Arc<dyn Generator>) {
    let actual: Vec<ChunkHash> = generate(make_generator).iter().map(saved).collect();
    // Emitted on failure with --nocapture to review an explicitly authorized update.
    println!(
        "{kind} exact fixture hashes: {}",
        serde_json::to_string_pretty(&actual).unwrap()
    );
    assert_eq!(
        actual,
        golden(kind),
        "{kind}: generated chunk bytes changed"
    );
}

#[cfg(feature = "java-worldgen")]
#[test]
fn java_fixture_chunk_bytes_are_unchanged() {
    verify("java", |seed| {
        Arc::new(unastar::world::generator::JavaGenerator::new(seed))
    });
}

#[cfg(feature = "bedrock-worldgen")]
#[test]
fn bedrock_fixture_chunk_bytes_are_unchanged() {
    verify("bedrock", |seed| {
        Arc::new(unastar::world::generator::bedrock::BedrockGenerator::new(
            seed,
        ))
    });
}

/// A world that began with version 2 goes on with the biomes, caves and all else it had
/// (decision 0154): the bytes are those of before version 3.
#[cfg(feature = "bedrock-worldgen")]
#[test]
fn version_2_of_the_bedrock_generator_is_kept() {
    verify("bedrock_version_2", |seed| {
        Arc::new(unastar::world::generator::bedrock::BedrockGenerator::of_version(seed, 2))
    });
}

/// Whether #158, which puts water into the liquid layer under the plants that
/// stand in it, explains every chunk that differs from the golden: without that
/// water the bytes must be the old ones. The golden has only hashes, so for a
/// chunk that still differs this prints what else could be new in it.
#[cfg(feature = "bedrock-worldgen")]
#[test]
#[ignore = "compares with the golden from before the water under plants"]
fn water_under_plants_explains_every_changed_chunk() {
    use std::collections::BTreeMap;
    use unastar::registry::BlockRegistry;
    use unastar::world::chunk::blocks::{AIR, STONE, WATER};

    let name = |id: u32| {
        let block = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
        block.string_id.trim_start_matches("minecraft:")
    };
    let keeps_water = |name: &str| {
        matches!(
            name,
            "kelp" | "seagrass" | "sea_pickle" | "small_dripleaf_block"
        ) || ["_coral", "_coral_fan", "_coral_wall_fan"]
            .iter()
            .any(|coral| name.ends_with(coral))
    };
    let cells = |section: i32| {
        let of_layer =
            move |y: i32| (0..256).map(move |i| ((i % 16) as u8, y as i16, (i / 16) as u8));
        (section * 16..section * 16 + 16).flat_map(of_layer)
    };

    // A section that lost all its water still saves an empty liquid layer,
    // which one that never had any does not: these bytes at the end.
    let mut probe = Chunk::new(0, 0);
    probe.set_block(0, 0, 0, *STONE);
    let one_layer = probe.encode_subchunk_disk(0).unwrap();
    probe.set_block_layers(0, 0, 0, *STONE, Some(*WATER));
    probe.set_block_layers(0, 0, 0, *STONE, None);
    let two_layers = probe.encode_subchunk_disk(0).unwrap();
    assert_eq!((one_layer[1], two_layers[1]), (1, 2));
    let empty_layer = two_layers[3..].strip_prefix(&one_layer[3..]).unwrap();

    let chunks = generate(|seed| {
        Arc::new(unastar::world::generator::bedrock::BedrockGenerator::new(
            seed,
        ))
    });
    let golden = golden("bedrock");
    assert_eq!(chunks.len(), golden.len());
    let (mut same, mut explained, mut open) = (0, 0, Vec::new());
    for (mut chunk, old) in chunks.into_iter().zip(golden) {
        let position = (chunk.x, chunk.z);
        // What #167 changed: cocoa on jungle trees, bee nests, creaking hearts.
        let mut holds: BTreeMap<&str, u32> = BTreeMap::new();
        for (x, y, z) in (-4..20).flat_map(cells) {
            let block = name(chunk.get_block(x, y, z));
            let trunk = block == "jungle_log" && name(chunk.get_block(x, y - 1, z)) != block;
            if trunk || matches!(block, "cocoa" | "bee_nest" | "creaking_heart") {
                *holds.entry(block).or_default() += 1;
            }
        }
        if saved(&chunk) == old {
            println!("{position:?}: as before; trunks and #167's blocks: {holds:?}");
            same += 1;
            continue;
        }
        let mut cleared: BTreeMap<&str, u32> = BTreeMap::new();
        for (x, y, z) in (-4..20).flat_map(cells) {
            let block = chunk.get_block(x, y, z);
            if chunk.get_block_layer(x, y, z, 1) == *WATER && keeps_water(name(block)) {
                chunk.set_block_layers(x, y, z, block, None);
                *cleared.entry(name(block)).or_default() += 1;
            }
        }
        let without_water = hash(&chunk, |section| {
            let mut record = chunk.encode_subchunk_disk(section).unwrap_or_default();
            let dry = cells(section).all(|(x, y, z)| chunk.get_block_layer(x, y, z, 1) == *AIR);
            if dry && record.get(1) == Some(&2) {
                assert!(record.ends_with(empty_layer));
                record.truncate(record.len() - empty_layer.len());
                record[1] = 1;
            }
            record
        });
        if without_water == old {
            println!("{position:?}: explained by the water under {cleared:?}");
            explained += 1;
        } else {
            let wet: Vec<_> = (-4..20)
                .flat_map(cells)
                .filter(|&(x, y, z)| chunk.get_block_layer(x, y, z, 1) != *AIR)
                .map(|(x, y, z)| (x, y, z, name(chunk.get_block(x, y, z))))
                .take(10)
                .collect();
            println!(
                "{position:?}: NOT explained; cleared {cleared:?}, still wet {wet:?}, \
                 trunks and #167's blocks {holds:?}"
            );
            open.push(position);
        }
    }
    println!(
        "{same} as before, {explained} explained, {} open",
        open.len()
    );
    assert!(open.is_empty(), "not explained by the water: {open:?}");
}
