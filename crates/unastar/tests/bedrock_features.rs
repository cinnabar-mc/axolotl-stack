//! Runs every feature and every overworld feature rule BDS ships, by
//! identifier, on authored terrain with fixed seeds.
//!
//! The terrain offers what the definitions ask for (soil, sand, snow, water,
//! caves, trunks, ores' host rock), so a feature that never places anything
//! here is one we read wrongly. What a placement should look like is only
//! asserted where the shipped data or a BDS measurement says so.
#![cfg(feature = "bedrock-worldgen")]

use std::collections::BTreeMap;

use unastar::registry::BlockRegistry;
use unastar::registry::block::StateValue;
use unastar::world::ChunkPos;
use unastar::world::block_entity::BlockEntity;
use unastar::world::chunk::{BlockStateSpace, MIN_Y};
use unastar::world::generator::bedrock::adapter::RegionWorld;
use unastar::world::generator::bedrock::generated::{self, bb, props};
use unastar::world::generator::bedrock::rng::BedrockRandom;
use unastar::world::generator::bedrock::world::{BlockPos, BlockWorld, Ctx, NoiseSource};
use unastar::world::generator::proto::DenseBlocks;
use unastar::world::generator::region::SLOT_OFFSETS;
use unastar::world::generator::{DecorationRegion, ProtoChunk, QuartBiomes};

/// Placements tried per feature: chance gates go down to 1 in 80, and only
/// some of the tried positions suit a feature.
const FEATURE_ATTEMPTS: u32 = 20_000;
/// Chunks tried per rule: chance gates go down to 1 in 512.
const RULE_ATTEMPTS: u32 = 16_384;
/// Terrain is authored up to here; above is air.
const TERRAIN_TOP: i32 = 208;

/// Changed cells of one run: position to the block placed there.
type Changes = BTreeMap<(i32, i32, i32), u32>;

fn block(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .unwrap_or_else(|| panic!("no block {name}"))
}

fn name(id: u32) -> &'static str {
    BlockRegistry::vanilla()
        .get_by_runtime_id(id)
        .map_or("?", |entry| entry.string_id.as_str())
}

fn direction(id: u32) -> i32 {
    let entry = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
    match entry.state_value(id, "direction") {
        Some(StateValue::Int(value)) => value,
        other => panic!("{} has direction {other:?}", entry.string_id),
    }
}

fn biome(identifier: &str) -> u16 {
    generated::BIOMES
        .iter()
        .find(|b| b.identifier == identifier)
        .unwrap_or_else(|| panic!("no biome {identifier}"))
        .id
}

/// The same 3x3 chunks everywhere: a function from position to block.
struct Terrain {
    name: &'static str,
    biome: u16,
    /// In [`SLOT_OFFSETS`] order around chunk (0, 0).
    protos: Vec<ProtoChunk>,
    /// Per column of the centre chunk, the heights next to a change of block.
    levels: Vec<Vec<i32>>,
}

impl Terrain {
    fn new(name: &'static str, biome_name: &str, block_at: impl Fn(i32, i32, i32) -> u32) -> Self {
        let biome = biome(biome_name);
        let protos: Vec<ProtoChunk> = SLOT_OFFSETS
            .iter()
            .map(|&(cx, cz)| {
                let mut blocks = DenseBlocks::filled(bb::AIR, BlockStateSpace::Bedrock);
                for y in MIN_Y..TERRAIN_TOP {
                    for z in 0..16u8 {
                        for x in 0..16u8 {
                            let id = block_at(cx * 16 + i32::from(x), y, cz * 16 + i32::from(z));
                            blocks.set_block(x, y as i16, z, id);
                        }
                    }
                }
                let pos = ChunkPos::new(cx, cz);
                ProtoChunk {
                    pos,
                    chunk: blocks.to_chunk(pos),
                    biomes: QuartBiomes::filled(biome),
                }
            })
            .collect();
        let levels = (0..256)
            .map(|i| {
                let (x, z) = (i % 16, i / 16);
                let mut levels: Vec<i32> = (MIN_Y + 1..=TERRAIN_TOP)
                    .filter(|&y| block_at_or_air(&block_at, x, y, z) != block_at(x, y - 1, z))
                    .flat_map(|y| [y - 1, y, y + 1])
                    // Inside the rock, for ores.
                    .chain([-32, 32])
                    .collect();
                levels.sort_unstable();
                levels.dedup();
                levels
            })
            .collect();
        Self {
            name,
            biome,
            protos,
            levels,
        }
    }

