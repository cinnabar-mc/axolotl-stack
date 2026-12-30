//! Random block ticks, as BDS 1.26.51 gives them (measured with the
//! random tick fields of `tools/bds-sweep/random_ticks.py`,
//! `crates/unastar-data/data/measured/random_ticks/`; the tests compare
//! unastar's fields with BDS's by chi-square).
//!
//! - Every game tick a ticking chunk gets `randomtickspeed` times
//!   [`picks`] random positions, spread evenly from the bottom of the world up to
//!   its highest sub-chunk that holds a block (`technical/random_ticks.json`,
//!   ten heights): a block gets `randomtickspeed / 2048` random ticks a game tick
//!   where nothing stands higher than y -49 and up to a quarter more elsewhere,
//!   so what is built above a farm changes how fast it grows.
//! - Crops (wheat, carrots, potatoes, beetroots) grow one stage with
//!   chance `1 / (floor(25 / f) + 1)`, `f` counting the farmland under
//!   them and their neighbours (3 moist, 1 dry; a quarter for the eight
//!   around) and halved when the same crop stands on both axes or on a
//!   diagonal. Beetroots grow as fast as wheat.
//! - Sugar cane ages one step per random tick on the top block of a column
//!   under three tall and grows a block at age 15.
//! - Farmland away from water (four blocks around, the same level or one
//!   up) loses one moisture step per random tick and turns to dirt at 0
//!   unless a crop stands on it; near water it is moist (7).
//! - Grass spreads to dirt (four tries in a 3 x 5 x 3 box) where the block
//!   above lets light through; mycelium by the same rule (not measured).
//! - Leaves waiting for their update (`update_bit`, not persistent) with
//!   no log near them decay; with a log near they stop waiting.
//! - Farmland the rain falls on is moist too.
//! - Ice and snow layers melt by block light (`world::weather::ground`); lava
//!   sets fires and fire that lost its tick gets a new one ([`super::fire`]).
//! - Copper oxidises one stage with chance 0.0569 x (the share of nearby
//!   copper that is not younger)^2 (x 0.75 for fresh copper); copper
//!   younger nearby holds it back.
//! - Lit redstone ore goes dark (not measured: public references).
//! - A dried ghast takes in water ([`super::dried_ghast`]).
//! - Turtle eggs crack and hatch, frog spawn hatches ([`super::eggs`]).
//! - Every other plant grows by [`super::growth`].
//!
//! Crops grow and grass spreads only in light ([`CROP_MIN_LIGHT`],
//! [`GRASS_SPREAD_MIN_LIGHT`]), by the light of the hour: not under the night
//! sky alone.

use std::ops::Range;
use std::sync::LazyLock;

use bevy_ecs::prelude::{Mut, Resource, World};
use glam::IVec3;
use rand::Rng;
use rustc_hash::FxHashMap;

use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::blocks::together::together;
use crate::server::game::chunk_work::{Column, column_of};
use crate::world::chunk::{Chunk, ChunkRevision};
use crate::world::ecs::{ChunkData, ChunkManager, ChunkStateFlags, by_itself};

/// Random picks a chunk gets in a game tick for each step of `randomtickspeed`,
/// its highest sub-chunk with a block being the `sections`th from the bottom (BDS
/// 1.26.51: 2, 5, 7, 10, 12, 15, 20, 27, 40 and 57 for 1 to 23 of them).
pub(crate) const fn picks(sections: u32) -> u32 {
    sections * 5 / 2
}

/// Most random picks a chunk gets in a game tick for each of its sub-chunks: as
/// many as one has cells. A safety cap, not a measured rule: how BDS handles a huge
/// `randomtickspeed` is not measured, and without the cap
/// `/gamerule randomtickspeed 2147483647` stalls the tick.
const MAX_PICKS: u32 = 16 * 16 * 16;

/// Most trees random ticks try to grow in a game tick, all chunks together,
/// whether they fit or not. The other saplings stay and try again at a later
/// random tick, when the chunks may come in another order. A safety cap of ours: at `randomtickspeed` 1 it takes some
/// 57,000 ready saplings to reach it, at 4096 a small tree farm.
pub(super) const TREES_PER_TICK: u32 = 4;

