//! Runs every feature and every feature rule BDS ships, by identifier, on
//! authored terrain with fixed seeds.
//!
//! The terrain offers what the definitions ask for (soil, sand, snow, water,
//! caves, trunks, ores' host rock), so a feature that never places anything
//! here is one we read wrongly. Each feature may only write the blocks its
//! definition names, read here from the shipped JSON, and every feature it
//! refers to has to place something as its part. What a placement should look
//! like is only asserted where the shipped data or a BDS measurement says so.
#![cfg(feature = "bedrock-worldgen")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use unastar::registry::BlockRegistry;
use unastar::registry::block::StateValue;
use unastar::world::ChunkPos;
use unastar::world::block_entity::BlockEntity;
use unastar::world::chunk::{BlockStateSpace, Chunk};
use unastar::world::generator::bedrock::BedrockGenerator;
use unastar::world::generator::bedrock::adapter::RegionWorld;
use unastar::world::generator::bedrock::generated::{self, bb, props};
use unastar::world::generator::bedrock::rng::BedrockRandom;
use unastar::world::generator::bedrock::structures::{self, Piece, Structure, Tables};
use unastar::world::generator::bedrock::world::{BlockPos, BlockWorld, Ctx, NoiseSource};
use unastar::world::generator::proto::DenseBlocks;
use unastar::world::generator::region::SLOT_OFFSETS;
use unastar::world::generator::{
    DecorationRegion, Generator, JavaDimension, ProtoChunk, QuartBiomes,
};
use unastar_packs::nbt;
use unastar_packs::packs::{Family, PackStack};

/// The lowest block of the chunks these worlds are made of.
const MIN_Y: i32 = Chunk::STORAGE.start;
/// Placements tried per feature: chance gates go down to 1 in 80, and only
/// some of the tried positions suit a feature.
const FEATURE_ATTEMPTS: u32 = 20_000;
/// Placements that succeeded after which a part that never ran is given up on.
const FEATURE_SUCCESSES: u32 = 4_000;
/// Chunks tried per rule: chance gates go down to 1 in 512.
const RULE_ATTEMPTS: u32 = 16_384;
/// Terrain is authored up to here; above is air.
const TERRAIN_TOP: i32 = 208;

/// Changed cells of one run: position to the block placed there.
type Changes = BTreeMap<(i32, i32, i32), u32>;

