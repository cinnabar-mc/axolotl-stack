//! The Bedrock-style Nether and End as players get them: whole chunks from the
//! pipeline, against BDS 1.26.51 at seed 12345 where it can be held to them.
#![cfg(feature = "bedrock-worldgen")]

use std::collections::{BTreeMap, BTreeSet};

use unastar::registry::BlockRegistry;
use unastar::registry::block::StateValue;
use unastar::world::generator::bedrock::for_dimension;
use unastar::world::generator::bedrock::generated::bb;
use unastar::world::generator::parity::DimensionFixture;
use unastar::world::generator::{ChunkPipeline, JavaDimension};
use unastar::world::{Chunk, ChunkPos};

const SEED: i64 = 12345;

fn pipeline(seed: i64, dimension: JavaDimension) -> ChunkPipeline {
    ChunkPipeline::new(for_dimension(seed, dimension))
}

/// Generated features keep large plans on the stack.
fn on_a_big_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

fn name(id: u32) -> &'static str {
    let block = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
    block.string_id.trim_start_matches("minecraft:")
}

/// Every block of a chunk with its place.
fn blocks(chunk: &Chunk) -> impl Iterator<Item = (usize, usize, usize, u32)> + '_ {
    let bounds = chunk.block_bounds();
    bounds.flat_map(move |y| {
        (0..256_usize).map(move |i| {
            let (x, z) = (i % 16, i / 16);
            let block = chunk.get_block(x as u8, y as i16, z as u8);
            (x, usize::try_from(y).unwrap(), z, block)
        })
    })
}

fn counts(chunks: &[Chunk]) -> BTreeMap<&'static str, u32> {
    let mut counts = BTreeMap::new();
    for (_, _, _, block) in chunks.iter().flat_map(blocks) {
        *counts.entry(name(block)).or_default() += 1;
    }
    counts
}

/// Whether `id` is the block and state of a fixture's palette entry.
fn is_entry(id: u32, entry: &str) -> bool {
    let (block, states) = entry.split_once('|').unwrap();
    let ours = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
    ours.string_id == block
        && states.split(',').filter(|s| !s.is_empty()).all(|state| {
            let (key, value) = state.split_once('=').unwrap();
            let (kind, value) = value.split_at(1);
            match ours.state_value(id, key) {
                Some(StateValue::Str(ours)) => kind == "s" && ours == value,
                Some(StateValue::Int(ours)) => value.parse() == Ok(ours),
                Some(StateValue::Byte(ours)) => value.parse() == Ok(ours),
                other => panic!("{block} has {key} {other:?}"),
            }
        })
}

/// The main island with its pillars and its rim, and an outer island before
/// anything grows on it, are BDS's in 100 chunks, but for the few blocks its
/// 32-bit arithmetic decides.
#[test]
fn the_end_is_that_of_bds() {
    on_a_big_stack(|| {
        let fixture = DimensionFixture::load("end").unwrap();
        let end = pipeline(fixture.seed, JavaDimension::End);
        let mut wrong = BTreeMap::new();
        for reference in &fixture.chunks {
            let chunk = if reference.area == "outer" {
                end.generator().generate_proto(reference.pos).chunk
            } else {
                let chunk = end.generate(reference.pos).unwrap();
                assert_eq!(chunk.biome_at(0, 0, 0), Some(9));
                chunk
            };
            assert_eq!(chunk.block_bounds(), 0..256);
            for (x, y, z, block) in blocks(&chunk) {
                let bds = fixture.entry(reference, x, y, z);
                if !is_entry(block, bds) {
                    let kind = (reference.area.as_str(), bds, name(block));
                    *wrong.entry(kind).or_insert(0) += 1;
                }
            }
        }
        println!("different from BDS (area, BDS, ours): {wrong:#?}");
        let total: u32 = wrong.values().sum();
        assert!(total <= 5, "{total} blocks differ: {wrong:#?}");
    });
}

