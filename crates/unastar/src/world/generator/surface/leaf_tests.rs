//! Surface-rule leaves that the generated chunks of the other tests do not reach, each placed
//! by the real surface system from a synthetic column.
//!
//! Leaves, conditions and blocks are read from the pinned `noise_settings/<dimension>.json`,
//! never from the generated rule. A leaf is named `<index>-<block>` as in the parity catalog:
//! its index among the block-placing leaves in rule order. Each test gives a context that
//! takes its leaf and, for every condition on the path to it, a context in which only that
//! condition fails, together with the leaf that then wins.
//!
//! Stone leaves are tested at y=0: a stone block no leaf takes becomes deepslate there, so
//! "placed stone" and "left alone" differ. No leaf here depends on steepness, and every other
//! column of the chunk is empty, so no slope exists.

use std::collections::BTreeSet;
use std::simd::f64x4;

use serde_json::Value;
use unastar_noise::features::JavaBlock;
use unastar_noise::java_biomes::JavaBiome;
use unastar_noise::{NoiseRef, NoiseSource};

use super::SurfaceSystem;
use crate::world::ChunkPos;
use crate::world::chunk::BlockStateSpace;
use crate::world::generator::JavaDimension;
use crate::world::generator::proto::DenseBlocks;

/// The seed of the native clay-band capture in `unastar_noise::surface`.
const SEED: i64 = -734287144591;
/// Local x and z of the tested column in chunk (0, 0).
const COLUMN: u8 = 8;

/// What lies over the tested block, or over the default blocks resting on it.
#[derive(Clone, Copy, Debug)]
enum Above {
    Air,
    /// This many water blocks, then air.
    Water(i32),
    /// The carver's query for dirt it exposed, under a fluid or not. It fixes the stone depth
    /// at 1 both ways and is the only way to a water height of exactly y + 1: in the column
    /// pass a fluid over a block puts the water height at y + 2 or more.
    Carved {
        fluid: bool,
    },
}

/// One surface-rule context, for a default block at height `y`.
#[derive(Clone, Copy, Debug)]
struct Context {
    dimension: JavaDimension,
    y: i32,
    biome: &'static str,
    /// Default blocks between the tested block and `above`.
    over: i32,
    /// Default blocks under the tested block, then air.
    under: i32,
    above: Above,
    /// `minecraft:surface` noise, which also sets the surface depth.
    surface: f64,
    /// Every other noise is 0 unless listed.
    noises: &'static [(&'static str, f64)],
    /// Minimum surface level minus `y`: 0 is the highest level the block is still above.
    preliminary: i32,
    /// Whether the biome is cold enough to snow at `y`; only leaf 23 asks.
    cold: bool,
}

const OVERWORLD: Context = Context {
    dimension: JavaDimension::Overworld,
    y: 0,
    biome: "minecraft:plains",
    over: 0,
    under: 1,
    above: Above::Air,
    surface: 0.0,
    noises: &[],
    preliminary: 0,
    cold: false,
};

const NETHER: Context = Context {
    dimension: JavaDimension::Nether,
    y: 31,
    biome: "minecraft:nether_wastes",
    ..OVERWORLD
};

struct Leaf {
    name: String,
    /// `None` for the badlands bands, whose block depends on the height.
    state: Option<u32>,
    conditions: Vec<Value>,
}

/// The parts of a `noise_settings` file the surface pass uses.
struct Rules {
    min_y: i32,
    height: i32,
    default_block: u32,
    leaves: Vec<Leaf>,
}

fn kind(value: &Value) -> &str {
    let kind = value["type"].as_str().expect("typed rule or condition");
    kind.strip_prefix("minecraft:").expect("vanilla type")
}

fn int(value: &Value) -> i32 {
    value.as_i64().expect("integer") as i32
}

fn flag(value: &Value) -> bool {
    value.as_bool().expect("boolean")
}

fn default_state(name: &str) -> u32 {
    let block = JavaBlock::by_name(name).unwrap_or_else(|| panic!("unknown Java block {name}"));
    u32::from(block.default_state().0)
}

fn state(value: &Value) -> u32 {
    let name = value["Name"].as_str().expect("block name");
    let mut state = JavaBlock::by_name(name)
        .unwrap_or_else(|| panic!("unknown Java block {name}"))
        .default_state();
    for (property, value) in value["Properties"].as_object().into_iter().flatten() {
        state = state.with(property, value.as_str().expect("property value"));
    }
    u32::from(state.0)
}