/// Least light a crop needs at its own block to grow, now
/// ([`LitTarget::light_now`]). Measured on BDS 1.26.51 with wheat: in a closed
/// cell it grows at a block light of 9 and not at 8, under the open sky at noon
/// (8 of 8 cells) and not at midnight (0 of 8).
pub(super) const CROP_MIN_LIGHT: u8 = 9;
/// Least light a grass block needs above it to spread; the dirt it spreads to
/// needs none (BDS 1.26.51, `measured/light/`: at a block light of 9 and not at
/// 8, onto dirt with 0 above it; under the open sky until dusk leaves it less
/// than 9, not at midnight).
const GRASS_SPREAD_MIN_LIGHT: u8 = 9;

/// A world random ticks run in: one that also knows its light.
pub(crate) trait LitTarget: UpdateTarget {
    /// The brighter of the block light at `pos` and its sky light by day,
    /// whatever the hour.
    #[cfg(feature = "java-data")]
    fn light_at(&self, pos: IVec3) -> u8;

    /// The brighter light at the current time of day.
    fn light_now(&self, pos: IVec3) -> u8;

    /// Whether a random tick may try to grow a tree: `true` uses up one of the
    /// game tick's [`TREES_PER_TICK`]. Only the live world counts them.
    fn try_tree(&mut self) -> bool {
        true
    }

    /// Whether the block at `pos` has an actor, which may hold items.
    fn has_actor(&self, _pos: IVec3) -> bool {
        false
    }

    /// Whether rain falls on `pos`.
    fn rained_on(&self, _pos: IVec3) -> bool {
        false
    }

    /// The block at `pos` became a full one under who stands on it.
    fn raised(&mut self, _pos: IVec3) {}

    /// Put `bees` new bees into the nest just hung at `pos`.
    fn house_bees(&mut self, _pos: IVec3, _bees: usize) {}

    /// The random tick of a [`Rule::World`] block: one that needs more of the
    /// world than its blocks and light.
    fn world_tick(&mut self, _pos: IVec3, _state: u32, _rng: &mut impl Rng) {}

    /// The sub-chunks over `origin`, a bit each from it up, that may hold a block a
    /// random tick acts on.
    fn lively(&mut self, _origin: IVec3) -> u32 {
        u32::MAX
    }
}

/// What a block does on a random tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    None,
    Crop,
    Cane,
    Farmland,
    Grass,
    Leaves,
    /// Copper of age 0-2 and the state it oxidises to.
    Copper {
        age: u8,
        next: u32,
    },
    /// Oxidised copper: counts as age 3 for its neighbours.
    Oxidised,
    /// Ice, frosted ice, snow layers, fire, lava, eggs, the dried ghast, portals and
    /// the blocks of [`super::nature`] ([`LitTarget::world_tick`]).
    World,
    /// Lit redstone ore and the dark ore it goes back to.
    LitOre {
        dark: u32,
    },
    /// A plant of [`super::growth`].
    Growth(super::growth::Kind),
}

impl Rule {
    /// Whether a random tick can do something to the block.
    fn acts(self) -> bool {
        !matches!(self, Self::None | Self::Oxidised)
    }
}

struct Rules {
    rules: Vec<Rule>,
}

const CROPS: &[&str] = &[
    "minecraft:wheat",
    "minecraft:carrots",
    "minecraft:potatoes",
    "minecraft:beetroot",
];