    fn get(&self, x: i32, y: i32, z: i32) -> u32 {
        let slot = ((z >> 4) + 1) * 3 + (x >> 4) + 1;
        self.protos[slot as usize]
            .chunk
            .get_block((x & 15) as u8, y as i16, (z & 15) as u8)
    }

    /// Run `place` on a fresh copy in `biome`: the cells it changed, or `None`
    /// when it placed nothing.
    fn run(
        &self,
        biome: u16,
        place: impl FnOnce(&mut InBiome<'_, RegionWorld<'_, DecorationRegion<'_>>>) -> Option<BlockPos>,
    ) -> Option<Changes> {
        let mut region = DecorationRegion::new(
            0,
            ChunkPos::new(0, 0),
            std::array::from_fn(|i| &self.protos[i]),
            &props::STATE_CLASSES,
        );
        {
            let mut world = RegionWorld::new(&mut region);
            place(&mut InBiome {
                world: &mut world,
                biome,
            })?;
        }
        let writes = region.into_writes();
        let mut changes = Changes::new();
        for (cx, cz) in SLOT_OFFSETS {
            for write in writes.for_offset(cx, cz) {
                let at = (
                    cx * 16 + i32::from(write.x),
                    i32::from(write.y),
                    cz * 16 + i32::from(write.z),
                );
                changes.insert(at, write.block);
            }
        }
        changes.retain(|&(x, y, z), id| self.get(x, y, z) != *id);
        (!changes.is_empty()).then_some(changes)
    }

    /// Place one feature at `pos` with its own random.
    fn feature(&self, feature: &str, pos: BlockPos, seed: u32) -> Option<Changes> {
        self.run(self.biome, |world| {
            let mut rng = BedrockRandom::new(seed);
            let mut ctx = Ctx {
                world,
                rng: &mut rng,
                noise: &Level(0.5),
                seed: i64::from(seed),
            };
            generated::place_feature(feature, &mut ctx, pos).expect("a compiled feature")
        })
    }
}

fn block_at_or_air(block_at: &impl Fn(i32, i32, i32) -> u32, x: i32, y: i32, z: i32) -> u32 {
    if y < TERRAIN_TOP {
        block_at(x, y, z)
    } else {
        bb::AIR
    }
}

/// The world as if one biome covered it.
struct InBiome<'a, W> {
    world: &'a mut W,
    biome: u16,
}

impl<W: BlockWorld> BlockWorld for InBiome<'_, W> {
    fn min_y(&self) -> i32 {
        self.world.min_y()
    }
    fn max_y(&self) -> i32 {
        self.world.max_y()
    }
    fn get(&self, pos: BlockPos) -> u32 {
        self.world.get(pos)
    }
    fn get_layer(&self, pos: BlockPos, layer: u8) -> u32 {
        self.world.get_layer(pos, layer)
    }
    fn set(&mut self, pos: BlockPos, id: u32) -> bool {
        self.world.set(pos, id)
    }
    fn set_layers(&mut self, pos: BlockPos, primary: u32, secondary: Option<u32>) -> bool {
        self.world.set_layers(pos, primary, secondary)
    }
    fn set_block_entity(&mut self, entity: BlockEntity) -> bool {
        self.world.set_block_entity(entity)
    }
    fn biome(&self, _: BlockPos) -> u16 {
        self.biome
    }
    fn heightmap(&mut self, x: i32, z: i32) -> i32 {
        self.world.heightmap(x, z)
    }
    fn above_top_solid(&mut self, x: i32, z: i32) -> i32 {
        self.world.above_top_solid(x, z)
    }
}