/// A run that changed something.
#[derive(Debug, PartialEq)]
struct Run {
    changes: Changes,
    /// Every feature that placed something, parts before the whole.
    placed: Vec<&'static str>,
}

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

    /// Run `place` on a fresh copy in `biome`; `None` when it placed nothing.
    fn run(
        &self,
        biome: u16,
        place: impl FnOnce(&mut InBiome<'_, RegionWorld<'_, DecorationRegion<'_>>>) -> Option<BlockPos>,
    ) -> Option<Run> {
        let mut region = DecorationRegion::new(
            0,
            ChunkPos::new(0, 0),
            std::array::from_fn(|i| &self.protos[i]),
            &props::STATE_CLASSES,
        );
        let placed = {
            let mut world = RegionWorld::new(&mut region);
            let mut world = InBiome {
                world: &mut world,
                biome,
                placed: Vec::new(),
            };
            place(&mut world)?;
            world.placed
        };
        let writes = region.into_writes();
        let mut changes = Changes::new();
        for (cx, cz) in SLOT_OFFSETS {
            for write in writes.for_offset(cx, cz) {
                let at = (
                    cx * 16 + i32::from(write.x),
                    i32::from(write.y),
                    cz * 16 + i32::from(write.z),
                );
                assert!(
                    [bb::AIR, bb::WATER].contains(&write.secondary),
                    "{} in the liquid layer",
                    name(write.secondary)
                );
                changes.insert(at, write.block);
            }
        }
        changes.retain(|&(x, y, z), id| self.get(x, y, z) != *id);
        (!changes.is_empty()).then_some(Run { changes, placed })
    }

    /// Place one feature at `pos` with its own random.
    fn feature(&self, feature: &str, pos: BlockPos, seed: u32) -> Option<Run> {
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

/// The world as if one biome covered it, noting which features placed.
struct InBiome<'a, W> {
    world: &'a mut W,
    biome: u16,
    placed: Vec<&'static str>,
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
    fn placed(&mut self, identifier: &'static str) {
        self.placed.push(identifier);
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
    let ground = [
        block("minecraft:basalt"),
        bb::CRIMSON_NYLIUM,
        bb::WARPED_NYLIUM,
        block("minecraft:soul_sand"),
    ];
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
        // A cavern of the Nether: a floor with steps in strips of basalt, both
        // kinds of nylium and soul sand, under a ceiling.
        Terrain::new("cavern", "minecraft:soulsand_valley", move |x, y, z| {
            let floor = 40 + ((x >> 2) & 1);
            match y {
                MIN_Y => bb::BEDROCK,
                _ if y == floor => ground[((z >> 2) & 3) as usize],
                ..80 if y < floor || y >= 70 => netherrack,
                _ => bb::AIR,
            }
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

/// Keys of a shipped definition whose blocks the feature places.
const OUTPUT_KEYS: [&str; 24] = [
    "above_root_block",
    "alternate_inner_layer",
    "base_block",
    "body_blocks",
    "branch_block",
    "central_block",
    "decoration_block",
    "fill_with",
    "filler",
    "ground_block",
    "hanging_block",
    "head_blocks",
    "inner_layer",
    "inner_placements",
    "leaf_block",
    "leaf_blocks",
    "middle_layer",
    "muddy_root_block",
    "ore_block",
    "outer_layer",
    "places_block",
    "replace_air_with",
    "root_block",
    "trunk_block",
];
/// Keys whose blocks the feature only looks at.
const CONDITION_KEYS: [&str; 12] = [
    "allowed_surface_blocks",
    "block_allowlist",
    "can_place_on",
    "can_place_sculk_patch_on",
    "may_attach_to",
    "may_grow_on",
    "may_grow_through",
    "may_not_attach_to",
    "may_replace",
    "mud_block",
    "replaceable_blocks",
    "roots_may_grow_through",
];
/// Keys that name the features placed as parts.
const PART_KEYS: [&str; 6] = [
    "feature_to_place",
    "feature_to_snap",
    "features",
    "log_decoration_feature",
    "places_feature",
    "vegetation_feature",
];

/// What one feature may do.
#[derive(Default)]
struct Definition {
    /// Names of the blocks it writes itself.
    blocks: BTreeSet<String>,
    /// Features it places.
    parts: BTreeSet<String>,
    /// Zero iterations: it places nothing in BDS either.
    idle: bool,
}

/// Every identifier in `value`: `"minecraft:x"`, `{"name": "minecraft:x"}`, or
/// a (weighted) list of them.
fn identifiers(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(text) if text.starts_with("minecraft:") => {
            out.insert(text.clone());
        }
        Value::Array(items) => items.iter().for_each(|item| identifiers(item, out)),
        Value::Object(map) => match map.get("name").and_then(Value::as_str) {
            Some(name) => {
                // The 1.26.51 features still name two blocks as before the
                // flattening, when a state said which block it is.
                let variant = |state: &str| value["states"][state].as_str();
                out.insert(match name {
                    "minecraft:tallgrass" if variant("tall_grass_type") == Some("fern") => {
                        "minecraft:fern".to_owned()
                    }
                    "minecraft:tallgrass" => "minecraft:short_grass".to_owned(),
                    "minecraft:stone" => {
                        format!("minecraft:{}", variant("stone_type").unwrap_or("stone"))
                    }
                    name => name.to_owned(),
                });
            }
            None => map.values().for_each(|item| identifiers(item, out)),
        },
        _ => {}
    }
}

impl Definition {
    fn read(stack: &PackStack, kind: &str, body: &Value) -> Self {
        let mut out = Self::default();
        out.visit(stack, "", body);
        // What the feature type itself adds to the blocks its definition names.
        let own: &[&str] = match kind {
            "minecraft:cave_carver_feature" => &["lava", "grass_block", "mycelium"],
            "minecraft:fossil_feature" => &["bone_block"],
            "minecraft:sculk_patch_feature" => {
                &["sculk", "sculk_vein", "sculk_sensor", "sculk_shrieker"]
            }
            "minecraft:vegetation_patch_feature" if body["waterlogged"] == true => &["water"],
            _ => &[],
        };
        out.blocks
            .extend(own.iter().map(|b| format!("minecraft:{b}")));
        let scatter = body.get("distribution").unwrap_or(body);
        out.idle = kind == "minecraft:scatter_feature" && scatter["iterations"] == 0;
        out
    }

    fn visit(&mut self, stack: &PackStack, key: &str, value: &Value) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    match key.as_str() {
                        "description" => {}
                        "structure_name" => {
                            let name = value.as_str().expect("a structure name");
                            self.blocks.extend(template_blocks(stack, name));
                        }
                        k if OUTPUT_KEYS.contains(&k) => identifiers(value, &mut self.blocks),
                        k if PART_KEYS.contains(&k) => identifiers(value, &mut self.parts),
                        k if CONDITION_KEYS.contains(&k) => {}
                        k => self.visit(stack, k, value),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|v| self.visit(stack, key, v)),
            Value::String(text) => assert!(
                !text.starts_with("minecraft:"),
                "is {text} under {key:?} an output or a condition?"
            ),
            _ => {}
        }
    }
}

/// Names in the palette of a shipped structure template.
fn template_blocks(stack: &PackStack, structure: &str) -> BTreeSet<String> {
    let file = format!("structures/{}.mcstructure", structure.replace(':', "/"));
    let bytes = stack
        .layers
        .iter()
        .rev()
        .find_map(|layer| std::fs::read(layer.root.join(&file)).ok())
        .unwrap_or_else(|| panic!("no {file}"));
    let root = nbt::read_compound(&file, &bytes, nbt::Encoding::LittleEndian).unwrap();
    ["structure", "palette", "default", "block_palette"]
        .iter()
        .try_fold(&root, |tag, key| tag.get(key))
        .and_then(nbt::Tag::as_list)
        .expect("a block palette")
        .iter()
        .map(|entry| entry.get("name").and_then(nbt::Tag::as_str).unwrap().into())
        .collect()
}

const CORAL_COLOURS: [&str; 5] = ["tube", "brain", "bubble", "fire", "horn"];
const OAK: &str = "select_oak_tree_feature";
const OAK_LITTER: &str = "select_oak_tree_with_leaf_litter_feature";
const FANCY_OAK: &str = "fancy_oak_tree_with_optional_beehive_feature";
const BIRCH: &str = "select_birch_tree_feature";
const SPRUCE: &str = "select_spruce_tree_feature";
const JUNGLE: &str = "select_jungle_tree_feature";

/// The features BDS ships no definition for: what ours write, and the shipped
/// features they place.
#[rustfmt::skip]
const BUILT_INS: [(&str, &[&str], &[&str]); 84] = [
    ("_basalt_pillar_feature", &["basalt"], &[]),
    ("_huge_crimson_fungus_feature", &["crimson_stem", "nether_wart_block", "shroomlight", "weeping_vines"], &[]),
    ("_huge_warped_fungus_feature", &["warped_stem", "warped_wart_block", "shroomlight"], &[]),
    ("_twisting_vines_cluster_feature", &["twisting_vines"], &[]),
    ("_weeping_vines_cluster_feature", &["weeping_vines", "nether_wart_block"], &[]),
    ("basalt_columns_feature", &["basalt"], &[]),
    ("delta_feature", &["lava", "magma"], &[]),
    ("nether_fossil_feature", &["bone_block", "dried_ghast"], &[]),
    ("azalea_root_system_feature", &["dirt_with_roots", "hanging_roots"], &["azalea_tree_feature"]),
    ("bamboo_feature", &["bamboo"], &[]),
    ("brown_mushroom_feature", &["brown_mushroom"], &[]),
    ("cactus_feature", &["cactus", "cactus_flower"], &[]),
    ("clay_feature", &["clay"], &[]),
    ("coral_crust_feature", &["{}_coral_block"], &[]),
    ("coral_feature", &["{}_coral_block", "{}_coral", "{}_coral_fan", "{}_coral_wall_fan", "sea_pickle"], &[]),
    ("coral_hang_feature", &["{}_coral_wall_fan"], &[]),
    ("dead_bush_feature", &["deadbush"], &[]),
    ("desert_well_feature", &["sandstone", "sandstone_slab", "water"], &[]),
    ("dripleaf_feature", &["small_dripleaf_block"], &[
        "big_dripleaf_east_feature", "big_dripleaf_north_feature",
        "big_dripleaf_south_feature", "big_dripleaf_west_feature",
    ]),
    ("dripstone_cluster_feature", &["dripstone_block", "pointed_dripstone", "water"], &[]),
    ("eyeblossom_feature", &["closed_eyeblossom"], &[]),
    ("firefly_bush_cluster_feature", &["firefly_bush"], &[]),
    ("firefly_bush_water_cluster_feature", &["firefly_bush"], &[]),
    ("grass_disc_feature", &["grass_block", "dirt"], &[]),
    ("gravel_feature", &["gravel"], &[]),
    ("huge_mushroom_feature", &["brown_mushroom_block", "red_mushroom_block", "mushroom_stem"], &[]),
    ("ice_patch_feature", &["packed_ice"], &[]),
    ("ice_spike_feature", &["packed_ice"], &[]),
    ("kelp_feature", &["kelp"], &[]),
    ("large_dripstone_feature", &["dripstone_block"], &[]),
    ("leaf_litter_feature", &["leaf_litter"], &[]),
    ("legacy:bamboo_jungle_tree_feature", &[], &["fancy_oak_tree_feature", "jungle_bush_feature", "mega_jungle_tree_feature", JUNGLE]),
    ("legacy:birch_forest_mutated_tree_feature", &[], &["select_super_birch_tree_feature", BIRCH]),
    ("legacy:birch_forest_tree_feature", &[], &[BIRCH]),
    ("legacy:extreme_hills_plus_trees_tree_feature", &[], &[SPRUCE, "fancy_oak_tree_feature", OAK]),
    ("legacy:flower_forest_flower_feature", &[
        "dandelion", "poppy", "allium", "azure_bluet", "red_tulip", "orange_tulip", "white_tulip",
        "pink_tulip", "oxeye_daisy", "cornflower", "lily_of_the_valley",
    ], &[]),
    ("legacy:flower_forest_foliage_feature", &["lilac", "rose_bush", "peony"], &[]),
    ("legacy:flower_forest_tree_feature", &[], &[BIRCH, FANCY_OAK, OAK]),
    ("legacy:forest_foliage_feature", &["lilac", "rose_bush", "peony"], &[]),
    ("legacy:forest_rock_feature", &["mossy_cobblestone"], &[]),
    ("legacy:forest_tree_feature", &[], &[
        "select_birch_tree_with_leaf_litter_feature",
        "fancy_oak_tree_with_leaf_litter_and_optional_beehive",
        OAK_LITTER,
    ]),
    ("legacy:ice_feature", &["ice", "snow_layer"], &[]),
    ("legacy:ice_tree_feature", &[], &[SPRUCE]),
    ("legacy:jungle_edge_tree_feature", &[], &["fancy_oak_tree_feature", "jungle_bush_feature", JUNGLE]),
    ("legacy:jungle_tree_feature", &[], &["fancy_oak_tree_feature", "jungle_bush_feature", "mega_jungle_tree_feature", JUNGLE]),
    ("legacy:meadow_trees_feature", &[], &["fancy_oak_tree_with_beehive_feature", "super_birch_tree_with_beehive_feature"]),
    ("legacy:mega_taiga_tree_feature", &[], &["mega_spruce_tree_feature", "mega_pine_tree_feature", "pine_tree_feature", SPRUCE]),
    ("legacy:mesa_plateau_stone_tree_feature", &[], &[OAK_LITTER]),
    ("legacy:overworld_flower_feature", &["dandelion", "poppy"], &[]),
    ("legacy:plains_flower_feature", &[
        "dandelion", "poppy", "azure_bluet", "oxeye_daisy", "cornflower", "red_tulip",
        "orange_tulip", "white_tulip", "pink_tulip",
    ], &[]),
    ("legacy:plains_tree_feature", &[], &[FANCY_OAK, OAK]),
    ("legacy:redwood_taiga_mutated_tree_feature", &[], &["mega_spruce_tree_feature", "pine_tree_feature", SPRUCE]),
    ("legacy:savanna_mutated_tree_feature", &[], &["savanna_tree_feature", "oak_tree_feature"]),
    ("legacy:savanna_tree_feature", &[], &["savanna_tree_feature", "oak_tree_feature"]),
    ("legacy:springs_feature", &["water", "lava"], &[]),
    ("legacy:swamp_flower_feature", &["blue_orchid"], &[]),
    ("legacy:swamp_foliage_feature", &[], &["swamp_tree_feature"]),
    ("legacy:taiga_tree_feature", &[], &["pine_tree_feature", SPRUCE]),
    ("meadow_flower_feature", &["dandelion", "poppy", "allium", "azure_bluet", "oxeye_daisy", "cornflower"], &[]),
    ("melon_feature", &["melon_block"], &[]),
    ("moss_vegetation_feature", &["flowering_azalea", "azalea", "moss_carpet", "short_grass", "tall_grass"], &[]),
    ("pale_moss_vegetation_feature", &["pale_moss_carpet", "short_grass", "tall_grass"], &[]),
    ("pickle_feature", &["sea_pickle"], &[]),
    ("pink_petals_feature", &["pink_petals"], &[]),
    ("podzol_area_feature", &["podzol"], &[]),
    ("pointed_dripstone_feature", &["dripstone_block", "pointed_dripstone"], &[]),
    ("pumpkin_feature", &["pumpkin"], &[]),
    ("red_mushroom_feature", &["red_mushroom"], &[]),
    ("reeds_feature", &["reeds"], &[]),
    ("sand_feature", &["sand"], &[]),
    ("sea_anemone_feature", &["{}_coral", "{}_coral_fan"], &[]),
    ("seagrass_feature", &["seagrass"], &[]),
    ("shorter_seagrass_feature", &["seagrass"], &[]),
    ("shortest_seagrass_feature", &["seagrass"], &[]),
    ("sulfur_pool", &["water", "sulfur", "air"], &[]),
    ("sulfur_spike_cluster_feature", &["sulfur", "sulfur_spike"], &[]),
    ("sulfur_spike_feature", &["sulfur", "sulfur_spike"], &[]),
    ("sulfur_spring_trail_to_surface_feature", &["sulfur"], &["random_sulfur_spring_with_tuff_feature"]),
    ("sweet_berry_bush_feature", &["sweet_berry_bush"], &[]),
    ("taller_seagrass_feature", &["seagrass"], &[]),
    ("vines_feature", &["vine"], &[]),
    ("vines_single_face_feature", &["vine"], &[]),
    ("waterlily_feature", &["waterlily"], &[]),
    ("wildflowers_feature", &["wildflowers"], &[]),
];

/// Every compiled feature: the shipped definitions from the install the build
/// read, and [`BUILT_INS`].
struct Definitions(BTreeMap<String, Definition>);

impl Definitions {
    fn load() -> Self {
        let stack = PackStack::open(Path::new(env!("UNASTAR_BDS_DIR"))).unwrap();
        let mut all: BTreeMap<String, Definition> = stack
            .resolve(Family::Features)
            .unwrap()
            .into_iter()
            .map(|(id, doc)| (id, Definition::read(&stack, &doc.kind, &doc.body)))
            .collect();
        for (id, blocks, parts) in BUILT_INS {
            let blocks = blocks.iter().flat_map(|block| {
                // `{}` stands for each coral colour.
                let colours = if block.contains("{}") {
                    &CORAL_COLOURS[..]
                } else {
                    &[""][..]
                };
                colours
                    .iter()
                    .map(move |colour| format!("minecraft:{}", block.replace("{}", colour)))
            });
            let definition = Definition {
                blocks: blocks.collect(),
                parts: parts.iter().map(|p| format!("minecraft:{p}")).collect(),
                idle: false,
            };
            let shipped = all.insert(format!("minecraft:{id}"), definition);
            assert!(shipped.is_none(), "{id} has a shipped definition");
        }
        assert!(all.keys().eq(generated::FEATURES.iter()));
        for block in all.values().flat_map(|d| &d.blocks) {
            assert!(
                BlockRegistry::vanilla().get_by_name(block).is_some(),
                "no block {block}"
            );
        }
        Self(all)
    }

    /// The blocks `feature` and everything it places may write.
    fn allowed(&self, feature: &str) -> BTreeSet<&str> {
        let mut blocks = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut open = vec![feature];
        while let Some(next) = open.pop() {
            if seen.insert(next) {
                let definition = &self.0[next];
                blocks.extend(definition.blocks.iter().map(String::as_str));
                open.extend(definition.parts.iter().map(String::as_str));
            }
        }
        blocks
    }
}

/// Blocks in `changes` that are not in `allowed`.
fn stray(changes: &Changes, allowed: &BTreeSet<&str>) -> BTreeSet<&'static str> {
    changes
        .values()
        .map(|id| name(*id))
        .filter(|block| !allowed.contains(block))
        .collect()
}

#[test]
fn every_shipped_feature_places_blocks() {
    on_a_big_stack(|| {
        let terrains = terrains();
        let definitions = Definitions::load();
        let mut wrong = Vec::new();
        for feature in generated::FEATURES {
            let definition = &definitions.0[feature];
            let allowed = definitions.allowed(feature);
            let mut unseen: BTreeSet<&str> = definition
                .parts
                .iter()
                .map(String::as_str)
                .filter(|part| !definitions.0[*part].idle)
                .collect();
            let mut successes = 0;
            let mut strays = BTreeSet::new();
            'attempts: for n in 0..FEATURE_ATTEMPTS {
                for terrain in &terrains {
                    let pos = position(terrain, n);
                    let Some(run) = terrain.feature(feature, pos, n) else {
                        continue;
                    };
                    strays.extend(stray(&run.changes, &allowed));
                    for part in &run.placed {
                        unseen.remove(part);
                    }
                    if successes == 0 {
                        println!(
                            "{feature}: {} blocks in the {} at {pos:?}, seed {n}",
                            run.changes.len(),
                            terrain.name
                        );
                        assert_eq!(
                            terrain.feature(feature, pos, n),
                            Some(run),
                            "{feature} is not a function of its seed"
                        );
                    }
                    successes += 1;
                    if unseen.is_empty() || successes == FEATURE_SUCCESSES {
                        break 'attempts;
                    }
                }
            }
            // The lower half of a plant brings its upper one, so the feature for that
            // finds its place taken.
            unseen.retain(|part| !part.ends_with("_double_plant_upper_position_feature"));
            if (successes == 0) != definition.idle {
                wrong.push(format!("{feature}: placed {successes} times"));
            } else if !unseen.is_empty() && !definition.idle {
                wrong.push(format!(
                    "{feature}: in {successes} placements never placed its {unseen:?}"
                ));
            }
            if !strays.is_empty() {
                wrong.push(format!("{feature}: wrote {strays:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    });
}

#[test]
fn every_overworld_rule_places_its_feature_in_its_biomes() {
    every_rule_places_its_feature_in_its_biomes(JavaDimension::Overworld);
}

#[test]
fn every_nether_rule_places_its_feature_in_its_biomes() {
    every_rule_places_its_feature_in_its_biomes(JavaDimension::Nether);
}

fn every_rule_places_its_feature_in_its_biomes(dimension: JavaDimension) {
    on_a_big_stack(move || {
        let terrains = terrains();
        let definitions = Definitions::load();
        let mut wrong = Vec::new();
        for rule in generated::RULES.iter().filter(|r| r.dimension == dimension) {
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
            let Some((terrain, biome, n, first)) = placed else {
                wrong.push(format!("{} placed nothing", rule.identifier));
                continue;
            };
            println!(
                "{}: {} blocks in the {}, chunk seed {n}",
                rule.identifier,
                first.changes.len(),
                terrain.name
            );
            let strays = stray(&first.changes, &definitions.allowed(rule.places));
            if !strays.is_empty() || !first.placed.contains(&rule.places) {
                wrong.push(format!(
                    "{} should place {}, wrote {strays:?}",
                    rule.identifier, rule.places
                ));
            }
            assert_eq!(run(terrain, biome, n), Some(first), "{}", rule.identifier);
            // The same chunk in a biome outside the rule's filter stays as it was.
            if let Some(other) = (0..256u16).find(|id| !biomes.contains(id)) {
                assert_eq!(run(terrain, other, n), None, "{}", rule.identifier);
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    });
}

/// Trees grown on the meadow at (8, 64, 8), one per seed.
fn trees(feature: &str, seeds: u32) -> impl Iterator<Item = Changes> {
    let meadow = meadow();
    (0..seeds).filter_map(move |seed| {
        let run = meadow.feature(feature, BlockPos::new(8, 64, 8), seed)?;
        Some(run.changes)
    })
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

/// `beehive_feature` asks for leaves above and for two of four things around
/// the nest: a log (for mangroves `mangrove_roots`, not their logs) to the west,
/// north or east, and air to the south, where the nest opens. A nest between two
/// branches of a fancy oak may therefore open against a third log.
#[test]
fn bee_nests_hang_under_the_leaves_and_open_south() {
    on_a_big_stack(|| {
        for (feature, beside) in [
            ("oak_tree_with_beehive_feature", "oak_log"),
            ("fancy_oak_tree_with_beehive_feature", "oak_log"),
            ("birch_tree_with_beehive_feature", "birch_log"),
            ("super_birch_tree_with_beehive_feature", "birch_log"),
            ("cherry_tree_with_beehive_feature", "cherry_log"),
            ("mangrove_tree_with_beenest_feature", "mangrove_roots"),
            ("tall_mangrove_tree_with_beenest_feature", "mangrove_roots"),
        ] {
            let feature = format!("minecraft:{feature}");
            let beside = format!("minecraft:{beside}");
            let (mut grown, mut nests) = (0, 0);
            for tree in trees(&feature, 2_000) {
                grown += 1;
                let at = |x, y, z| tree.get(&(x, y, z)).map_or("minecraft:air", |id| name(*id));
                for ((x, y, z), nest) in cells(&tree, "minecraft:bee_nest") {
                    nests += 1;
                    assert_eq!(direction(nest), 0);
                    assert!(at(x, y + 1, z).ends_with("_leaves"), "{}", at(x, y + 1, z));
                    let logs = [at(x - 1, y, z), at(x + 1, y, z), at(x, y, z - 1)];
                    let south = at(x, y, z + 1);
                    let attached = logs.iter().filter(|side| **side == beside).count()
                        + usize::from(south == "minecraft:air");
                    assert!(attached >= 2, "{feature}: {logs:?}, south {south}");
                }
            }
            println!("{feature}: {nests} nests in {grown} trees");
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

/// What stands at a place after `run` in `terrain`.
fn after(terrain: &Terrain, run: &Run, (x, y, z): (i32, i32, i32)) -> u32 {
    let changed = run.changes.get(&(x, y, z)).copied();
    changed.unwrap_or_else(|| terrain.get(x, y, z))
}

/// Over a room under level ground: a spring of the shipped ones, and sulfur in
/// the rock from the room's ceiling up to it.
#[test]
fn sulfur_springs_stand_over_their_roots() {
    on_a_big_stack(|| {
        let terrain = terrains().into_iter().find(|t| t.name == "cave").unwrap();
        let mut springs = BTreeSet::new();
        for seed in 0..1_000 {
            let run = terrain
                .feature(
                    "minecraft:sulfur_spring_trail_to_surface_feature",
                    BlockPos::new(5, 39, 8),
                    seed,
                )
                .expect("level ground 24 blocks up");
            springs.extend(run.placed.iter().copied().filter(|part| {
                part.starts_with("minecraft:sulfur_spring_") && part.ends_with("_with_tuff_feature")
            }));
            assert_eq!(after(&terrain, &run, (5, 39, 8)), bb::SULFUR);
            for y in 40..56 {
                let roots = run.changes.iter().filter(|&(at, id)| {
                    at.1 == y && *id == bb::SULFUR && (at.0 - 5).abs() < 3 && (at.2 - 8).abs() < 3
                });
                assert!(roots.count() > 3, "seed {seed} has no roots at {y}");
            }
            let top = run.changes.keys().map(|at| at.1).max();
            assert!(top >= Some(63), "seed {seed} ends at {top:?}");
        }
        assert_eq!(springs.len(), 10, "{springs:?}");
    });
}

/// Nothing a pool holds can run out, and it is lined with sulfur.
#[test]
fn sulfur_pools_hold_their_water() {
    on_a_big_stack(|| {
        let terrain = terrains().into_iter().find(|t| t.name == "cave").unwrap();
        let (mut pools, mut lined) = (0, 0);
        for seed in 0..4_000 {
            let pos = BlockPos::new(5, 19, 7);
            let Some(run) = terrain.feature("minecraft:sulfur_pool", pos, seed) else {
                continue;
            };
            pools += 1;
            for &(x, y, z) in cells_of(&run, bb::WATER) {
                assert!(y < pos.y, "seed {seed}: water at {y}");
                for beside in [
                    (x, y - 1, z),
                    (x + 1, y, z),
                    (x - 1, y, z),
                    (x, y, z + 1),
                    (x, y, z - 1),
                ] {
                    let id = after(&terrain, &run, beside);
                    assert!(id == bb::WATER || props::is_solid(id), "{}", name(id));
                    lined += u32::from(id == bb::SULFUR);
                }
            }
        }
        println!("{pools} pools");
        assert!(pools > 0 && lined > 0);
    });
}

fn cells_of(run: &Run, id: u32) -> impl Iterator<Item = &(i32, i32, i32)> {
    let changes = run.changes.iter();
    changes.filter_map(move |(at, here)| (*here == id).then_some(at))
}

/// A start of `index` in chunk (0, 0): a seed, a biome it stands in, and its
/// pieces: more than one, the first of them unturned, so inside the chunk.
fn start_of(index: usize) -> (i64, u16, Vec<Piece>) {
    let structure: &Structure = &generated::JIGSAW_STRUCTURES[index];
    let set = generated::STRUCTURE_SETS
        .iter()
        .find(|set| set.structures.iter().any(|&(i, _)| usize::from(i) == index))
        .expect("a set of every structure");
    let biomes: Vec<u16> = (0..256).filter(|&id| (structure.biome)(id)).collect();
    // No other start whose pieces could reach the chunk.
    let alone = |seed: i64| {
        let sets = generated::STRUCTURE_SETS.iter();
        let regions = sets.flat_map(|set| (0..9).map(move |i| (set, i % 3 - 1, i / 3 - 1)));
        let near = regions.filter(|(set, x, z)| {
            let (x, z) = set.start_chunk(seed, *x, *z);
            x.abs().max(z.abs()) <= 8
        });
        near.count() == 1
    };
    (0..200_000)
        .filter(|&seed| set.start_chunk(seed, 0, 0) == (0, 0) && alone(seed))
        .find_map(|seed| {
            biomes.iter().find_map(|&biome| {
                let (found, pieces) = structures::generate_start(
                    Tables::vanilla(),
                    &generated::JIGSAW_STRUCTURES,
                    set,
                    seed,
                    0,
                    0,
                    &|_, _| 64,
                    &|_, _, _| biome,
                    MIN_Y,
                    320,
                )?;
                (found == index && pieces.len() > 1 && pieces[0].rotation == 0)
                    .then_some((seed, biome, pieces))
            })
        })
        .unwrap_or_else(|| panic!("structure {index} starts nowhere in {biomes:?}"))
}

/// Every camp and the trail ruins, placed the way chunks are generated: all
/// blocks of all pieces in the chunk, but for those a processor may change.
#[test]
fn every_jigsaw_structure_stands_as_its_templates() {
    on_a_big_stack(|| {
        let meadow = meadow();
        for index in 0..generated::JIGSAW_STRUCTURES.len() {
            let (seed, biome, pieces) = start_of(index);
            let run = meadow
                .run(biome, |world| {
                    let mut ctx = Ctx {
                        world,
                        rng: &mut BedrockRandom::new(1),
                        noise: &Level(0.0),
                        seed,
                    };
                    structures::place_in_chunk(&mut ctx, &|_, _| 64, &|_, _, _| biome, 0, 0);
                    Some(BlockPos::new(0, 64, 0))
                })
                .unwrap_or_else(|| panic!("structure {index} placed nothing"));
            let mut expected = Changes::new();
            for piece in &pieces {
                let template = &generated::STRUCTURE_TEMPLATES[usize::from(piece.template)];
                for (_, cell, entry) in template.cells() {
                    let at = structures::world_pos(piece.origin, cell, piece.rotation);
                    let id = template.state(entry, piece.rotation)[0];
                    if (0..16).contains(&at.x) && (0..16).contains(&at.z) {
                        let known =
                            piece.processors == structures::NONE && id != structures::KEEP_LAYER;
                        if known {
                            expected.insert((at.x, at.y, at.z), id);
                        } else {
                            expected.remove(&(at.x, at.y, at.z));
                        }
                    }
                }
            }
            for (&at, &id) in &expected {
                let found = after(&meadow, &run, at);
                assert!(
                    found == id,
                    "structure {index}, seed {seed}: {} for {} at {at:?}",
                    name(found),
                    name(id)
                );
            }
            println!(
                "structure {index}: {} pieces, {} blocks as in the templates, {} changed, seed {seed}",
                pieces.len(),
                expected.len(),
                run.changes.len()
            );
        }
    });
}

/// Blocks at any place, air where nothing was set.
#[derive(Default)]
struct Sparse {
    blocks: BTreeMap<(i32, i32, i32), u32>,
    actors: Vec<BlockEntity>,
}

impl BlockWorld for Sparse {
    fn min_y(&self) -> i32 {
        MIN_Y
    }
    fn max_y(&self) -> i32 {
        320
    }
    fn get(&self, pos: BlockPos) -> u32 {
        let block = self.blocks.get(&(pos.x, pos.y, pos.z));
        block.copied().unwrap_or(bb::AIR)
    }
    fn get_layer(&self, pos: BlockPos, layer: u8) -> u32 {
        if layer == 0 { self.get(pos) } else { bb::AIR }
    }
    fn set(&mut self, pos: BlockPos, id: u32) -> bool {
        self.blocks.insert((pos.x, pos.y, pos.z), id);
        true
    }
    fn set_layers(&mut self, pos: BlockPos, primary: u32, _: Option<u32>) -> bool {
        self.set(pos, primary)
    }
    fn set_block_entity(&mut self, entity: BlockEntity) -> bool {
        self.actors.push(entity);
        true
    }
    fn biome(&self, _: BlockPos) -> u16 {
        0
    }
    fn heightmap(&mut self, _: i32, _: i32) -> i32 {
        MIN_Y
    }
    fn above_top_solid(&mut self, _: i32, _: i32) -> i32 {
        MIN_Y
    }
}

/// The chunk with the middle of the first piece of a camp or ruin of BDS, which
/// `/locate` answers with, knows the structure by its name:
/// monsters, `/locate` and the saved record go by that.
#[test]
fn chunks_know_the_camps_and_ruins_of_bds() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/bds_1_26_51_jigsaw_structures.json")).unwrap();
    on_a_big_stack(move || {
        let places = fixture["structures"].as_array().unwrap();
        let mut missing = Vec::new();
        for seed in [12345, 1] {
            let generator = BedrockGenerator::new(seed);
            for place in places.iter().filter(|place| place["seed"] == seed) {
                let [x, z] = [0, 1].map(|axis| place["located"][axis].as_i64().unwrap() as i32);
                let found = generator.structures_in(ChunkPos::new(x >> 4, z >> 4));
                if !found.iter().any(|found| place["structure"] == *found.name) {
                    missing.push((seed, place["structure"].as_str().unwrap(), x, z));
                }
            }
        }
        // Not built here: our lush caves reach the height of its start, y 79, where
        // BDS saved a mega taiga down to y 75. What makes the borders of BDS's biomes
        // ragged is not found.
        assert_eq!(missing, [(12345, "minecraft:trail_ruins", 610, 30)]);
    });
}

/// 30 camps and two trail ruins BDS generated: the start is in the chunk
/// `/locate` answered with, the same structure of the set, piece after piece in the
/// same box, and block after block the same, weathering and suspicious gravel
/// included. Only what grew or flowed in afterwards differs.
#[test]
fn jigsaw_structures_are_those_of_bds() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/bds_1_26_51_jigsaw_structures.json")).unwrap();
    on_a_big_stack(move || {
        use base64::Engine;
        let ints = |value: &Value| -> Vec<i32> {
            let values = value.as_array().unwrap().iter();
            values.map(|v| v.as_i64().unwrap() as i32).collect()
        };
        let palette: Vec<&str> = fixture["palette"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap())
            .collect();
        let suspicious = "minecraft:suspicious_gravel";
        let (mut blocks, mut same, mut buried) = (0, 0, 0);
        for place in fixture["structures"].as_array().unwrap() {
            let label = format!("{} of seed {}", place["structure"], place["seed"]);
            let seed = place["seed"].as_i64().unwrap();
            let at = ints(&place["located"]);
            // `/locate` answers with the middle of the start piece, at most half a
            // chunk from the corner it stands on.
            let (x, z) = ((at[0] + 8) >> 4, (at[1] + 8) >> 4);
            let index = generated::JIGSAW_STRUCTURES
                .iter()
                .position(|s| s.identifier == place["structure"])
                .unwrap();
            let structure = &generated::JIGSAW_STRUCTURES[index];
            let set = generated::STRUCTURE_SETS
                .iter()
                .find(|set| set.structures.iter().any(|&(i, _)| usize::from(i) == index))
                .unwrap();
            let region = (x.div_euclid(set.spacing), z.div_euclid(set.spacing));
            assert_eq!(set.start_chunk(seed, region.0, region.1), (x, z), "{label}");

            let boxes = place["boxes"].as_array().unwrap();
            let floor = ints(&boxes[0]["min"])[1];
            let surface = floor + 1 - structure.start_height.resolve(MIN_Y, 320);
            let biome = place["biome"].as_u64().unwrap() as u16;
            let (surface, biome) = (|_: i32, _: i32| surface, |_: i32, _: i32, _: i32| biome);
            let (found, pieces) = structures::generate_start(
                Tables::vanilla(),
                &generated::JIGSAW_STRUCTURES,
                set,
                seed,
                x,
                z,
                &surface,
                &biome,
                MIN_Y,
                320,
            )
            .unwrap();
            assert_eq!(found, index, "{label}");
            let ours: Vec<_> = pieces
                .iter()
                .map(|piece| {
                    let (min, max) = (piece.bbox.min, piece.bbox.max);
                    [[min.x, min.y, min.z], [max.x, max.y, max.z]].map(Vec::from)
                })
                .collect();
            let theirs: Vec<_> = boxes
                .iter()
                .map(|piece| ["min", "max"].map(|corner| ints(&piece[corner])))
                .collect();
            assert_eq!(ours, theirs, "{label}");

            let mut world = Sparse::default();
            let mut ctx = Ctx {
                world: &mut world,
                rng: &mut BedrockRandom::new(1),
                noise: &Level(0.0),
                seed,
            };
            let chunks: BTreeSet<(i32, i32)> = pieces
                .iter()
                .flat_map(|piece| {
                    let (min, max) = (piece.bbox.min, piece.bbox.max);
                    (min.x >> 4..=max.x >> 4)
                        .flat_map(move |x| (min.z >> 4..=max.z >> 4).map(move |z| (x, z)))
                })
                .collect();
            for (x, z) in chunks {
                structures::place_in_chunk(&mut ctx, &surface, &biome, x, z);
            }

            // Every block a template has, but its air, against BDS's.
            let mut bds = BTreeMap::new();
            for piece in boxes {
                let (min, max) = (ints(&piece["min"]), ints(&piece["max"]));
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(piece["blocks"].as_str().unwrap())
                    .unwrap();
                let mut cells = Vec::new();
                let mut inflate = flate2::read::ZlibDecoder::new(bytes.as_slice());
                std::io::Read::read_to_end(&mut inflate, &mut cells).unwrap();
                let mut cells = cells.into_iter();
                for x in min[0]..=max[0] {
                    for z in min[2]..=max[2] {
                        for y in min[1]..=max[1] {
                            bds.insert((x, y, z), palette[usize::from(cells.next().unwrap())]);
                        }
                    }
                }
            }
            let mut of_templates = BTreeSet::new();
            for piece in &pieces {
                let template = &generated::STRUCTURE_TEMPLATES[usize::from(piece.template)];
                for (_, cell, _) in template.cells() {
                    let at = structures::world_pos(piece.origin, cell, piece.rotation);
                    of_templates.insert((at.x, at.y, at.z));
                }
            }
            let mut gravel = [BTreeSet::new(), BTreeSet::new()];
            for at in of_templates {
                let ours = name(world.blocks.get(&at).copied().unwrap_or(bb::AIR));
                let theirs = format!("minecraft:{}", bds[&at]);
                for (block, found) in [ours, &theirs].into_iter().zip(&mut gravel) {
                    if block == suspicious {
                        found.insert(at);
                    }
                }
                if ours != "minecraft:air" {
                    blocks += 1;
                    same += u32::from(ours == theirs);
                }
            }
            assert_eq!(gravel[0], gravel[1], "{label}");
            buried += gravel[0].len();
            let with_loot = world.actors.iter().map(|actor| actor.position());
            let with_loot: BTreeSet<_> = with_loot.map(|[x, y, z]| (x, y, z)).collect();
            assert!(gravel[0].is_subset(&with_loot), "{label}");
        }
        println!("{same} of {blocks} blocks as in BDS, {buried} suspicious gravel");
        assert_eq!(buried, 176);
        assert!(same * 1000 >= blocks * 991, "{same} of {blocks}");
    });
}

/// Features that come out otherwise than on BDS, and how; their rows name the
/// same gap. One that matches must leave the list.
const FEATURES_DIFFER: &[(&str, &str)] = &[
    (
        "minecraft:fancy_oak_tree_with_beehive_feature",
        "258 leaves and 19 logs, on BDS 236 and 16: how its branches are drawn is not known",
    ),
    (
        "minecraft:fossil_feature",
        "7 coal ores, on BDS 5: the share that is replaced is not known",
    ),
    (
        "minecraft:mountain_spruce_tree_feature",
        "64 leaves, on BDS 47, where it is placed in its ground; the spruce on ground agrees",
    ),
    (
        "minecraft:pale_oak_tree_with_decorations_and_creaking_heart_feature",
        "21 hanging mosses, on BDS 15: where they are tried is not known",
    ),
    ("minecraft:random_pale_oak_tree_feature", "the same mosses"),
    (
        "minecraft:scatter_flower_forest_flower_feature",
        "the flower is chosen by a noise at its place, which this test has not",
    ),
    (
        "minecraft:scatter_meadow_flower_feature",
        "the same, by a noise that chooses two kinds for a place",
    ),
    (
        "minecraft:scatter_pale_hanging_moss_feature",
        "BDS builds it in 22 of 400 tries, we in all: why is not known",
    ),
    (
        "minecraft:underwater_magma_snap_to_surface_feature",
        "the bubbles over magma, which grow in the tick after it is placed",
    ),
];

/// `/place feature` on BDS (`tools/bds-sweep/technical.py run features`).
#[derive(serde::Deserialize)]
struct Measured {
    /// Boxes of one block, `[x0, y0, z0, x1, y1, z1]`, the last one wins.
    grounds: BTreeMap<String, Vec<([i32; 6], String)>>,
    features: BTreeMap<String, Built>,
}

/// What came of placing a feature `tries` times. Blocks of a kind the ground
/// has are not counted.
#[derive(Default, serde::Deserialize)]
struct Built {
    ground: String,
    /// The spot in the ground's coordinates.
    at: [i32; 3],
    tries: u32,
    /// How often it changed anything.
    built: u32,
    /// Per kind: in how many of the built ones, the blocks, and the sum of their
    /// squares.
    blocks: BTreeMap<String, [u64; 3]>,
    /// How often the highest and lowest block were that far from the spot.
    top: BTreeMap<i32, u32>,
    bottom: BTreeMap<i32, u32>,
}

/// Mean and variance of the mean of `n` values with this sum and sum of squares.
fn mean(n: f64, sum: f64, squares: f64) -> (f64, f64) {
    let mean = sum / n;
    (mean, (squares / n - mean * mean).max(0.0) / n)
}

fn heights(at: &BTreeMap<i32, u32>) -> (f64, f64) {
    let total = |f: fn(f64) -> f64| -> f64 {
        at.iter()
            .map(|(&y, &n)| f(f64::from(y)) * f64::from(n))
            .sum()
    };
    let n = total(|_| 1.0);
    if n == 0.0 {
        return (0.0, 0.0);
    }
    mean(n, total(|y| y), total(|y| y * y))
}

/// Six standard errors, and a twentieth, apart: over 280 features with a handful
/// of figures each, chance alone does not get there.
fn apart((a, var_a): (f64, f64), (b, var_b): (f64, f64)) -> bool {
    (a - b).abs() > 6.0 * (var_a + var_b).sqrt() + 0.05 * a.abs().max(b.abs()).max(1.0)
}

/// Where the spot of a ground lies in the authored terrain.
const SPOT: [i32; 3] = [8, 64, 8];

fn place_often(
    feature: &str,
    bds: &Built,
    terrain: &Terrain,
    kinds: &BTreeSet<&str>,
    middle: i32,
) -> Built {
    let mut ours = Built {
        tries: 400,
        ..Built::default()
    };
    let pos = BlockPos::new(
        SPOT[0] + bds.at[0] - middle,
        SPOT[1] + bds.at[1],
        SPOT[2] + bds.at[2] - middle,
    );
    for seed in 0..ours.tries {
        let Some(run) = terrain.feature(feature, pos, seed) else {
            continue;
        };
        ours.built += 1;
        let mut counts = BTreeMap::<&str, u64>::new();
        let mut ys = BTreeSet::new();
        for (&(_, y, _), &id) in &run.changes {
            let block = name(id).trim_start_matches("minecraft:");
            if !kinds.contains(block) {
                *counts.entry(block).or_default() += 1;
                ys.insert(y - pos.y);
            }
        }
        for (block, n) in counts {
            let sum = ours.blocks.entry(block.to_owned()).or_default();
            sum[0] += 1;
            sum[1] += n;
            sum[2] += n * n;
        }
        if let (Some(&low), Some(&high)) = (ys.first(), ys.last()) {
            *ours.top.entry(high).or_default() += 1;
            *ours.bottom.entry(low).or_default() += 1;
        }
    }
    ours
}

/// How often it is built, the blocks of each kind, and its highest and lowest.
fn figures(built: &Built) -> String {
    let mut out = format!("{}/{}", built.built, built.tries);
    for (kind, [_, sum, _]) in &built.blocks {
        let mean = *sum as f64 / f64::from(built.built.max(1));
        out += &format!(" {kind} {mean:.2}");
    }
    let (top, bottom) = (heights(&built.top).0, heights(&built.bottom).0);
    out + &format!(" from {bottom:.2} to {top:.2}")
}

/// What of `ours` is not as on BDS.
fn differences(bds: &Built, ours: &Built) -> Vec<String> {
    let mut out = Vec::new();
    let rate = |built: &Built| {
        let (n, k) = (f64::from(built.tries), f64::from(built.built));
        mean(n, k, k)
    };
    if apart(rate(bds), rate(ours)) {
        out.push(format!(
            "built {} of {}, BDS {} of {}",
            ours.built, ours.tries, bds.built, bds.tries
        ));
    }
    if ours.built == 0 || bds.built == 0 {
        return out;
    }
    let kinds: BTreeSet<&String> = bds.blocks.keys().chain(ours.blocks.keys()).collect();
    for kind in kinds {
        let of = |built: &Built| {
            let [_, sum, squares] = built.blocks.get(kind).copied().unwrap_or_default();
            mean(f64::from(built.built), sum as f64, squares as f64)
        };
        if apart(of(bds), of(ours)) {
            out.push(format!("{:.2} {kind}, BDS {:.2}", of(ours).0, of(bds).0));
        }
    }
    for (what, theirs, ours) in [
        ("top", &bds.top, &ours.top),
        ("bottom", &bds.bottom, &ours.bottom),
    ] {
        if apart(heights(theirs), heights(ours)) {
            out.push(format!(
                "{what} at {:.2}, BDS {:.2}",
                heights(ours).0,
                heights(theirs).0
            ));
        }
    }
    out
}

/// Every feature `/place` knows, on the ground BDS built it on: as often, with
/// as many blocks of each kind, as high and as low.
#[test]
fn features_build_what_bds_builds() {
    on_a_big_stack(|| {
        let bds: Measured = serde_json::from_str(include_str!(
            "../../unastar-data/data/measured/bedrock_features.json"
        ))
        .unwrap();
        let mut wrong = Vec::new();
        let mut mended = Vec::new();
        let mut terrains = BTreeMap::new();
        for (ground, boxes) in &bds.grounds {
            // The arena is 40 wide, its spots around 20.
            let boxes: Vec<([i32; 6], u32)> = boxes
                .iter()
                .map(|(at, name)| (*at, block(&format!("minecraft:{name}"))))
                .collect();
            let at = move |x: i32, y: i32, z: i32| {
                let (x, y, z) = (x - SPOT[0] + 20, y - SPOT[1], z - SPOT[2] + 20);
                boxes
                    .iter()
                    .rev()
                    .find(|([x0, y0, z0, x1, y1, z1], _)| {
                        (*x0..=*x1).contains(&x)
                            && (*y0..=*y1).contains(&y)
                            && (*z0..=*z1).contains(&z)
                    })
                    .map_or(bb::AIR, |&(_, block)| block)
            };
            terrains.insert(ground, Terrain::new("pad", "minecraft:plains", at));
        }
        for (feature, measured) in &bds.features {
            if !generated::FEATURES.contains(&feature.as_str()) {
                wrong.push(format!("{feature}: we have no such feature"));
                continue;
            }
            let mut kinds: BTreeSet<&str> = bds.grounds[&measured.ground]
                .iter()
                .map(|(_, name)| name.as_str())
                .collect();
            kinds.insert("air");
            let ours = place_often(feature, measured, &terrains[&measured.ground], &kinds, 20);
            let differ = differences(measured, &ours);
            println!(
                "{feature}: ours {} BDS {}",
                figures(&ours),
                figures(measured)
            );
            let known = FEATURES_DIFFER.iter().any(|(name, _)| name == feature);
            if known && differ.is_empty() {
                mended.push(feature.clone());
            } else if !known && !differ.is_empty() {
                wrong.push(format!(
                    "{feature} on {}: {}",
                    measured.ground,
                    differ.join("; ")
                ));
            }
        }
        assert!(wrong.is_empty(), "{} differ: {wrong:#?}", wrong.len());
        assert!(mended.is_empty(), "as on BDS now: {mended:?}");
    });
}