impl Rules {
    fn build(registry: &BlockRegistry) -> Self {
        let mut rules = Vec::new();
        for entry in registry.iter() {
            let id = entry.string_id.as_str();
            for state in entry.min_state_id..=entry.max_state_id {
                let index = state as usize;
                if rules.len() <= index {
                    rules.resize(index + 1, Rule::None);
                }
                rules[index] = if CROPS.contains(&id) {
                    Rule::Crop
                } else {
                    match id {
                        "minecraft:reeds" => Rule::Cane,
                        "minecraft:farmland" => Rule::Farmland,
                        "minecraft:grass_block" | "minecraft:mycelium" => Rule::Grass,
                        "minecraft:ice"
                        | "minecraft:frosted_ice"
                        | "minecraft:snow_layer"
                        | "minecraft:fire"
                        | "minecraft:lava"
                        | "minecraft:flowing_lava"
                        | "minecraft:dried_ghast"
                        | "minecraft:portal"
                        | "minecraft:turtle_egg"
                        | "minecraft:daylight_detector"
                        | "minecraft:daylight_detector_inverted"
                        | "minecraft:potent_sulfur"
                        | "minecraft:open_eyeblossom"
                        | "minecraft:closed_eyeblossom"
                        | "minecraft:pointed_dripstone"
                        | "minecraft:frog_spawn" => Rule::World,
                        "minecraft:lit_redstone_ore" | "minecraft:lit_deepslate_redstone_ore" => {
                            registry
                                .default_state_id_by_name(&id.replacen("lit_", "", 1))
                                .map_or(Rule::None, |dark| Rule::LitOre { dark })
                        }
                        _ if id.ends_with("_leaves")
                            || id == "minecraft:azalea_leaves_flowered" =>
                        {
                            Rule::Leaves
                        }
                        _ => match super::copper::age(entry.id) {
                            Some(super::copper::OXIDISED) => Rule::Oxidised,
                            Some(age) => super::copper::older(entry.id)
                                .and_then(|older| registry.get(older))
                                .map_or(Rule::None, |older| Rule::Copper {
                                    age,
                                    next: older.state_like(entry, state),
                                }),
                            None => super::growth::kind(entry).map_or(Rule::None, Rule::Growth),
                        },
                    }
                };
            }
        }
        Self { rules }
    }

    fn get(&self, state: u32) -> Rule {
        self.rules
            .get(state as usize)
            .copied()
            .unwrap_or(Rule::None)
    }
}

/// The rules for `registry`: `None` unless it has the vanilla blocks the rules
/// are built for under their own numbers. The blocks of packs come after those
/// and have no rule.
fn rules(registry: &BlockRegistry) -> Option<&'static Rules> {
    static VANILLA: LazyLock<Rules> = LazyLock::new(|| Rules::build(BlockRegistry::vanilla()));
    registry.has_vanilla().then(|| &*VANILLA)
}

pub(super) fn entry(blocks: &impl BlockSource, state: u32) -> Option<&BlockEntry> {
    blocks.registry().get_by_runtime_id(state)
}

pub(super) fn int(blocks: &impl BlockSource, state: u32, property: &str) -> Option<i32> {
    match entry(blocks, state)?.state_value(state, property)? {
        StateValue::Int(value) => Some(value),
        _ => None,
    }
}

pub(super) fn byte(blocks: &impl BlockSource, state: u32, property: &str) -> Option<bool> {
    match entry(blocks, state)?.state_value(state, property)? {
        StateValue::Byte(value) => Some(value != 0),
        _ => None,
    }
}

pub(super) fn with(
    blocks: &impl BlockSource,
    state: u32,
    property: &str,
    value: StateValue,
) -> u32 {
    entry(blocks, state)
        .and_then(|entry| entry.with_state_value(state, property, value))
        .unwrap_or(state)
}

fn named(blocks: &impl BlockSource, pos: IVec3) -> Option<&str> {
    let state = blocks.block_at(pos)?;
    entry(blocks, state).map(|entry| entry.string_id.as_str())
}

/// The block type at `pos`.
pub(super) fn block_id(blocks: &impl BlockSource, pos: IVec3) -> Option<BlockId> {
    blocks.registry().block_id(blocks.block_at(pos)?)
}

fn default_state(blocks: &impl BlockSource, name: &str) -> Option<u32> {
    blocks.registry().default_state_id_by_name(name)
}

pub(super) fn set<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) {
    world.write(pos, state);
    world.settle(pos);
}

/// Give the block at `pos` (state `state`) one random tick.
pub(crate) fn random_tick<T: LitTarget>(world: &mut T, pos: IVec3, state: u32, rng: &mut impl Rng) {
    let Some(rules) = rules(world.registry()) else {
        return;
    };
    match rules.get(state) {
        Rule::None | Rule::Oxidised => {}
        Rule::Crop => crop(world, pos, state, rng),
        Rule::Cane => column(world, pos, state),
        Rule::Farmland => farmland(world, pos, state),
        Rule::Grass => grass(world, pos, rng),
        Rule::Leaves => leaves(world, pos, state),
        Rule::Copper { age, next } => copper(world, pos, age, next, rng),
        Rule::World => world.world_tick(pos, state, rng),
        Rule::LitOre { dark } => set(world, pos, dark),
        Rule::Growth(kind) => super::growth::tick(world, pos, state, kind, rng),
    }
}

