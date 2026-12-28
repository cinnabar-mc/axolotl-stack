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
use unastar_packs::nbt::Tag;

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
        let fixture = DimensionFixture::load(SEED, "end").unwrap();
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

/// Of a seed below 0 or over 32 bits the low half counts: the terrain of the main
/// island is BDS's at both.
#[test]
fn seeds_count_by_their_low_half_as_on_bds() {
    for seed in [-7, 8_589_934_597] {
        let fixture = DimensionFixture::load(seed, "end").unwrap();
        let end = for_dimension(fixture.seed, JavaDimension::End);
        assert_eq!(fixture.chunks.len(), 6);
        let (mut stone, mut wrong) = (0, 0);
        for reference in &fixture.chunks {
            let chunk = end.generate_proto(reference.pos).chunk;
            for (x, y, z, block) in blocks(&chunk) {
                // BDS saves a chunk once it changed: its top layer was set to glass.
                if y == 255 {
                    continue;
                }
                let bds = fixture.entry(reference, x, y, z);
                stone += u32::from(block == bb::END_STONE);
                wrong += u32::from(!is_entry(block, bds));
            }
        }
        assert!(stone > 20_000 && wrong <= 1, "{seed}: {wrong} of {stone}");
    }
}

/// Past the void: 64 chunks full of chorus and 64 with small islands only.
#[test]
fn chorus_and_small_islands_are_those_of_bds() {
    on_a_big_stack(|| {
        let fixture = DimensionFixture::load(SEED, "end_outer").unwrap();
        let end = pipeline(fixture.seed, JavaDimension::End);
        let mut wrong = BTreeMap::new();
        for reference in &fixture.chunks {
            let chunk = end.generate(reference.pos).unwrap();
            for (x, y, z, block) in blocks(&chunk) {
                let bds = fixture.entry(reference, x, y, z);
                if !is_entry(block, bds) {
                    *wrong.entry((bds, name(block))).or_insert(0) += 1;
                }
            }
        }
        let total: u32 = wrong.values().sum();
        assert!(total <= 1, "{total} blocks differ (BDS, ours): {wrong:#?}");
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
        let fixture = DimensionFixture::load(SEED, "nether").unwrap();
        let nether = pipeline(fixture.seed, JavaDimension::Nether);
        let biomes: BTreeMap<_, _> = (fixture.biomes.iter())
            .map(|(pos, ids)| ((pos.x, pos.z), ids))
            .collect();
        let (mut cells, mut alike, mut open_alike) = (0_u32, 0_u32, 0_u32);
        let (mut floors, mut floors_alike) = (0_u32, 0_u32);
        let (mut stems, mut stems_alike) = (0_u32, 0_u32);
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
                let stem = bds.ends_with("_stem");
                stems += u32::from(stem);
                stems_alike += u32::from(stem && ours == bds);
                floors += u32::from(open);
                floors_alike += u32::from(open && ours == bds);
            }
        }
        for ((area, block), [bds, ours]) in &histogram {
            println!("{area:16} {block:22} BDS {bds:7} ours {ours:7}");
        }
        // As much of every ore and of nylium as BDS has; a fifth more or less is chance for the
        // rarest, whose veins lie elsewhere here.
        for ore in [
            "quartz_ore",
            "nether_gold_ore",
            "magma",
            "blackstone",
            "ancient_debris",
            "crimson_nylium",
            "warped_nylium",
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
        // The huge fungi stand where BDS's do, unless a cave has moved their floor;
        // stems fill about one block in a hundred, so chance would give almost none.
        let stem = share(stems_alike, stems);
        println!("stems alike {stem:.6} of {stems}");
        assert!(stem >= 0.6, "stems {stem:.6}");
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

/// The bedrock below and above 228 chunks BDS saved at three seeds, block by block.
#[test]
fn the_nethers_bedrock_is_that_of_bds() {
    use unastar::world::generator::parity::DimensionFixture;
    on_a_big_stack(|| {
        for seed in [12345, 1, 0] {
            let fixture = DimensionFixture::load(seed, "nether").unwrap();
            let nether = for_dimension(seed, JavaDimension::Nether);
            for chunk in &fixture.chunks {
                let proto = nether.generate_proto(chunk.pos);
                for i in 0..256 * fixture.height {
                    let (y, z, x) = (i >> 8, i >> 4 & 15, i & 15);
                    let ours = proto.chunk.get_block(x as u8, y as i16, z as u8) == bb::BEDROCK;
                    let bds = fixture.block(chunk, x, y, z) == "bedrock";
                    assert_eq!(ours, bds, "{x} {y} {z} in {:?} of seed {seed}", chunk.pos);
                }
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
        let fixture = DimensionFixture::load(SEED, "nether").unwrap();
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

/// The chunks BDS's `/locate` names for `structure` within 1,000 blocks.
fn located(structure: &str) -> Vec<ChunkPos> {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/bds_1_26_51_seed_12345_structures.json"
    ))
    .unwrap();
    let found = fixture[structure]["found"].as_array().unwrap();
    (found.iter())
        .map(|place| [0, 1].map(|axis| place[axis].as_i64().unwrap() as i32))
        .filter(|place| place.iter().all(|at| at.abs() <= 1_000))
        .map(|[x, z]| ChunkPos::new(x >> 4, z >> 4))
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

/// Whether one of `chunks` says that a piece of `structure` reaches into it.
fn know(chunks: &[Chunk], structure: &str) -> bool {
    let known = chunks.iter().filter_map(|chunk| chunk.known_structures());
    let mut names = known
        .flatten()
        .map(|known| known.name.strip_prefix("minecraft:"));
    names.any(|name| name == Some(structure))
}

/// Where BDS has a fortress we have one, and where it has a bastion a bastion.
#[test]
fn fortresses_and_bastions_stand_where_bds_has_them() {
    on_a_big_stack(|| {
        let nether = pipeline(SEED, JavaDimension::Nether);
        for (structure, block) in [
            ("fortress", "nether_brick"),
            ("bastion_remnant", "polished_blackstone_bricks"),
        ] {
            let places = located(structure);
            assert!(places.len() >= 5);
            for pos in places {
                let chunks = around(&nether, pos);
                let there = counts(&chunks).get(block).copied().unwrap_or(0);
                let chests = loot(&chunks, "chests/");
                let (x, z) = (pos.x, pos.z);
                println!("{structure} at ({x}, {z}): {there} {block}, {chests} chests");
                assert!(there > 100, "no {structure} at ({x}, {z})");
                assert!(know(&chunks, structure), "({x}, {z}) has no name");
            }
        }
    });
}

#[test]
fn end_cities_stand_on_the_outer_islands() {
    on_a_big_stack(|| {
        let end = pipeline(SEED, JavaDimension::End);
        // (680, -936), the nearest one BDS names.
        let city = located("end_city")
            .into_iter()
            .find(|pos| (pos.x, pos.z) == (42, -59))
            .unwrap();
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
        assert!(know(&chunks, "end_city"));
    });
}

/// Blocks of a building that are alike, and those of either side that are not.
fn compare_building(
    pipeline: &ChunkPipeline,
    fixture: &str,
    belongs: impl Fn(&str) -> bool,
) -> (u32, u32) {
    let fixture = DimensionFixture::load(SEED, fixture).unwrap();
    let (mut alike, mut other) = (0, BTreeMap::new());
    for reference in &fixture.chunks {
        let chunk = pipeline.generate(reference.pos).unwrap();
        for (x, y, z, block) in blocks(&chunk) {
            let bds = fixture.block(reference, x, y, z);
            let ours = name(block);
            if !belongs(bds) && !belongs(ours) {
                continue;
            }
            if is_entry(block, fixture.entry(reference, x, y, z)) {
                alike += 1;
            } else {
                *other.entry((bds, ours)).or_insert(0) += 1;
            }
        }
    }
    let total: u32 = other.values().sum();
    let mut other: Vec<_> = other.into_iter().collect();
    other.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    other.truncate(12);
    println!("{alike} blocks alike, {total} not (BDS, ours): {other:?}");
    (alike, total)
}

#[test]
fn an_end_city_with_its_ship_is_that_of_bds() {
    on_a_big_stack(|| {
        let end = pipeline(SEED, JavaDimension::End);
        let (alike, other) = compare_building(&end, "end_city", |name| {
            !["air", "end_stone"].contains(&name) && !name.starts_with("chorus_")
        });
        assert!(alike > 12_000 && other == 0, "{alike} alike, {other} not");
    });
}

/// The elytra hangs where BDS has it, in the same actor, and shulkers guard the city.
#[test]
fn a_city_has_its_shulkers_and_the_elytra() {
    on_a_big_stack(|| {
        let fixture = DimensionFixture::load(SEED, "end_city").unwrap();
        let end = pipeline(SEED, JavaDimension::End);
        let (mut shulkers, mut frames) = (0, Vec::new());
        for reference in &fixture.chunks {
            let mut chunk = end.generate(reference.pos).unwrap();
            for guest in chunk.take_inhabitants() {
                assert_eq!(guest.identifier, "minecraft:shulker");
                let at = guest.feet.floor().as_ivec3();
                assert_eq!((at.x >> 4, at.z >> 4), (chunk.x, chunk.z));
                shulkers += 1;
            }
            for entity in chunk.block_entities() {
                let bytes = entity.network_nbt().0.as_ref().to_vec();
                let nbt = unastar_packs::nbt::read_compound(
                    "frame",
                    &bytes,
                    unastar_packs::nbt::Encoding::NetworkLittleEndian,
                )
                .unwrap();
                if nbt.get("id").and_then(Tag::as_str) == Some("ItemFrame") {
                    let item = nbt.get("Item").unwrap();
                    assert_eq!(
                        item.get("Name").and_then(Tag::as_str),
                        Some("minecraft:elytra")
                    );
                    assert_eq!(item.get("Count").and_then(Tag::as_int), Some(1));
                    assert_eq!(nbt.get("ItemDropChance"), Some(&Tag::Float(1.0)));
                    frames.push(entity.position());
                }
            }
        }
        println!("{shulkers} shulkers");
        assert_eq!(frames, [[1063, 149, 1394]]);
        assert!(shulkers >= 10, "{shulkers} shulkers");
    });
}

/// Bastions come with the mobs of BDS's templates, each with its spawn event.
#[test]
fn bastions_have_the_mobs_of_the_packs_templates() {
    on_a_big_stack(|| {
        let nether = pipeline(SEED, JavaDimension::Nether);
        let mut mobs = BTreeMap::new();
        for kind in ["housing", "hoglin_stable", "treasure", "bridge"] {
            let fixture = DimensionFixture::load(SEED, &format!("bastion_{kind}")).unwrap();
            let mut here = 0;
            for reference in &fixture.chunks {
                for guest in nether.generate(reference.pos).unwrap().take_inhabitants() {
                    *mobs.entry((guest.identifier, guest.event)).or_insert(0) += 1;
                    here += 1;
                }
            }
            assert!(here > 0, "nobody lives in the {kind} bastion");
        }
        println!("{mobs:?}");
        for mob in [
            ("minecraft:piglin", Some("spawn_adult_melee_no_hunting")),
            ("minecraft:piglin", Some("spawn_adult_ranged_no_hunting")),
            ("minecraft:piglin_brute", None),
            ("minecraft:hoglin", Some("spawn_adult_unhuntable")),
        ] {
            assert!(mobs.contains_key(&mob), "no {mob:?} in {mobs:?}");
        }
        assert_eq!(mobs.len(), 4, "{mobs:?}");
    });
}

/// How long a chunk of the End's highlands takes: run it with `--ignored
/// --nocapture`, optimised.
#[test]
#[ignore = "a measurement"]
fn how_long_the_highlands_take() {
    on_a_big_stack(|| {
        for (what, x, z) in [("highlands", 66, 0), ("main island", -4, -4)] {
            let end = pipeline(SEED, JavaDimension::End);
            let start = std::time::Instant::now();
            for i in 0..256 {
                end.generate(ChunkPos::new(x + i % 16, z + i / 16)).unwrap();
            }
            let each = start.elapsed().as_secs_f64() * 1000.0 / 256.0;
            println!("{what}: {each:.2} ms a chunk");
        }
    });
}

/// Place and loot seed of every chest BDS saved in one end city and in two
/// fortresses, the second of which no other fixture has.
#[test]
fn chests_have_the_places_and_loot_seeds_of_bds() {
    let cities = [
        (966, 158, 1398, 1047555895),
        (994, 158, 1402, 1203514136),
        (996, 158, 1400, 749913441),
        (1029, 122, 1437, 1210375038),
        (1031, 114, 1391, 2127685628),
        (1033, 114, 1393, 1315772980),
        (1063, 148, 1393, 1479726610),
        (1063, 148, 1395, 1458810528),
    ];
    let fortresses = [
        (229, 53, -339, 1949654740),
        (277, 75, -284, 1306746903),
        (337, 83, -282, 1050284336),
        (121, 53, 857, 872519231),
        (121, 53, 864, 1583887921),
        (153, 53, 862, 564484084),
        (158, 60, 909, 904673126),
        (160, 60, 897, 2017617055),
        (171, 53, 852, 1239397708),
        (171, 53, 859, 1887566367),
        (180, 60, 909, 2134778457),
    ];
    on_a_big_stack(move || {
        let mut wrong = Vec::new();
        for (dimension, chests) in [
            (JavaDimension::End, &cities[..]),
            (JavaDimension::Nether, &fortresses[..]),
        ] {
            let pipeline = pipeline(SEED, dimension);
            for &(x, y, z, seed) in chests {
                let chunk = pipeline.generate(ChunkPos::new(x >> 4, z >> 4)).unwrap();
                let ours = (chunk.block_entities().iter())
                    .find(|entity| entity.position() == [x, y, z])
                    .and_then(|entity| {
                        let nbt = unastar_packs::nbt::read_compound(
                            "chest",
                            entity.network_nbt().0.as_ref(),
                            unastar_packs::nbt::Encoding::NetworkLittleEndian,
                        );
                        nbt.unwrap().get("LootTableSeed").cloned()
                    });
                let ours = match ours {
                    Some(Tag::Int(seed)) => Some(i64::from(seed)),
                    Some(Tag::Long(seed)) => Some(seed),
                    _ => None,
                };
                if ours != Some(seed) {
                    wrong.push(((x, y, z), seed, ours));
                }
            }
        }
        assert!(wrong.is_empty(), "chest, BDS's seed, ours: {wrong:?}");
    });
}

#[test]
fn a_fortress_and_the_bastions_ratchet_against_bds() {
    on_a_big_stack(|| {
        let nether = pipeline(SEED, JavaDimension::Nether);
        let brick = |name: &str| name.starts_with("nether_brick") || name == "mob_spawner";
        print!("fortress: ");
        let (alike, other) = compare_building(&nether, "fortress", brick);
        assert!(
            alike > 70_000 && other < alike / 50,
            "{alike} alike, {other} not"
        );
        // Their start is BDS's, the pieces joined to it are not: the limits hold what is
        // alike. Since the pieces with mobs have BDS's size they join otherwise.
        let mut worse = Vec::new();
        for (kind, least, most) in [
            ("housing", 6_799, 12_098),
            ("hoglin_stable", 7_818, 10_502),
            ("treasure", 24_830, 30_424),
            ("bridge", 13_543, 9_329),
        ] {
            print!("{kind}: ");
            let (alike, other) = compare_building(&nether, &format!("bastion_{kind}"), |name| {
                name.contains("polished_blackstone") || ["chest", "gold_block"].contains(&name)
            });
            if alike < least || other > most {
                worse.push((kind, alike, other));
            }
        }
        assert!(worse.is_empty(), "alike and not: {worse:?}");
    });
}