/// The native band colours at the heights used here, from the capture for [`SEED`] committed
/// in `unastar_noise::surface` (index `y mod 192`, with a zero band-offset noise).
fn native_band(y: i32) -> u32 {
    default_state(match y.rem_euclid(192) {
        65 | 102 => "minecraft:terracotta",
        103 => "minecraft:orange_terracotta",
        105 => "minecraft:red_terracotta",
        index => panic!("no native colour noted for band {index}"),
    })
}

fn collect_leaves(rule: &Value, conditions: &mut Vec<Value>, leaves: &mut Vec<Leaf>) {
    let (name, state) = match kind(rule) {
        "sequence" => {
            for rule in rule["sequence"].as_array().expect("rule list") {
                collect_leaves(rule, conditions, leaves);
            }
            return;
        }
        "condition" => {
            conditions.push(rule["if_true"].clone());
            collect_leaves(&rule["then_run"], conditions, leaves);
            conditions.pop();
            return;
        }
        "block" => {
            let name = rule["result_state"]["Name"].as_str().expect("block name");
            let name = name.strip_prefix("minecraft:").expect("vanilla block");
            (name, Some(state(&rule["result_state"])))
        }
        "bandlands" => ("bandlands", None),
        other => panic!("unknown surface rule {other}"),
    };
    leaves.push(Leaf {
        name: format!("{}-{name}", leaves.len()),
        state,
        conditions: conditions.clone(),
    });
}

impl Rules {
    fn read(dimension: JavaDimension) -> Self {
        let text = match dimension {
            JavaDimension::Overworld => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../unastar_noise/worldgen_data/noise_settings/overworld.json"
            )),
            JavaDimension::Nether => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../unastar_noise/worldgen_data/noise_settings/nether.json"
            )),
            JavaDimension::End => panic!("the End's only leaf is tested on generated chunks"),
        };
        let settings: Value = serde_json::from_str(text).expect("noise settings");
        let mut leaves = Vec::new();
        collect_leaves(&settings["surface_rule"], &mut Vec::new(), &mut leaves);
        Self {
            min_y: int(&settings["noise"]["min_y"]),
            height: int(&settings["noise"]["height"]),
            default_block: state(&settings["default_block"]),
            leaves,
        }
    }

    fn anchor(&self, anchor: &Value) -> i32 {
        if let Some(y) = anchor.get("absolute") {
            int(y)
        } else if let Some(offset) = anchor.get("above_bottom") {
            self.min_y + int(offset)
        } else {
            self.min_y + self.height - 1 - int(&anchor["below_top"])
        }
    }

    fn holds(&self, condition: &Value, context: &Context) -> bool {
        let depth = context.surface_depth();
        // `y_above` and `water` compare this height with a level moved by the surface depth.
        let reach = |condition: &Value| {
            let stone = if flag(&condition["add_stone_depth"]) {
                context.over + 1
            } else {
                0
            };
            context.y + stone - depth * int(&condition["surface_depth_multiplier"])
        };
        match kind(condition) {
            "not" => !self.holds(&condition["invert"], context),
            "biome" => condition["biome_is"]
                .as_array()
                .expect("biome list")
                .iter()
                .any(|biome| biome == context.biome),
            "stone_depth" => {
                let stone = match condition["surface_type"].as_str() {
                    Some("floor") => context.over + 1,
                    Some("ceiling") => context.under + 1,
                    other => panic!("unknown surface type {other:?}"),
                };
                let range = f64::from(int(&condition["secondary_depth_range"]));
                let secondary = (context.noise("minecraft:surface_secondary") + 1.0) / 2.0 * range;
                let surface = if flag(&condition["add_surface_depth"]) {
                    depth
                } else {
                    0
                };
                stone <= 1 + int(&condition["offset"]) + surface + secondary as i32
            }
            "y_above" => reach(condition) >= self.anchor(&condition["anchor"]),
            "water" => context
                .water_height()
                .is_none_or(|height| reach(condition) >= height + int(&condition["offset"])),
            "noise_threshold" => {
                let noise = context.noise(condition["noise"].as_str().expect("noise name"));
                let bound = |key: &str| condition[key].as_f64().expect("noise threshold");
                noise >= bound("min_threshold") && noise <= bound("max_threshold")
            }
            "vertical_gradient" => {
                let certain = context.y <= self.anchor(&condition["true_at_and_below"]);
                assert!(
                    certain || context.y >= self.anchor(&condition["false_at_and_above"]),
                    "the gradient is random at y={}",
                    context.y
                );
                certain
            }
            "steep" => false,
            "hole" => depth <= 0,
            "above_preliminary_surface" => context.preliminary <= 0,
            "temperature" => context.cold,
            other => panic!("unknown surface condition {other}"),
        }
    }

    /// Indices of the conditions of `leaf` that `context` fails.
    fn failing(&self, leaf: usize, context: &Context) -> Vec<usize> {
        let conditions = &self.leaves[leaf].conditions;
        (0..conditions.len())
            .filter(|&index| !self.holds(&conditions[index], context))
            .collect()
    }

    /// Name and block of the first leaf that matches, or `default` and the untouched block.
    fn outcome(&self, context: &Context, without: Option<usize>) -> (&str, u32) {
        (0..self.leaves.len())
            .find(|&leaf| Some(leaf) != without && self.failing(leaf, context).is_empty())
            .map_or(("default", self.default_block), |leaf| {
                let leaf = &self.leaves[leaf];
                let block = leaf.state.unwrap_or_else(|| native_band(context.y));
                (leaf.name.as_str(), block)
            })
    }
}