/// The growth factor of the crop at `pos` (see the module docs).
pub(super) fn growth_speed(world: &impl BlockSource, pos: IVec3, crop: BlockId) -> f32 {
    let mut f = 1.0f32;
    let below = pos - IVec3::Y;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let soil = below + IVec3::new(dx, 0, dz);
            let mut g = 0.0f32;
            if let Some(state) = world.block_at(soil)
                && block_id(world, soil) == Some(BlockId::FARMLAND)
            {
                g = if int(world, state, "moisturized_amount").unwrap_or(0) > 0 {
                    3.0
                } else {
                    1.0
                };
            }
            if dx != 0 || dz != 0 {
                g /= 4.0;
            }
            f += g;
        }
    }
    let same = |dx: i32, dz: i32| block_id(world, pos + IVec3::new(dx, 0, dz)) == Some(crop);
    // The same crop on both axes, or on a diagonal, halves it.
    let east_west = same(-1, 0) || same(1, 0);
    let north_south = same(0, -1) || same(0, 1);
    let diagonal = same(-1, -1) || same(1, -1) || same(1, 1) || same(-1, 1);
    if (east_west && north_south) || diagonal {
        f /= 2.0;
    }
    f
}

fn crop<T: LitTarget>(world: &mut T, pos: IVec3, state: u32, rng: &mut impl Rng) {
    let Some(growth) = int(world, state, "growth") else {
        return;
    };
    if growth >= 7 || world.light_now(pos) < CROP_MIN_LIGHT {
        return;
    }
    let Some(crop) = block_id(world, pos) else {
        return;
    };
    let f = growth_speed(world, pos, crop);
    let range = (25.0 / f) as i32;
    if rng.gen_range(0..=range) == 0 {
        let next = with(world, state, "growth", StateValue::Int(growth + 1));
        set(world, pos, next);
    }
}

/// Sugar cane: the top block of a column under three tall ages, and grows a
/// block at age 15.
fn column<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) {
    let above = pos + IVec3::Y;
    if block_id(world, above) != Some(BlockId::AIR) {
        return;
    }
    let Some(block) = block_id(world, pos) else {
        return;
    };
    let mut height = 1;
    while block_id(world, pos - IVec3::Y * height) == Some(block) {
        height += 1;
    }
    if height >= 3 {
        return;
    }
    let age = int(world, state, "age").unwrap_or(0);
    if age == 15 {
        if let Some(fresh) = world.registry().get(block.0).map(|e| e.default_state_id) {
            set(world, above, fresh);
        }
        let reset = with(world, state, "age", StateValue::Int(0));
        set(world, pos, reset);
    } else {
        let next = with(world, state, "age", StateValue::Int(age + 1));
        set(world, pos, next);
    }
}

fn near_water(world: &impl BlockSource, pos: IVec3) -> bool {
    around_farmland(pos).any(|at| {
        matches!(
            block_id(world, at),
            Some(BlockId::WATER | BlockId::FLOWING_WATER)
        )
    })
}

/// The cells whose water keeps the farmland at `pos` moist.
fn around_farmland(pos: IVec3) -> impl Iterator<Item = IVec3> {
    (-4..=4).flat_map(move |dx| {
        (0..=1).flat_map(move |dy| (-4..=4).map(move |dz| pos + IVec3::new(dx, dy, dz)))
    })
}

fn farmland<T: LitTarget>(world: &mut T, pos: IVec3, state: u32) {
    let moisture = int(world, state, "moisturized_amount").unwrap_or(0);
    if near_water(world, pos) || world.rained_on(pos + IVec3::Y) {
        if moisture < 7 {
            let next = with(world, state, "moisturized_amount", StateValue::Int(7));
            set(world, pos, next);
        }
        return;
    }
    // There may be water in a chunk that is not loaded.
    if around_farmland(pos).any(|at| world.block_at(at).is_none()) {
        return;
    }
    if moisture > 0 {
        let next = with(
            world,
            state,
            "moisturized_amount",
            StateValue::Int(moisture - 1),
        );
        set(world, pos, next);
        return;
    }
    let above = named(world, pos + IVec3::Y).unwrap_or("minecraft:air");
    let planted = CROPS.contains(&above)
        || above.ends_with("_stem")
        || matches!(
            above,
            "minecraft:torchflower_crop" | "minecraft:pitcher_crop"
        );
    if !planted && let Some(dirt) = default_state(world, "minecraft:dirt") {
        set(world, pos, dirt);
        world.raised(pos);
    }
}