/// Past the void the outer islands of any seed have chorus plants.
#[test]
fn chorus_grows_on_the_outer_islands() {
    on_a_big_stack(|| {
        let end = pipeline(7, JavaDimension::End);
        let mut plants = 0;
        for i in 0..160 {
            let chunk = end
                .generate(ChunkPos::new(66 + i % 16, i / 16 - 5))
                .unwrap();
            plants += blocks(&chunk)
                .filter(|(_, _, _, block)| name(*block).starts_with("chorus_"))
                .count();
        }
        println!("{plants} chorus blocks in 160 chunks");
        assert!(plants > 0);
        // The ring between the main island and the outer ones is empty.
        for (x, z) in [(20, 0), (-30, 30), (0, -40), (50, 10)] {
            let chunk = end.generate(ChunkPos::new(x, z)).unwrap();
            assert!(blocks(&chunk).all(|(_, _, _, block)| block == bb::AIR));
        }
    });
}

/// The whole Nether chunk against BDS: what is exact is held exact, the rest is
/// a ratchet to tighten when more of it is measured.
#[test]
fn the_nether_ratchets_against_bds() {
    on_a_big_stack(|| {
        let fixture = DimensionFixture::load("nether").unwrap();
        let nether = pipeline(fixture.seed, JavaDimension::Nether);
        let biomes: BTreeMap<_, _> = (fixture.biomes.iter())
            .map(|(pos, ids)| ((pos.x, pos.z), ids))
            .collect();
        let (mut cells, mut alike, mut open_alike) = (0_u32, 0_u32, 0_u32);
        let (mut floors, mut floors_alike) = (0_u32, 0_u32);
        let mut other_biomes = 0;
        let mut histogram: BTreeMap<(&str, &str), [i64; 2]> = BTreeMap::new();
        let is_open = |name: &str| name == "air" || name.contains("lava");
        for reference in &fixture.chunks {
            let chunk = nether.generate(reference.pos).unwrap();
            assert_eq!(chunk.block_bounds(), 0..128);
            let bds_biomes = biomes[&(reference.pos.x, reference.pos.z)];
            for (column, bds) in bds_biomes.iter().enumerate() {
                let ours = chunk.biome_at((column % 16) as u8, 64, (column / 16) as u8);
                other_biomes += u32::from(ours != Some(*bds));
            }
            for (x, y, z, block) in blocks(&chunk) {
                let (ours, bds) = (name(block), fixture.block(reference, x, y, z));
                cells += 1;
                alike += u32::from(ours == bds);
                open_alike += u32::from(is_open(ours) == is_open(bds));
                let area = reference.area.as_str();
                histogram.entry((area, bds)).or_default()[0] += 1;
                histogram.entry((area, ours)).or_default()[1] += 1;
                // The ground under the open, above the sea.
                let open = y > 32
                    && y < 122
                    && fixture.block(reference, x, y + 1, z) == "air"
                    && chunk.get_block(x as u8, y as i16 + 1, z as u8) == bb::AIR
                    && !is_open(bds)
                    && !is_open(ours);
                floors += u32::from(open);
                floors_alike += u32::from(open && ours == bds);
            }
        }
        for ((area, block), [bds, ours]) in &histogram {
            println!("{area:16} {block:22} BDS {bds:7} ours {ours:7}");
        }
        // As much of every ore as BDS has; a fifth more or less is chance for the
        // rarest, whose veins lie elsewhere here.
        for ore in [
            "quartz_ore",
            "nether_gold_ore",
            "magma",
            "blackstone",
            "ancient_debris",
        ] {
            let [bds, ours] = (histogram.iter())
                .filter(|((_, block), _)| *block == ore)
                .fold([0, 0], |[a, b], (_, [c, d])| [a + c, b + d]);
            assert!(
                (bds * 4..=bds * 6).contains(&(ours * 5)),
                "{ore}: BDS {bds}, ours {ours}"
            );
        }
        let share = |part: u32, all: u32| f64::from(part) / f64::from(all);
        let (alike, open) = (share(alike, cells), share(open_alike, cells));
        let floor = share(floors_alike, floors);
        println!("blocks alike {alike:.6}, open or not alike {open:.6}, floors alike {floor:.6}");
        // Terrain is exact; caves are as many as BDS's, but elsewhere.
        assert_eq!(other_biomes, 0, "columns of another biome");
        assert!(open >= 0.96, "open space {open:.6}");
        assert!(alike >= 0.85, "blocks {alike:.6}");
        assert!(floor >= 0.4, "floors {floor:.6}");
    });
}