impl Context {
    fn noise(&self, name: &str) -> f64 {
        if name == "minecraft:surface" {
            return self.surface;
        }
        let listed = self.noises.iter().find(|(noise, _)| *noise == name);
        listed.map_or(0.0, |(_, value)| *value)
    }

    /// `(int)(surface * 2.75 + 3 + random * 0.25)`, where the random part must not matter.
    fn surface_depth(&self) -> i32 {
        let least = self.surface * 2.75 + 3.0;
        assert_eq!(
            least as i32,
            (least + 0.25) as i32,
            "the surface depth is random"
        );
        least as i32
    }

    /// One above the topmost fluid block over the tested block.
    fn water_height(&self) -> Option<i32> {
        match self.above {
            Above::Air | Above::Carved { fluid: false } => None,
            Above::Water(depth) => Some(self.y + self.over + depth + 1),
            Above::Carved { fluid: true } => Some(self.y + 1),
        }
    }

    /// The tested block after the real surface system ran.
    fn place(&self, default_block: u32) -> u32 {
        let system = SurfaceSystem::new(SEED, self.dimension);
        let mut chunk = DenseBlocks::filled_with_bounds(
            BlockStateSpace::Java.air(),
            BlockStateSpace::Java,
            self.dimension.block_bounds(),
        );
        let pos = ChunkPos::new(0, 0);
        // The minimum surface level is this level plus the surface depth minus 8.
        let corners = [f64::from(self.y + self.preliminary + 8 - self.surface_depth()); 4];
        let biome = JavaBiome::from_name(self.biome).expect("Java biome");
        let mut biome_at = |_: i32, _: i32, _: i32| biome;

        let water = match self.above {
            Above::Air => 0,
            Above::Water(depth) => depth,
            Above::Carved { fluid } => {
                assert_eq!((self.over, self.under), (0, 0), "the carver fixes both");
                let (x, z) = (i32::from(COLUMN), i32::from(COLUMN));
                return system
                    .top_material(
                        &chunk,
                        pos,
                        self,
                        corners,
                        &mut biome_at,
                        x,
                        self.y,
                        z,
                        fluid,
                    )
                    .unwrap_or(default_block);
            }
        };
        let top = self.y + self.over;
        for y in self.y - self.under..=top {
            chunk.set_block(COLUMN, y as i16, COLUMN, default_block);
        }
        for y in top + 1..=top + water {
            chunk.set_block(COLUMN, y as i16, COLUMN, default_state("minecraft:water"));
        }
        system.build_surface(&mut chunk, pos, self, corners, &mut biome_at);
        chunk.get_block(COLUMN, self.y as i16, COLUMN)
    }
}

/// The context's noises, constant over the world.
impl NoiseSource for Context {
    const NATIVE_JAVA: bool = true;

    fn sample_beardifier(&self, _: i32, _: i32, _: i32) -> f64 {
        unreachable!("not read by the surface pass")
    }

    fn sample(&self, noise: NoiseRef, _: f64, _: f64, _: f64) -> f64 {
        self.noise(noise.params().name)
    }

    fn sample_4(&self, _: NoiseRef, _: f64x4, _: f64x4, _: f64x4) -> f64x4 {
        unreachable!("not read by the surface pass")
    }