/// Whether grass can be on the block at `pos`: the block above lets light
/// through.
pub(super) fn grass_can_live(world: &impl BlockSource, pos: IVec3) -> bool {
    world
        .block_at(pos + IVec3::Y)
        .and_then(|state| entry(world, state))
        .is_none_or(|above| above.is_transparent)
}

/// Grass or mycelium: dies where it gets no light, spreads where it does.
fn grass<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) {
    if !grass_can_live(world, pos) {
        if let Some(dirt) = default_state(world, "minecraft:dirt") {
            set(world, pos, dirt);
        }
        return;
    }
    if world.light_now(pos + IVec3::Y) < GRASS_SPREAD_MIN_LIGHT {
        return;
    }
    let Some(grass) = world
        .block_at(pos)
        .and_then(|state| entry(world, state))
        .map(|entry| entry.default_state_id)
    else {
        return;
    };
    for _ in 0..4 {
        let target = pos
            + IVec3::new(
                rng.gen_range(-1..=1),
                rng.gen_range(-3..=1),
                rng.gen_range(-1..=1),
            );
        let Some(state) = world.block_at(target) else {
            continue;
        };
        let is_dirt = block_id(world, target) == Some(BlockId::DIRT)
            && entry(world, state)
                .and_then(|e| e.state_value(state, "dirt_type"))
                .is_none_or(|value| value == StateValue::Str("normal"));
        if is_dirt && grass_can_live(world, target) {
            set(world, target, grass);
        }
    }
}

/// Leaves stay while a log is at most this many steps away through leaves
/// (`random_leaves_logs.json`: a line of leaves keeps four from the trunk;
/// leaves standing apart from the others keep only when they touch a log).
const LEAF_RANGE: usize = 4;

fn is_log(id: &str) -> bool {
    (id.ends_with("_log") || id.ends_with("_wood") || id.ends_with("_hyphae"))
        || (id.ends_with("_stem") && !id.ends_with("melon_stem") && !id.ends_with("pumpkin_stem"))
}

fn is_leaves(id: &str) -> bool {
    id.ends_with("_leaves") || id == "minecraft:azalea_leaves_flowered"
}

/// Whether a log is at most [`LEAF_RANGE`] steps from `pos` through leaves; `None` when
/// none is found but the way led into a chunk that is not loaded.
fn near_log(world: &impl BlockSource, pos: IVec3) -> Option<bool> {
    let mut all_seen = true;
    let mut seen = std::collections::HashSet::from([pos]);
    let mut frontier = vec![pos];
    for _ in 0..LEAF_RANGE {
        let mut next = Vec::new();
        for at in frontier {
            for offset in super::block_update::NEIGHBOURS {
                let to = at + offset;
                if !seen.insert(to) {
                    continue;
                }
                match named(world, to) {
                    Some(id) if is_log(id) => return Some(true),
                    Some(id) if is_leaves(id) => next.push(to),
                    Some(_) => {}
                    None => all_seen &= world.block_at(to).is_some(),
                }
            }
        }
        frontier = next;
    }
    all_seen.then_some(false)
}

fn leaves<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) {
    if byte(world, state, "persistent_bit") == Some(true)
        || byte(world, state, "update_bit") != Some(true)
    {
        return;
    }
    let Some(near) = near_log(world, pos) else {
        return;
    };
    if near {
        let settled = with(world, state, "update_bit", StateValue::Byte(0));
        world.write(pos, settled);
    } else {
        world.pop(pos, state);
        world.settle(pos);
    }
}

/// The oxidation age of the copper at `pos`, if it is unwaxed copper.
fn copper_age(world: &impl BlockSource, pos: IVec3) -> Option<u8> {
    let state = world.block_at(pos)?;
    match rules(world.registry())?.get(state) {
        Rule::Copper { age, .. } => Some(age),
        Rule::Oxidised => Some(3),
        _ => None,
    }
}