#[test]
fn both_dimensions_are_the_same_in_every_order() {
    on_a_big_stack(|| {
        for (dimension, x, z) in [(JavaDimension::Nether, -5, 2), (JavaDimension::End, 1, 2)] {
            let forward = pipeline(SEED, dimension);
            // Room for no more than one chunk's neighbourhood: the rest is made twice.
            let backward = ChunkPipeline::with_capacity(for_dimension(SEED, dimension), 9);
            let positions: Vec<ChunkPos> = (0..9)
                .map(|i| ChunkPos::new(x + i % 3, z + i / 3))
                .collect();
            let chunk = |pipeline: &ChunkPipeline, pos| pipeline.generate(pos).unwrap();
            let first: Vec<Chunk> = positions.iter().map(|p| chunk(&forward, *p)).collect();
            let mut second: Vec<Chunk> = positions
                .iter()
                .rev()
                .map(|p| chunk(&backward, *p))
                .collect();
            second.reverse();
            for (a, b) in first.iter().zip(&second) {
                assert!(blocks(a).eq(blocks(b)), "{dimension:?} ({}, {})", a.x, a.z);
                assert_eq!(a.block_entities().len(), b.block_entities().len());
            }
        }
    });
}

/// Every Nether of another seed is closed by bedrock, has its lava sea below y
/// 32, and has places to stand on in it.
#[test]
fn a_nether_is_closed_and_has_ground_over_its_sea() {
    on_a_big_stack(|| {
        for seed in [1, -987_654_321, i64::MAX] {
            let nether = pipeline(seed, JavaDimension::Nether);
            let chunks: Vec<Chunk> = (0..16)
                .map(|i| {
                    nether
                        .generate(ChunkPos::new(i % 4 * 9, i / 4 * 9))
                        .unwrap()
                })
                .collect();
            let (mut lava, mut standing) = (0, 0);
            for chunk in &chunks {
                for (x, y, z, block) in blocks(chunk) {
                    if y == 0 || y == 127 {
                        assert_eq!(block, bb::BEDROCK, "({x}, {y}, {z})");
                    } else if (5..122).contains(&y) {
                        assert_ne!(block, bb::BEDROCK, "({x}, {y}, {z})");
                    }
                    lava += u32::from(y == 31 && block == bb::LAVA);
                    let above = |dy: i16| chunk.get_block(x as u8, y as i16 + dy, z as u8);
                    let ground = ["netherrack", "crimson_nylium", "warped_nylium", "soul_sand"];
                    standing += u32::from(
                        (32..100).contains(&y)
                            && ground.contains(&name(block))
                            && above(1) == bb::AIR
                            && above(2) == bb::AIR,
                    );
                }
            }
            println!("seed {seed}: {lava} sea blocks, {standing} places to stand");
            assert!(lava > 200 && standing > 200);
        }
    });
}

/// Every kind of block BDS has in its 100 chunks, terrain, ores and plants, is
/// in ours too.
#[test]
fn the_nether_has_the_blocks_bds_has() {
    on_a_big_stack(|| {
        let fixture = DimensionFixture::load("nether").unwrap();
        let nether = pipeline(fixture.seed, JavaDimension::Nether);
        let bds: BTreeSet<&str> = (fixture.palette.iter())
            .map(|entry| {
                entry
                    .split('|')
                    .next()
                    .unwrap()
                    .trim_start_matches("minecraft:")
            })
            .collect();
        let chunks: Vec<Chunk> = (fixture.chunks.iter())
            .map(|chunk| nether.generate(chunk.pos).unwrap())
            .collect();
        let ours = counts(&chunks);
        // One small fossil and a handful of fires and mushrooms say little.
        let rare = [
            "bone_block",
            "fire",
            "soul_fire",
            "crimson_fungus",
            "warped_fungus",
        ];
        let missing: Vec<_> = (bds.iter())
            .filter(|block| !ours.contains_key(*block) && !rare.contains(block))
            .collect();
        assert!(missing.is_empty(), "never generated: {missing:?}");
        // Structures of ours may cross these chunks, blocks of elsewhere may not.
        for block in [
            "stone",
            "dirt",
            "grass_block",
            "water",
            "deepslate",
            "end_stone",
        ] {
            assert!(!ours.contains_key(block), "{block} in the Nether");
        }
    });
}