    fn sample_end_islands(&self, _: i32, _: i32) -> f64 {
        unreachable!("not read by the surface pass")
    }

    fn sample_blended_noise(
        &self,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
    ) -> f64 {
        unreachable!("not read by the surface pass")
    }

    fn sample_blended_noise_4(
        &self,
        _: f64,
        _: f64x4,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
    ) -> f64x4 {
        unreachable!("not read by the surface pass")
    }
}

#[must_use = "finish with `every_condition_missed`"]
struct LeafTest {
    rules: Rules,
    leaf: usize,
    missed: BTreeSet<usize>,
}

impl LeafTest {
    fn new(name: &str, base: Context) -> Self {
        Self::find(name, base.dimension).takes(base)
    }

    fn find(name: &str, dimension: JavaDimension) -> Self {
        let rules = Rules::read(dimension);
        let leaf = rules.leaves.iter().position(|leaf| leaf.name == name);
        Self {
            leaf: leaf.unwrap_or_else(|| panic!("no surface leaf {name}")),
            rules,
            missed: BTreeSet::new(),
        }
    }

    fn block(&self) -> u32 {
        self.rules.leaves[self.leaf].state.expect("fixed block")
    }

    /// `outcome` wins under the data's rules, and the surface system places its block.
    fn places(&self, context: &Context, outcome: &str) -> u32 {
        let (name, block) = self.rules.outcome(context, None);
        assert_eq!(name, outcome, "{context:?}");
        let placed = context.place(self.rules.default_block);
        assert_eq!(placed, block, "{outcome} not placed in {context:?}");
        placed
    }

    /// The leaf places its block, which no later leaf would have placed here.
    fn takes(self, context: Context) -> Self {
        self.places(&context, &self.rules.leaves[self.leaf].name);
        let (next, block) = self.rules.outcome(&context, Some(self.leaf));
        assert_ne!(block, self.block(), "{next} hides the leaf in {context:?}");
        self
    }

    /// The leaf places its block, but `twin` would place the same one if the leaf were gone.
    fn takes_before_twin(self, context: Context, twin: &str) -> Self {
        self.places(&context, &self.rules.leaves[self.leaf].name);
        let next = self.rules.outcome(&context, Some(self.leaf));
        assert_eq!(next, (twin, self.block()), "{context:?}");
        self
    }

    fn miss(&mut self, context: &Context, outcome: &str, conditions: usize) -> u32 {
        let failing = self.rules.failing(self.leaf, context);
        assert_eq!(failing.len(), conditions, "{failing:?} fail in {context:?}");
        self.missed.extend(failing);
        self.places(context, outcome)
    }

    /// Exactly one condition of the leaf fails, and `outcome` places another block.
    fn misses(mut self, context: Context, outcome: &str) -> Self {
        let block = self.miss(&context, outcome, 1);
        assert_ne!(block, self.block(), "{outcome} hides the miss");
        self
    }

    /// As [`Self::misses`] for two conditions, the first of which cannot fail without the other.
    fn misses_both(mut self, context: Context, outcome: &str) -> Self {
        let block = self.miss(&context, outcome, 2);
        assert_ne!(block, self.block(), "{outcome} hides the miss");
        self
    }

    /// Exactly one condition fails, but `outcome` places the leaf's own block, as some later
    /// leaf does in every such context: the data says the leaf is not taken, the block cannot.
    fn misses_unseen(mut self, context: Context, outcome: &str) -> Self {
        let block = self.miss(&context, outcome, 1);
        assert_eq!(block, self.block(), "the miss shows: use `misses`");
        self
    }

    /// Every condition of the leaf holds, but the earlier leaf `outcome` wins.
    fn yields(self, context: Context, outcome: &str) -> Self {
        let failing = self.rules.failing(self.leaf, &context);
        assert!(failing.is_empty(), "{failing:?} fail in {context:?}");
        let block = self.places(&context, outcome);
        assert_ne!(block, self.block(), "{outcome} hides the leaf");
        self
    }

    fn every_condition_missed(self) {
        let conditions = 0..self.rules.leaves[self.leaf].conditions.len();
        assert!(
            self.missed.iter().copied().eq(conditions),
            "only conditions {:?} have a near miss",
            self.missed
        );
    }
}