/// `query.noise` with one value everywhere.
struct Level(f32);

impl NoiseSource for Level {
    fn noise(&self, _: f32, _: f32) -> f32 {
        self.0
    }
}

/// Bedrock, deepslate and stone.
fn rock(y: i32) -> u32 {
    match y {
        MIN_Y => bb::BEDROCK,
        ..0 => bb::DEEPSLATE,
        _ => bb::STONE,
    }
}

/// Grass on dirt on rock, the surface at y 63.
fn soil(y: i32) -> u32 {
    match y {
        ..60 => rock(y),
        60..63 => bb::DIRT,
        63 => bb::GRASS_BLOCK,
        _ => bb::AIR,
    }
}

fn meadow() -> Terrain {
    Terrain::new("meadow", "minecraft:plains", |_, y, _| soil(y))
}

/// Trunks every fourth block under one closed layer of leaves.
fn forest(name: &'static str, log: &str, leaves: &str) -> Terrain {
    let (log, leaves) = (block(log), block(leaves));
    Terrain::new(name, "minecraft:plains", move |x, y, z| match y {
        64..=69 if x & 3 == 0 && z & 3 == 0 => log,
        // A log pile, for what sits inside a trunk.
        64..=69 if (9..14).contains(&(x & 15)) && (9..14).contains(&(z & 15)) => log,
        70 => leaves,
        _ => soil(y),
    })
}