fn copper<T: UpdateTarget>(world: &mut T, pos: IVec3, age: u8, next: u32, rng: &mut impl Rng) {
    if rng.r#gen::<f32>() >= 0.056_888_89 {
        return;
    }
    let (mut same, mut older) = (0u32, 0u32);
    for dx in -4i32..=4 {
        for dy in -4i32..=4 {
            for dz in -4i32..=4 {
                let distance = dx.abs() + dy.abs() + dz.abs();
                if distance == 0 || distance > 4 {
                    continue;
                }
                let Some(other) = copper_age(world, pos + IVec3::new(dx, dy, dz)) else {
                    continue;
                };
                if other < age {
                    return;
                }
                if other > age {
                    older += 1;
                } else {
                    same += 1;
                }
            }
        }
    }
    let share = (older + 1) as f32 / (older + same + 1) as f32;
    let modifier = if age == 0 { 0.75 } else { 1.0 };
    if rng.r#gen::<f32>() < share * share * modifier {
        // A door's two halves age together.
        let other = super::copper::other_half(world, pos, next);
        world.write(pos, next);
        if let Some((other, other_next)) = other {
            world.write(other, other_next);
            world.settle(other);
        }
        world.settle(pos);
    }
}

/// [`tick_column`] of a single sub-chunk.
#[cfg(test)]
pub(crate) fn tick_subchunk<T: LitTarget>(
    world: &mut T,
    origin: IVec3,
    speed: u32,
    rng: &mut impl Rng,
) {
    tick_column(world, origin, 1, speed, rng);
}

/// Give the lowest `sections` sub-chunks of the chunk with the minimum corner
/// `origin` their random ticks of a game tick at `speed`.
#[cfg(test)]
pub(crate) fn tick_column<T: LitTarget>(
    world: &mut T,
    origin: IVec3,
    sections: u32,
    speed: u32,
    rng: &mut impl Rng,
) {
    let Some(rules) = rules(world.registry()) else {
        return;
    };
    let mut picks = Picks::new(origin, sections, speed);
    if let Some(met) = picks.next(world, rules, rng) {
        picks.tick_from(met, world, rules, rng);
    }
}

/// The random picks a chunk has left in a game tick.
struct Picks {
    origin: IVec3,
    sections: u32,
    left: u32,
}

impl Picks {
    fn new(origin: IVec3, sections: u32, speed: u32) -> Self {
        let most = MAX_PICKS.saturating_mul(sections);
        Self {
            origin,
            sections,
            left: speed.saturating_mul(picks(sections)).min(most),
        }
    }

    /// Go on to the next pick that meets a block it does something to. Every pick is
    /// drawn, but only one in a lively sub-chunk is looked up. Asked anew after each
    /// block that ticked: it may have changed which are.
    fn next(
        &mut self,
        world: &mut impl LitTarget,
        rules: &Rules,
        rng: &mut impl Rng,
    ) -> Option<(IVec3, u32)> {
        let lively = world.lively(self.origin);
        while self.left > 0 {
            self.left -= 1;
            // One draw: 8 bits for the column, 24 for the height.
            let bits = rng.next_u32();
            let height = ((bits >> 4) & 15) + ((bits >> 12) << 4);
            let height = height % (self.sections * 16);
            if lively >> (height / 16) & 1 == 0 {
                continue;
            }
            let pos = self.origin
                + IVec3::new((bits & 15) as i32, height as i32, ((bits >> 8) & 15) as i32);
            if let Some(state) = world.block_at(pos)
                && rules.get(state).acts()
            {
                return Some((pos, state));
            }
        }
        None
    }

    /// Give the block `met` ([`Self::next`]) its random tick, and those met after it.
    fn tick_from(
        &mut self,
        met: (IVec3, u32),
        world: &mut impl LitTarget,
        rules: &Rules,
        rng: &mut impl Rng,
    ) {
        let mut next = Some(met);
        while let Some((pos, state)) = next {
            random_tick(world, pos, state, rng);
            next = self.next(world, rules, rng);
        }
    }
}