#[test]
#[rustfmt::skip]
fn overworld_2_coarse_dirt() {
    // Surface depth 3 puts the lowest height at 97 + 2 * 3.
    let base = Context {
        biome: "minecraft:wooded_badlands",
        y: 103,
        ..OVERWORLD
    };
    LeafTest::new("2-coarse_dirt", base)
        .takes(Context { surface: 0.1818, ..base })
        .takes(Context { surface: -0.1818, ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { over: 1, ..base }, "20-bandlands")
        .misses(Context { biome: "minecraft:badlands", ..base }, "10-terracotta")
        .misses(Context { y: 102, ..base }, "10-terracotta")
        .misses(Context { surface: 0.1819, ..base }, "4-grass_block")
        .misses(Context { surface: -0.1819, ..base }, "4-grass_block")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_3_coarse_dirt() {
    // Surface depth 4 up to about 0.63, and 5 at the upper threshold: 97 + 2 * 4 and 97 + 2 * 5.
    let base = Context {
        biome: "minecraft:wooded_badlands",
        y: 105,
        surface: 0.6,
        ..OVERWORLD
    };
    LeafTest::new("3-coarse_dirt", base)
        .takes(Context { surface: 0.5454, ..base })
        .takes(Context { surface: 0.909, y: 107, ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { over: 1, ..base }, "20-bandlands")
        .misses(Context { biome: "minecraft:badlands", ..base }, "11-terracotta")
        .misses(Context { y: 104, ..base }, "11-terracotta")
        .misses(Context { surface: 0.5453, ..base }, "4-grass_block")
        .misses(Context { surface: 0.9091, y: 107, ..base }, "4-grass_block")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_5_dirt() {
    let base = Context {
        biome: "minecraft:wooded_badlands",
        y: 103,
        surface: 0.2,
        above: Above::Water(1),
        ..OVERWORLD
    };
    LeafTest::new("5-dirt", base)
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { over: 1, ..base }, "20-bandlands")
        .misses(Context { biome: "minecraft:badlands", ..base }, "12-bandlands")
        .misses(Context { y: 102, ..base }, "12-bandlands")
        .yields(Context { above: Above::Air, ..base }, "4-grass_block")
        .yields(Context { surface: 0.1818, ..base }, "2-coarse_dirt")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_8_orange_terracotta() {
    let base = Context {
        biome: "minecraft:badlands",
        y: 256,
        ..OVERWORLD
    };
    LeafTest::new("8-orange_terracotta", base)
        .takes(Context { biome: "minecraft:eroded_badlands", ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        // The band at 256 is orange as well, so this miss is one block higher.
        .misses(Context { over: 1, y: 257, ..base }, "20-bandlands")
        .misses(Context { y: 255, ..base }, "10-terracotta")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_13_red_sandstone() {
    let base = Context {
        biome: "minecraft:badlands",
        y: 40,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("13-red_sandstone", base)
        .takes(Context { biome: "minecraft:eroded_badlands", ..base })
        .takes(Context { biome: "minecraft:wooded_badlands", ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        .misses(Context { over: 1, ..base }, "21-white_terracotta")
        .misses(Context { above: Above::Water(1), ..base }, "15-orange_terracotta")
        .misses(Context { under: 1, ..base }, "14-red_sand")
        .every_condition_missed();
}

/// A surface depth of 0 (Java's `hole`), which the leaves after 15 need in badlands.
const HOLE: f64 = -1.0;

#[test]
#[rustfmt::skip]
fn overworld_16_white_terracotta() {
    let base = Context {
        biome: "minecraft:badlands",
        y: 40,
        surface: HOLE,
        above: Above::Water(6),
        ..OVERWORLD
    };
    LeafTest::new("16-white_terracotta", base)
        .takes(Context { above: Above::Water(1), ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { biome: "minecraft:plains", ..base }, "93-dirt")
        .misses(Context { over: 1, ..base }, "default")
        .misses(Context { above: Above::Water(7), ..base }, "18-gravel")
        .yields(Context { surface: 0.0, ..base }, "15-orange_terracotta")
        .yields(Context { above: Above::Air, ..base }, "14-red_sand")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_17_stone() {
    let base = Context {
        biome: "minecraft:badlands",
        surface: HOLE,
        above: Above::Water(7),
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("17-stone", base)
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { biome: "minecraft:warm_ocean", ..base }, "97-sandstone")
        .misses(Context { over: 1, ..base }, "101-deepslate")
        .misses(Context { under: 1, ..base }, "18-gravel")
        .yields(Context { above: Above::Water(6), ..base }, "16-white_terracotta")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_18_gravel() {
    let base = Context {
        biome: "minecraft:badlands",
        surface: HOLE,
        above: Above::Water(7),
        ..OVERWORLD
    };
    LeafTest::find("18-gravel", base.dimension)
        .takes_before_twin(base, "100-gravel")
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { biome: "minecraft:warm_ocean", ..base }, "98-sand")
        .misses(Context { over: 1, ..base }, "101-deepslate")
        .yields(Context { under: 0, ..base }, "17-stone")
        .yields(Context { above: Above::Water(6), ..base }, "16-white_terracotta")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_22_air() {
    let base = Context {
        biome: "minecraft:deep_frozen_ocean",
        y: 40,
        surface: HOLE,
        ..OVERWORLD
    };
    LeafTest::new("22-air", base)
        .takes(Context { biome: "minecraft:frozen_ocean", y: 140, cold: true, ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { over: 1, ..base }, "default")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        .misses(Context { surface: 0.0, ..base }, "61-grass_block")
        .misses(Context { above: Above::Carved { fluid: true }, under: 0, ..base }, "24-water")
        // One block of water fails the leaf's looser water condition and its stricter one.
        .misses_both(Context { above: Above::Water(1), ..base }, "63-water")
        .every_condition_missed();
}

/// Frozen ocean at y=140 is cold in every column: its temperature there is at most the 0.2 of
/// its warm patches minus (140 - 80 - 8) * 0.00125, below the 0.15 limit.
const COLD_OCEAN: Context = Context {
    biome: "minecraft:frozen_ocean",
    y: 140,
    cold: true,
    surface: HOLE,
    above: Above::Carved { fluid: true },
    under: 0,
    ..OVERWORLD
};

/// Deep frozen ocean at y=60 is never cold: its temperature is 0.5, or 0.2 in patches.
const MILD_OCEAN: Context = Context {
    biome: "minecraft:deep_frozen_ocean",
    y: 60,
    cold: false,
    ..COLD_OCEAN
};

#[test]
#[rustfmt::skip]
fn overworld_23_ice() {
    let base = COLD_OCEAN;
    LeafTest::new("23-ice", base)
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { above: Above::Air, over: 1, ..base }, "default")
        .misses(Context { above: Above::Water(1), ..base }, "63-water")
        // As cold as the ocean, so only the biome differs.
        .misses(Context { biome: "minecraft:snowy_plains", ..base }, "62-dirt")
        .misses(Context { surface: 0.0, ..base }, "62-dirt")
        .misses(MILD_OCEAN, "24-water")
        .yields(Context { above: Above::Carved { fluid: false }, ..base }, "22-air")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_24_water() {
    let base = MILD_OCEAN;
    LeafTest::new("24-water", base)
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { above: Above::Air, over: 1, ..base }, "default")
        // Shallower water would be taken by leaf 63, which also places water.
        .misses(Context { above: Above::Water(7), under: 1, ..base }, "100-gravel")
        .misses(Context { biome: "minecraft:plains", ..base }, "62-dirt")
        .misses(Context { surface: 0.0, ..base }, "62-dirt")
        .yields(COLD_OCEAN, "23-ice")
        .yields(Context { above: Above::Carved { fluid: false }, ..base }, "22-air")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_36_calcite() {
    // Leaf 74 places calcite too, down to the surface depth: a depth of 0 keeps it away.
    let base = Context {
        biome: "minecraft:stony_peaks",
        y: 100,
        surface: HOLE,
        ..OVERWORLD
    };
    LeafTest::new("36-calcite", base)
        .takes(Context { noises: &[("minecraft:calcite", 0.0125)], ..base })
        .takes(Context { noises: &[("minecraft:calcite", -0.0125)], ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { over: 1, ..base }, "default")
        .misses(Context { above: Above::Water(7), ..base }, "100-gravel")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        .misses(Context { noises: &[("minecraft:calcite", 0.0126)], ..base }, "37-stone")
        .misses(Context { noises: &[("minecraft:calcite", -0.0126)], ..base }, "37-stone")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_38_stone() {
    let base = Context {
        biome: "minecraft:stony_shore",
        surface: HOLE,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("38-stone", base)
        .takes(Context { noises: &[("minecraft:gravel", 0.05)], ..base })
        .takes(Context { noises: &[("minecraft:gravel", -0.05)], ..base })
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { over: 1, ..base }, "101-deepslate")
        .misses_unseen(Context { above: Above::Water(1), ..base }, "76-stone")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        .misses_unseen(Context { noises: &[("minecraft:gravel", 0.051)], ..base }, "40-stone")
        .misses(Context { under: 1, ..base }, "39-gravel")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_49_stone() {
    let base = Context {
        biome: "minecraft:windswept_gravelly_hills",
        surface: 0.25,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("49-stone", base)
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        // Down to the surface depth of 3, leaf 86 places stone too.
        .misses(Context { over: 4, ..base }, "101-deepslate")
        .misses_unseen(Context { above: Above::Water(1), ..base }, "86-stone")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        .misses_unseen(Context { surface: 0.242, ..base }, "51-stone")
        .misses(Context { surface: 0.0, ..base }, "52-grass_block")
        .misses(Context { under: 1, ..base }, "50-gravel")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_53_dirt() {
    let base = Context {
        biome: "minecraft:windswept_gravelly_hills",
        y: 40,
        above: Above::Carved { fluid: true },
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("53-dirt", base)
        .takes(Context { surface: -0.12, ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { above: Above::Air, over: 4, ..base }, "default")
        // Shallower water would be taken by leaf 89, which also places dirt.
        .misses(Context { above: Above::Water(10), under: 1, ..base }, "100-gravel")
        .misses(Context { biome: "minecraft:desert", ..base }, "44-sandstone")
        .misses(Context { surface: -0.122, ..base }, "54-stone")
        .yields(Context { surface: 0.122, ..base }, "51-stone")
        .yields(Context { above: Above::Carved { fluid: false }, ..base }, "52-grass_block")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_54_stone() {
    let base = Context {
        biome: "minecraft:windswept_gravelly_hills",
        surface: -0.2,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("54-stone", base)
        .takes(Context { surface: -0.122, ..base })
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        // Down to the surface depth of 2, leaf 90 places stone too.
        .misses(Context { over: 3, ..base }, "101-deepslate")
        .misses_unseen(Context { above: Above::Water(1), ..base }, "90-stone")
        .misses(Context { biome: "minecraft:plains", ..base }, "61-grass_block")
        .misses(Context { under: 1, ..base }, "55-gravel")
        .yields(Context { surface: -0.12, ..base }, "52-grass_block")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_63_water() {
    let base = Context {
        biome: "minecraft:frozen_ocean",
        y: 40,
        surface: HOLE,
        above: Above::Water(6),
        ..OVERWORLD
    };
    LeafTest::new("63-water", base)
        .takes(Context { above: Above::Water(1), ..base })
        .takes(Context { biome: "minecraft:deep_frozen_ocean", ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { above: Above::Water(7), ..base }, "100-gravel")
        .misses(Context { over: 1, ..base }, "default")
        .misses(Context { biome: "minecraft:plains", ..base }, "93-dirt")
        .misses(Context { surface: 0.0, ..base }, "93-dirt")
        .yields(Context { above: Above::Air, ..base }, "22-air")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_74_calcite() {
    // The deepest block the surface depth of 3 still covers.
    let base = Context {
        biome: "minecraft:stony_peaks",
        y: 100,
        over: 3,
        ..OVERWORLD
    };
    LeafTest::new("74-calcite", base)
        .takes(Context { above: Above::Water(9), ..base })
        .takes(Context { noises: &[("minecraft:calcite", 0.0125)], ..base })
        .takes(Context { noises: &[("minecraft:calcite", -0.0125)], ..base })
        .misses(Context { preliminary: 1, ..base }, "default")
        .misses(Context { above: Above::Water(10), ..base }, "default")
        .misses(Context { over: 4, ..base }, "default")
        .misses(Context { biome: "minecraft:plains", ..base }, "93-dirt")
        .misses(Context { noises: &[("minecraft:calcite", 0.0126)], ..base }, "75-stone")
        .misses(Context { noises: &[("minecraft:calcite", -0.0126)], ..base }, "75-stone")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_76_stone() {
    let base = Context {
        biome: "minecraft:stony_shore",
        over: 3,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("76-stone", base)
        .takes(Context { above: Above::Water(9), ..base })
        .takes(Context { noises: &[("minecraft:gravel", 0.05)], ..base })
        .takes(Context { noises: &[("minecraft:gravel", -0.05)], ..base })
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { above: Above::Water(10), ..base }, "101-deepslate")
        .misses(Context { over: 4, ..base }, "101-deepslate")
        .misses(Context { biome: "minecraft:plains", ..base }, "93-dirt")
        .misses_unseen(Context { noises: &[("minecraft:gravel", 0.051)], ..base }, "78-stone")
        .misses(Context { under: 1, ..base }, "77-gravel")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_86_stone() {
    let base = Context {
        biome: "minecraft:windswept_gravelly_hills",
        surface: 0.25,
        over: 3,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("86-stone", base)
        .takes(Context { above: Above::Water(9), ..base })
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { above: Above::Water(10), ..base }, "101-deepslate")
        .misses(Context { over: 4, ..base }, "101-deepslate")
        .misses(Context { biome: "minecraft:plains", ..base }, "93-dirt")
        .misses_unseen(Context { surface: 0.242, ..base }, "88-stone")
        .misses(Context { surface: 0.0, ..base }, "89-dirt")
        .misses(Context { under: 1, ..base }, "87-gravel")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_90_stone() {
    // The deepest block the surface depth of 2 still covers.
    let base = Context {
        biome: "minecraft:windswept_gravelly_hills",
        surface: -0.2,
        over: 2,
        under: 0,
        ..OVERWORLD
    };
    LeafTest::new("90-stone", base)
        .takes(Context { above: Above::Water(8), ..base })
        .takes(Context { surface: -0.122, ..base })
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { above: Above::Water(9), ..base }, "101-deepslate")
        .misses(Context { over: 3, ..base }, "101-deepslate")
        .misses(Context { biome: "minecraft:plains", ..base }, "93-dirt")
        .misses(Context { under: 1, ..base }, "91-gravel")
        .yields(Context { surface: -0.12, ..base }, "89-dirt")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn overworld_96_stone() {
    // Too deep under water for leaves 25-28 and 64-67.
    let base = Context {
        biome: "minecraft:frozen_peaks",
        above: Above::Water(10),
        ..OVERWORLD
    };
    LeafTest::new("96-stone", base)
        .takes(Context { biome: "minecraft:jagged_peaks", ..base })
        .misses(Context { preliminary: 1, ..base }, "101-deepslate")
        .misses(Context { over: 1, ..base }, "101-deepslate")
        .misses(Context { biome: "minecraft:plains", ..base }, "100-gravel")
        .yields(Context { above: Above::Water(9), ..base }, "65-packed_ice")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn nether_13_warped_wart_block() {
    let base = Context {
        biome: "minecraft:warped_forest",
        noises: &[("minecraft:nether_wart", 1.17)],
        ..NETHER
    };
    LeafTest::new("13-warped_wart_block", base)
        .takes(Context {
            noises: &[("minecraft:nether_wart", 1.17), ("minecraft:netherrack", 0.539)],
            ..base
        })
        .misses(Context { over: 1, ..base }, "21-netherrack")
        .misses(Context { biome: "minecraft:crimson_forest", ..base }, "15-nether_wart_block")
        .misses(Context {
            noises: &[("minecraft:nether_wart", 1.17), ("minecraft:netherrack", 0.54)],
            ..base
        }, "21-netherrack")
        .misses(Context { y: 30, ..base }, "21-netherrack")
        .misses(Context { noises: &[("minecraft:nether_wart", 1.169)], ..base }, "14-warped_nylium")
        .every_condition_missed();
}

#[test]
#[rustfmt::skip]
fn nether_15_nether_wart_block() {
    let base = Context {
        biome: "minecraft:crimson_forest",
        noises: &[("minecraft:nether_wart", 1.17)],
        ..NETHER
    };
    LeafTest::new("15-nether_wart_block", base)
        .takes(Context {
            noises: &[("minecraft:nether_wart", 1.17), ("minecraft:netherrack", 0.539)],
            ..base
        })
        .misses(Context { over: 1, ..base }, "21-netherrack")
        .misses(Context { biome: "minecraft:warped_forest", ..base }, "13-warped_wart_block")
        .misses(Context {
            noises: &[("minecraft:nether_wart", 1.17), ("minecraft:netherrack", 0.54)],
            ..base
        }, "21-netherrack")
        .misses(Context { y: 30, ..base }, "21-netherrack")
        .misses(Context { noises: &[("minecraft:nether_wart", 1.169)], ..base }, "16-crimson_nylium")
        .every_condition_missed();
}