/// The chunk of each of the first `regions` by `regions` placement cells of a
/// structure set where one of its structures may start.
fn candidates(set: &str, regions: i32, from: i32) -> Vec<ChunkPos> {
    use unastar_noise::structures::generated::STRUCTURE_SETS;
    let set = STRUCTURE_SETS.iter().find(|s| s.name == set).unwrap();
    let mut chunks = BTreeSet::new();
    for cx in from..from + regions * 27 {
        for cz in 0..regions * 27 {
            chunks.insert(set.placement.potential_chunk(SEED, cx, cz));
        }
    }
    chunks
        .into_iter()
        .map(|(x, z)| ChunkPos::new(x, z))
        .collect()
}

/// The 5 x 5 chunks around `pos`.
fn around(pipeline: &ChunkPipeline, pos: ChunkPos) -> Vec<Chunk> {
    (0..25)
        .map(|i| ChunkPos::new(pos.x + i % 5 - 2, pos.z + i / 5 - 2))
        .map(|pos| pipeline.generate(pos).unwrap())
        .collect()
}

fn loot(chunks: &[Chunk], table: &str) -> usize {
    let holds = |nbt: &[u8]| {
        nbt.windows(table.len())
            .any(|part| part == table.as_bytes())
    };
    (chunks.iter())
        .flat_map(|chunk| chunk.block_entities())
        .filter(|entity| holds(entity.network_nbt().0.as_ref()))
        .count()
}

/// Every cell of the grid has a fortress or a bastion, where its biome allows
/// one, and never both; bastions come from the templates BDS ships.
#[test]
fn fortresses_and_bastions_stand_in_the_nether() {
    on_a_big_stack(|| {
        let nether = pipeline(SEED, JavaDimension::Nether);
        let (mut fortresses, mut bastions) = (0, 0);
        let places = candidates("minecraft:nether_complexes", 3, 0);
        for &pos in &places {
            let chunks = around(&nether, pos);
            let blocks = counts(&chunks);
            let many = |name: &str| blocks.get(name).copied().unwrap_or(0) > 200;
            let fortress = many("nether_brick");
            let bastion = many("polished_blackstone_bricks") || many("blackstone_stairs");
            assert!(!(fortress && bastion), "both at ({}, {})", pos.x, pos.z);
            fortresses += usize::from(fortress);
            bastions += usize::from(bastion);
            if bastion {
                let chests = loot(&chunks, "chests/bastion_");
                println!(
                    "bastion at ({}, {}), {chests} chests with loot",
                    pos.x, pos.z
                );
            } else if fortress {
                println!("fortress at ({}, {})", pos.x, pos.z);
            }
        }
        println!(
            "{fortresses} fortresses, {bastions} bastions in {} cells",
            places.len()
        );
        assert!(fortresses > 0 && bastions > 0);
    });
}

#[test]
fn end_cities_stand_on_the_outer_islands() {
    on_a_big_stack(|| {
        let end = pipeline(SEED, JavaDimension::End);
        let city = candidates("minecraft:end_cities", 4, 70)
            .into_iter()
            .find_map(|pos| {
                let chunk = end.generate(pos).unwrap();
                let blocks = counts(&[chunk]);
                blocks.contains_key("purpur_block").then_some(pos)
            })
            .expect("no end city among all these places");
        let chunks = around(&end, city);
        let blocks = counts(&chunks);
        println!("end city at ({}, {}): {blocks:?}", city.x, city.z);
        for block in [
            "purpur_block",
            "purpur_pillar",
            "purpur_stairs",
            "end_bricks",
        ] {
            assert!(blocks.contains_key(block), "a city without {block}");
        }
    });
}