fn terrains() -> Vec<Terrain> {
    let netherrack = block("minecraft:netherrack");
    vec![
        meadow(),
        Terrain::new("desert", "minecraft:desert", |_, y, _| match y {
            60..=63 => bb::SAND,
            _ => soil(y),
        }),
        Terrain::new(
            "snowy mountain",
            "minecraft:ice_plains",
            |_, y, _| match y {
                ..196 => rock(y),
                196..199 => bb::DIRT,
                199 => bb::SNOW_BLOCK,
                _ => bb::AIR,
            },
        ),
        // Strips of shallow water between grass and mud.
        Terrain::new("shore", "minecraft:swampland", |x, y, z| match y {
            63 if x & 3 == 0 => bb::WATER,
            63 if z & 8 == 0 => bb::MUD,
            _ => soil(y),
        }),
        // Dirt and sand under 23 blocks of water, with pillars of coral.
        Terrain::new("ocean", "minecraft:warm_ocean", |x, y, z| match y {
            40..44 if x & 7 == 4 && z & 7 == 4 => bb::TUBE_CORAL_BLOCK,
            36..40 if x & 15 < 8 => bb::DIRT,
            36..40 => bb::SAND,
            40..63 => bb::WATER,
            ..36 => rock(y),
            _ => bb::AIR,
        }),
        // Rooms between rock walls: a flooded, a dry sulfur and a dry rock floor.
        Terrain::new("cave", "minecraft:lush_caves", |x, y, z| {
            let room = x & 15 < 12;
            match (y, z & 15) {
                (15..20, 0..10) => bb::SULFUR,
                (20..23, 0..4) if room => bb::WATER,
                (20..40, _) if room => bb::AIR,
                _ => soil(y),
            }
        }),
        Terrain::new("nether", "minecraft:hell", move |_, y, _| match y {
            MIN_Y => bb::BEDROCK,
            ..64 => netherrack,
            _ => bb::AIR,
        }),
        forest("oak forest", "minecraft:oak_log", "minecraft:oak_leaves"),
        forest("jungle", "minecraft:jungle_log", "minecraft:jungle_leaves"),
        forest(
            "pale garden",
            "minecraft:pale_oak_log",
            "minecraft:pale_oak_leaves",
        ),
    ]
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

/// Where attempt `n` places a feature in `terrain`: a trunk, the block east of
/// one, or any column of the centre chunk, next to a change of block.
fn position(terrain: &Terrain, n: u32) -> BlockPos {
    let mut rng = BedrockRandom::new(n);
    let (x, z) = (rng.next_int(16), rng.next_int(16));
    let (x, z) = match n % 4 {
        0 => (x & !3, z & !3),
        1 => (x & !3 | 1, z & !3),
        _ => (x, z),
    };
    let levels = &terrain.levels[(z * 16 + x) as usize];
    BlockPos::new(x, levels[(n / 4) as usize % levels.len()], z)
}

/// Two shipped features have zero iterations and so place nothing in BDS either.
const NEVER_PLACE: [&str; 2] = [
    "minecraft:noop_undecorated_jungle_tree_feature",
    "minecraft:scatter_tall_grass_around_tree_feature",
];

#[test]
fn every_shipped_feature_places_blocks() {
    on_a_big_stack(|| {
        let terrains = terrains();
        let mut wrong = Vec::new();
        for feature in generated::FEATURES {
            let placement = (0..FEATURE_ATTEMPTS).find_map(|n| {
                terrains.iter().find_map(|terrain| {
                    let pos = position(terrain, n);
                    let changes = terrain.feature(feature, pos, n)?;
                    Some((terrain, pos, n, changes))
                })
            });
            if placement.is_some() == NEVER_PLACE.contains(&feature) {
                wrong.push(feature);
            }
            if let Some((terrain, pos, seed, changes)) = placement {
                println!(
                    "{feature}: {} blocks in the {} at {pos:?}, seed {seed}",
                    changes.len(),
                    terrain.name
                );
                assert_eq!(
                    terrain.feature(feature, pos, seed),
                    Some(changes),
                    "{feature} is not a function of its seed"
                );
            }
        }
        assert!(
            wrong.is_empty(),
            "placed nothing, or placed although their data says never: {wrong:#?}"
        );
    });
}

#[test]
fn every_overworld_rule_places_its_feature_in_its_biomes() {
    on_a_big_stack(|| {
        let terrains = terrains();
        let mut wrong = Vec::new();
        for rule in &generated::RULES {
            let biomes: Vec<u16> = (0..256u16)
                .filter(|&id| rule.biomes[usize::from(id) / 64] >> (id % 64) & 1 == 1)
                .collect();
            let run = |terrain: &Terrain, biome: u16, n: u32| {
                // Several rules scale or gate their iterations by the noise.
                let noise = Level([0.5, -0.9, 0.9, 0.0, -0.4][n as usize % 5]);
                terrain.run(biome, |world| {
                    generated::run_rule(
                        rule.identifier,
                        world,
                        &noise,
                        i64::from(n),
                        BlockPos::new(0, 0, 0),
                        n,
                    )
                    .expect("a compiled rule")
                })
            };
            let placed = (0..RULE_ATTEMPTS).find_map(|n| {
                let biome = biomes[n as usize % biomes.len()];
                terrains
                    .iter()
                    .find_map(|t| Some((t, biome, n, run(t, biome, n)?)))
            });
            let Some((terrain, biome, n, changes)) = placed else {
                wrong.push(rule.identifier);
                continue;
            };
            println!(
                "{}: {} blocks in the {}, chunk seed {n}",
                rule.identifier,
                changes.len(),
                terrain.name
            );
            assert_eq!(run(terrain, biome, n), Some(changes), "{}", rule.identifier);
            // The same chunk in a biome outside the rule's filter stays as it was.
            if let Some(other) = (0..256u16).find(|id| !biomes.contains(id)) {
                assert_eq!(run(terrain, other, n), None, "{}", rule.identifier);
            }
        }
        assert!(wrong.is_empty(), "rules that placed nothing: {wrong:#?}");
    });
}

/// Trees grown on the meadow at (8, 64, 8), one per seed.
fn trees(feature: &'static str, seeds: u32) -> impl Iterator<Item = Changes> {
    let meadow = meadow();
    (0..seeds).filter_map(move |seed| meadow.feature(feature, BlockPos::new(8, 64, 8), seed))
}

fn cells<'a>(
    tree: &'a Changes,
    block: &'a str,
) -> impl Iterator<Item = ((i32, i32, i32), u32)> + 'a {
    tree.iter()
        .filter(move |(_, id)| name(**id) == block)
        .map(|(at, id)| (*at, *id))
}