/// What random ticks have to know of a chunk, worked out when it changed.
#[derive(Debug, Clone, Copy)]
struct Layers {
    of: ChunkRevision,
    /// The lowest block.
    bottom: i32,
    /// Its sub-chunks from the bottom of the world up to the highest with a block.
    sections: u32,
    /// [`LitTarget::lively`].
    lively: u32,
}

impl Layers {
    fn new(chunk: &Chunk, rules: &Rules) -> Self {
        // `highest_subchunk` counts from the bottom of the storage, below that of
        // the Nether and the End.
        let bottom = chunk.block_bounds().start;
        let below = (bottom - Chunk::STORAGE.start) as u32 / 16;
        let sections = u32::from(chunk.highest_subchunk()).saturating_sub(below);
        let acts = |state| rules.get(state).acts();
        let lively = (0..sections)
            .filter(|section| chunk.section_may_contain(bottom + *section as i32 * 16, acts))
            .fold(0, |lively, section| lively | 1 << section);
        Self {
            of: chunk.revision(),
            bottom,
            sections,
            lively,
        }
    }
}

/// The [`Layers`] of the chunks that tick.
#[derive(Resource, Debug, Default)]
pub(super) struct TickedLayers(FxHashMap<Column, Layers>);

impl TickedLayers {
    pub(super) fn unloaded(&mut self, chunk: Column) {
        self.0.remove(&chunk);
    }
}

/// The [`Layers`] of the loaded chunk at `column`, kept while it does not change.
fn layers(world: &mut World, column: Column, rules: &Rules) -> Option<Layers> {
    let chunk = world
        .get_resource::<ChunkManager>()?
        .get_by_coords(column.0, column.1)?;
    let chunk = &world.get::<ChunkData>(chunk)?.inner;
    let kept = world.get_resource::<TickedLayers>()?.0.get(&column);
    if let Some(layers) = kept.filter(|layers| layers.of == chunk.revision()) {
        return Some(*layers);
    }
    let layers = Layers::new(chunk, rules);
    world
        .resource_mut::<TickedLayers>()
        .0
        .insert(column, layers);
    Some(layers)
}

/// The live world: random tick changes go through the chunk store with
/// block updates; pops break with drops.
pub(super) struct Live<'w>(pub(super) &'w mut World);

impl BlockSource for Live<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.0.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        self.0.registry()
    }

    fn brightness_at(&self, pos: IVec3) -> Option<u8> {
        self.0.brightness_at(pos)
    }

    fn build_range(&self) -> Range<i32> {
        self.0.build_range()
    }
}

impl UpdateTarget for Live<'_> {
    fn write(&mut self, pos: IVec3, state: u32) {
        super::blocks::write_block(self.0, pos, state, false);
    }

    fn pop(&mut self, pos: IVec3, state: u32) {
        super::blocks::pop_unheld_block(self.0, pos, state);
    }

    fn settle(&mut self, pos: IVec3) {
        super::block_update::world_changed(self.0, pos, false);
    }
}

impl LitTarget for Live<'_> {
    #[cfg(feature = "java-data")]
    fn light_at(&self, pos: IVec3) -> u8 {
        crate::world::light::brightness_with_darken(self.0, pos, 0)
    }

    fn light_now(&self, pos: IVec3) -> u8 {
        crate::world::light::brightness(self.0, pos)
    }

    fn try_tree(&mut self) -> bool {
        let mut left = self.0.get_resource_or_init::<TreesLeft>();
        let may = left.0 > 0;
        left.0 = left.0.saturating_sub(1);
        may
    }

    fn has_actor(&self, pos: IVec3) -> bool {
        super::block_actors::read(self.0, pos).is_some()
    }

    fn rained_on(&self, pos: IVec3) -> bool {
        crate::world::weather::sky::rains_on(self.0, pos)
    }

    fn raised(&mut self, pos: IVec3) {
        // Its clients see the block first.
        super::blocks::together::tell(self.0);
        super::nature::farmland::lift(self.0, pos);
    }

    fn house_bees(&mut self, pos: IVec3, bees: usize) {
        super::blocks::together::tell(self.0);
        super::utility::populate_nest(self.0, pos, bees);
    }

    fn lively(&mut self, origin: IVec3) -> u32 {
        let layers =
            rules(self.0.registry()).and_then(|rules| layers(self.0, column_of(origin), rules));
        layers.map_or(0, |layers| layers.lively)
    }

    fn world_tick(&mut self, pos: IVec3, state: u32, rng: &mut impl Rng) {
        if super::nature::random_tick(self.0, pos, state, rng) {
            return;
        }
        match self.0.registry().block_id(state) {
            Some(BlockId::FIRE) => super::fire::random_tick(self.0, pos),
            Some(BlockId::LAVA | BlockId::FLOWING_LAVA) => {
                super::fire::lava_random_tick(self.0, pos, rng);
            }
            Some(BlockId::DRIED_GHAST) => super::dried_ghast::random_tick(self.0, pos, state),
            Some(BlockId::TURTLE_EGG | BlockId::FROG_SPAWN) => {
                super::eggs::random_tick(self.0, pos, state, rng);
            }
            Some(BlockId::FROSTED_ICE) => {
                super::block_update::frosted_ice::random_tick(self.0, pos)
            }
            Some(BlockId::PORTAL) => crate::dimension::portal::random_tick(self.0, pos),
            _ => crate::world::weather::ground::melt(self.0, pos, state),
        }
    }
}