/// Jungle trees carry cocoa 5 and 4 blocks below the top of their trunk
/// (`scatter_jungle_tree_lower/upper_cocoa_feature`), and a pod faces its log:
/// `direction` 0 with the log to the south, 1 west, 2 north, 3 east, as in the
/// BDS capture `bds-placements-crops.json`. The BDS seed-12345 fixture has
/// three pods in two jungle-edge chunks.
#[test]
fn jungle_trees_carry_cocoa_that_faces_the_trunk() {
    on_a_big_stack(|| {
        let mut directions = [0; 4];
        for tree in trees("minecraft:jungle_tree_with_cocoa_feature", 600) {
            let trunk = cells(&tree, "minecraft:jungle_log").count() as i32;
            for ((x, y, z), pod) in cells(&tree, "minecraft:cocoa") {
                let side = direction(pod);
                let (dx, dz) = [(0, 1), (-1, 0), (0, -1), (1, 0)][side as usize];
                assert_eq!((x + dx, z + dz), (8, 8), "a pod faces away from the trunk");
                assert!(
                    [64 + trunk - 5, 64 + trunk - 4].contains(&y),
                    "pod at y {y} on a trunk of {trunk} logs"
                );
                directions[side as usize] += 1;
            }
        }
        println!("pods by direction (south, west, north, east of them the log): {directions:?}");
        // The grid never reaches the west side of the trunk (docs/quirks/bds.md).
        assert!(directions[..3].iter().all(|&n| n > 0), "{directions:?}");
        assert_eq!(directions[3], 0, "{directions:?}");
    });
}

/// `beehive_feature` asks for leaves above, a log on one side and air to the
/// south, where the nest opens.
#[test]
fn bee_nests_hang_under_the_leaves_and_open_south() {
    on_a_big_stack(|| {
        for feature in [
            "minecraft:oak_tree_with_beehive_feature",
            "minecraft:birch_tree_with_beehive_feature",
            "minecraft:super_birch_tree_with_beehive_feature",
        ] {
            let mut nests = 0;
            for tree in trees(feature, 64) {
                let at = |x, y, z| tree.get(&(x, y, z)).map_or("minecraft:air", |id| name(*id));
                for ((x, y, z), nest) in cells(&tree, "minecraft:bee_nest") {
                    nests += 1;
                    assert_eq!(direction(nest), 0);
                    assert!(at(x, y + 1, z).ends_with("_leaves"), "{}", at(x, y + 1, z));
                    assert_eq!(at(x, y, z + 1), "minecraft:air");
                    let sides = [at(x - 1, y, z), at(x + 1, y, z), at(x, y, z - 1)];
                    assert!(sides.iter().any(|b| b.ends_with("_log")), "{sides:?}");
                }
            }
            assert!(nests > 0, "{feature} never got a nest");
        }
    });
}

/// `creaking_heart_feature` lists pale oak logs on all six sides.
#[test]
fn creaking_hearts_are_enclosed_by_logs() {
    on_a_big_stack(|| {
        let mut hearts = 0;
        for tree in trees(
            "minecraft:pale_oak_tree_with_decorations_and_creaking_heart_feature",
            256,
        ) {
            for ((x, y, z), _) in cells(&tree, "minecraft:creaking_heart") {
                hearts += 1;
                for (dx, dy, dz) in [
                    (1, 0, 0),
                    (-1, 0, 0),
                    (0, 1, 0),
                    (0, -1, 0),
                    (0, 0, 1),
                    (0, 0, -1),
                ] {
                    let beside = tree.get(&(x + dx, y + dy, z + dz)).copied();
                    assert_eq!(beside.map(name), Some("minecraft:pale_oak_log"));
                }
            }
        }
        println!("creaking hearts in 256 decorated pale oaks: {hearts}");
        assert!(hearts > 0);
    });
}