/// How many trees random ticks may still try in this game tick.
#[derive(Resource)]
struct TreesLeft(u32);

impl Default for TreesLeft {
    fn default() -> Self {
        Self(TREES_PER_TICK)
    }
}

/// The `randomTickSpeed` rule, which also sets the pace of fire ([`super::fire`]).
pub(super) fn tick_speed(world: &World) -> u32 {
    use unastar_data::game_rules::GameRuleValue;
    world
        .get_resource::<crate::world::rules::GameRules>()
        .and_then(|rules| rules.value("randomtickspeed"))
        .map_or(1, |(_, value)| match value {
            GameRuleValue::Int(speed) => speed.max(0) as u32,
            _ => 1,
        })
}

/// Begin the random ticks of a game tick: the speed they come at, `None` when there
/// are none.
pub(super) fn begin(world: &mut World) -> Option<u32> {
    let registry = world.get_resource::<super::types::BlockRegistryResource>()?;
    if rules(&registry.0).is_none() {
        // Fail fast once: the rules only know the vanilla blocks.
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!("random ticks are off: the block registry has not the vanilla blocks");
        });
        return None;
    }
    let speed = tick_speed(world);
    world.init_resource::<RandomTickRandom>();
    world.init_resource::<TickedLayers>();
    world.insert_resource(TreesLeft::default());
    (speed > 0).then_some(speed)
}

/// Give the chunk at `column` its random ticks at `speed`, in its turn. A chunk
/// without flags, which only tests have, gets none.
pub(super) fn tick_chunk(world: &mut World, column: Column, speed: u32) {
    let chunk = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(column.0, column.1));
    if chunk.is_none_or(|chunk| world.get::<ChunkStateFlags>(chunk).is_none()) {
        return;
    }
    let Some(rules) = rules(world.registry()) else {
        return;
    };
    let Some(Layers {
        bottom, sections, ..
    }) = layers(world, column, rules)
    else {
        return;
    };
    if sections == 0 {
        return;
    }
    let origin = IVec3::new(column.0 * 16, bottom, column.1 * 16);
    world.resource_scope(|world, mut rng: Mut<RandomTickRandom>| {
        let rng = &mut rng.0;
        let mut picks = Picks::new(origin, sections, speed);
        // Most chunks have nothing that ticks now, and nothing to tell of it.
        let Some(met) = picks.next(&mut Live(world), rules, rng) else {
            return;
        };
        by_itself(world, |world| {
            together(world, |world| {
                picks.tick_from(met, &mut Live(world), rules, rng);
            });
        });
    });
}

/// The random source of random block ticks, its own: drawing the picks from
/// [`crate::entity::EntityRandom`] moved every item drop's offset and
/// velocity whenever a ticking sub-chunk existed. Seeded from entropy.
#[derive(Resource)]
pub(crate) struct RandomTickRandom(pub(crate) rand::rngs::StdRng);

impl Default for RandomTickRandom {
    fn default() -> Self {
        use rand::SeedableRng;
        Self(rand::rngs::StdRng::from_entropy())
    }
}

#[cfg(test)]
mod light_tests;
#[cfg(test)]
pub(super) mod tests;
