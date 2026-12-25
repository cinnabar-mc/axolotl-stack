//! Plants that grow into a feature of the world generator: saplings, azaleas,
//! mushrooms, fungi, and what bone meal grows on nylium and moss.
//!
//! The features are the Java-style generator's (`unastar_noise::features`),
//! the only ones every build has: the Bedrock-style ones are compiled from a
//! BDS install (decision 0087). They run on a [`Plot`], a view of the live
//! blocks that keeps what they write. Only when the whole feature fits, and
//! every cell it looked at is loaded, do its blocks go into the world.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use glam::IVec3;
use rand::Rng;
use unastar_noise::features::eval::BlockEntityData;
use unastar_noise::features::generated as features;
use unastar_noise::features::java_blocks::{blocks as java, states};
use unastar_noise::features::random::RegionRandom;
use unastar_noise::features::{BlockPos, FeatureRandom, FeatureWorld, Heightmap, JavaState};
use unastar_noise::java_blocks::JAVA_TO_BEDROCK;

use super::{BlockId, StateValue, advance, block_id, empty, is, one_in, roll, set, with};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::block_update::NEIGHBOURS;
use crate::server::game::random_ticks::{CROP_MIN_LIGHT, LitTarget, byte};

/// A sapling grows on one random tick in this many.
const SAPLING_ONE_IN: u32 = 7;
/// Chance that bone meal grows a sapling, propagule or azalea.
const BONE_MEAL_TREE_CHANCE: f64 = 0.45;
/// Chance that bone meal grows a huge mushroom or fungus.
const BONE_MEAL_FUNGUS_CHANCE: f64 = 0.4;
/// Stage of a hanging propagule that is ready to be picked.
const LAST_PROPAGULE_STAGE: i32 = 4;

/// The saplings whose stage is `age_bit`. Poplar has no tree in the data
/// every build has, so its sapling does not grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::server::game) enum Sapling {
    Oak,
    Spruce,
    Birch,
    Jungle,
    Acacia,
    Cherry,
    DarkOak,
    PaleOak,
}

impl Sapling {
    /// The tree of a lone sapling; dark and pale oaks have none.
    fn single(self, rng: &mut impl Rng) -> Option<Feature> {
        Some(match self {
            Self::Oak if roll(rng, 0.1) => Feature::FancyOak,
            Self::Oak => Feature::Oak,
            Self::Spruce => Feature::Spruce,
            Self::Birch => Feature::Birch,
            Self::Jungle => Feature::Jungle,
            Self::Acacia => Feature::Acacia,
            Self::Cherry => Feature::Cherry,
            Self::DarkOak | Self::PaleOak => return None,
        })
    }

    /// The tree of four saplings in a square.
    fn giant(self, rng: &mut impl Rng) -> Option<Feature> {
        Some(match self {
            Self::Spruce if roll(rng, 0.5) => Feature::GiantPine,
            Self::Spruce => Feature::GiantSpruce,
            Self::Jungle => Feature::GiantJungle,
            Self::DarkOak => Feature::DarkOak,
            Self::PaleOak => Feature::PaleOak,
            _ => return None,
        })
    }
}

/// The generator features plants grow into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feature {
    Oak,
    FancyOak,
    Spruce,
    GiantSpruce,
    GiantPine,
    Birch,
    Jungle,
    GiantJungle,
    Acacia,
    Cherry,
    DarkOak,
    PaleOak,
    Mangrove,
    TallMangrove,
    Azalea,
    RedMushroom,
    BrownMushroom,
    CrimsonFungus,
    WarpedFungus,
    CrimsonVegetation,
    WarpedVegetation,
    NetherSprouts,
    TwistingVines,
    Moss,
    PaleMoss,
}

impl Feature {
    /// Place it on `plot`; `false` when it does not fit.
    fn place(self, plot: &mut Plot<'_>, rng: &mut FeatureRandom, at: BlockPos) -> bool {
        match self {
            Self::Oak => features::cf_oak(plot, rng, at),
            Self::FancyOak => features::cf_fancy_oak(plot, rng, at),
            Self::Spruce => features::cf_spruce(plot, rng, at),
            Self::GiantSpruce => features::cf_mega_spruce(plot, rng, at),
            Self::GiantPine => features::cf_mega_pine(plot, rng, at),
            Self::Birch => features::cf_birch(plot, rng, at),
            Self::Jungle => features::cf_jungle_tree_no_vine(plot, rng, at),
            Self::GiantJungle => features::cf_mega_jungle_tree(plot, rng, at),
            Self::Acacia => features::cf_acacia(plot, rng, at),
            Self::Cherry => features::cf_cherry(plot, rng, at),
            Self::DarkOak => features::cf_dark_oak(plot, rng, at),
            Self::PaleOak => features::cf_pale_oak_bonemeal(plot, rng, at),
            Self::Mangrove => features::cf_mangrove(plot, rng, at),
            Self::TallMangrove => features::cf_tall_mangrove(plot, rng, at),
            Self::Azalea => features::cf_azalea_tree(plot, rng, at),
            Self::RedMushroom => features::cf_huge_red_mushroom(plot, rng, at),
            Self::BrownMushroom => features::cf_huge_brown_mushroom(plot, rng, at),
            Self::CrimsonFungus => features::cf_crimson_fungus_planted(plot, rng, at),
            Self::WarpedFungus => features::cf_warped_fungus_planted(plot, rng, at),
            Self::CrimsonVegetation => {
                features::cf_crimson_forest_vegetation_bonemeal(plot, rng, at)
            }
            Self::WarpedVegetation => features::cf_warped_forest_vegetation_bonemeal(plot, rng, at),
            Self::NetherSprouts => features::cf_nether_sprouts_bonemeal(plot, rng, at),
            Self::TwistingVines => features::cf_twisting_vines_bonemeal(plot, rng, at),
            Self::Moss => features::cf_moss_patch_bonemeal(plot, rng, at),
            Self::PaleMoss => features::cf_pale_moss_patch_bonemeal(plot, rng, at),
        }
    }
}

/// The Java state features see for each Bedrock state: the first one that
/// converts to it, or to another state of its block. A block Java does not
/// have reads as bedrock, which no feature replaces; its leaves as oak
/// leaves, which trees grow through.
static AS_JAVA: LazyLock<Vec<JavaState>> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let mut exact: HashMap<u32, JavaState> = HashMap::new();
    for (java, &bedrock) in JAVA_TO_BEDROCK.iter().enumerate() {
        let java = u16::try_from(java).expect("Java state ids fit 16 bits");
        exact.entry(bedrock).or_insert(JavaState(java));
    }
    let mut table = Vec::new();
    for entry in registry.iter() {
        let range = entry.min_state_id..=entry.max_state_id;
        let of_block = range.clone().find_map(|state| exact.get(&state).copied());
        let other = if entry.has_tag("minecraft:leaves") {
            states::OAK_LEAVES
        } else {
            states::BEDROCK
        };
        for state in range {
            let index = state as usize;
            if table.len() <= index {
                table.resize(index + 1, states::BEDROCK);
            }
            table[index] = exact.get(&state).copied().or(of_block).unwrap_or(other);
        }
    }
    table
});

fn as_java(state: u32) -> JavaState {
    AS_JAVA
        .get(state as usize)
        .copied()
        .unwrap_or(states::BEDROCK)
}

/// What a [`Plot`] reads of the world. An object, so the features are
/// compiled once whatever the world is.
trait Ground {
    fn state(&self, pos: IVec3) -> Option<u32>;
    fn light(&self, pos: IVec3) -> u8;
    fn heights(&self) -> Range<i32>;
}

impl<T: LitTarget> Ground for T {
    fn state(&self, pos: IVec3) -> Option<u32> {
        self.block_at(pos)
    }

    fn light(&self, pos: IVec3) -> u8 {
        self.light_at(pos)
    }

    fn heights(&self) -> Range<i32> {
        self.build_range()
    }
}

/// The world a feature runs on: the live blocks under what it wrote, in the
/// Java states it works in.
pub(super) struct Plot<'a> {
    ground: &'a dyn Ground,
    cells: HashMap<IVec3, JavaState>,
    /// The cells written, each once, in order.
    written: Vec<IVec3>,
    region_random: RegionRandom,
    /// The feature looked at a cell that is not loaded.
    unloaded: bool,
}

impl<'a> Plot<'a> {
    /// The plants on `cleared` are out of the way.
    fn new(ground: &'a dyn Ground, cleared: &[IVec3], seed: i64) -> Self {
        Self {
            ground,
            cells: cleared.iter().map(|&pos| (pos, states::AIR)).collect(),
            written: cleared.to_vec(),
            region_random: RegionRandom::new(seed, false, 0, 0),
            unloaded: false,
        }
    }

    /// The live state at `pos`, noting when there is none.
    fn live(&mut self, pos: IVec3) -> Option<JavaState> {
        let state = self.ground.state(pos);
        self.unloaded |= state.is_none();
        state.map(as_java)
    }

    /// The blocks to change, as Bedrock states. States of the block that is
    /// there already are left out, and, unless the feature `digs`, so are blocks
    /// it broke at its edge: the block updates of the live world decide about
    /// those.
    fn finish(self, cleared: &[IVec3], digs: bool) -> Vec<(IVec3, u32)> {
        let changes = self.written.iter().filter_map(|&pos| {
            let now = *self.cells.get(&pos)?;
            let before = as_java(self.ground.state(pos)?);
            let broken = now.is_air() && !digs && !cleared.contains(&pos);
            let kept = now.block() == before.block() || broken;
            (!kept).then(|| (pos, JAVA_TO_BEDROCK[usize::from(now.0)]))
        });
        changes.collect()
    }
}

fn cell(pos: BlockPos) -> IVec3 {
    IVec3::new(pos.x, pos.y, pos.z)
}

impl FeatureWorld for Plot<'_> {
    fn min_y(&self) -> i32 {
        self.ground.heights().start
    }

    fn height(&self) -> i32 {
        let heights = self.ground.heights();
        heights.end - heights.start
    }

    fn sea_level(&self) -> i32 {
        63
    }

    fn raw_brightness(&mut self, pos: BlockPos, sky_darken: i32) -> i32 {
        (i32::from(self.ground.light(cell(pos))) - sky_darken).max(0)
    }

    fn seed(&self) -> i64 {
        0
    }

    fn get_state(&mut self, pos: BlockPos) -> JavaState {
        if self.is_outside_build_height(pos.y) {
            return states::VOID_AIR;
        }
        let pos = cell(pos);
        match self.cells.get(&pos) {
            Some(&state) => state,
            None => self.live(pos).unwrap_or(states::BEDROCK),
        }
    }

    fn set_state(&mut self, pos: BlockPos, state: JavaState) -> bool {
        // A nest needs its bees: [`hang_nest`].
        if self.is_outside_build_height(pos.y) || state.is(java::BEE_NEST) {
            return false;
        }
        let pos = cell(pos);
        if self.live(pos).is_none() {
            return false;
        }
        if self.cells.insert(pos, state).is_none() {
            self.written.push(pos);
        }
        true
    }

    fn get_height(&mut self, kind: Heightmap, x: i32, z: i32) -> i32 {
        (self.min_y()..self.max_y())
            .rev()
            .find(|&y| kind.is_opaque(self.get_state(BlockPos::new(x, y, z))))
            .map_or(self.min_y(), |y| y + 1)
    }

    fn biome(&mut self, _pos: BlockPos) -> u8 {
        0
    }

    fn schedule_tick(&mut self, _pos: BlockPos) {}

    fn region_random(&mut self) -> &mut RegionRandom {
        &mut self.region_random
    }

    fn gen_depth(&self) -> i32 {
        self.height()
    }

    fn set_block_entity(&mut self, _pos: BlockPos, _data: BlockEntityData) {}
}

/// Why a feature was not built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotBuilt {
    /// It does not fit where it was to be, or a block that holds something is in
    /// its way.
    NoRoom,
    /// It looked at blocks that are not loaded.
    NotLoaded,
}

/// Grow `feature` at `origin` in place of the plants on `cleared`. Without
/// room, or beside chunks that are not loaded, nothing changes. Whether it grew.
fn grow<T: LitTarget>(
    world: &mut T,
    feature: Feature,
    origin: IVec3,
    cleared: &[IVec3],
    rng: &mut impl Rng,
) -> bool {
    // A plant that did not grow is still there to try again.
    let grown = build(
        world,
        |plot, random, at| feature.place(plot, random, at),
        origin,
        cleared,
        false,
        rng,
    );
    grown.is_ok()
}

/// Chance that a tree grown beside a flower has a bee nest.
const NEST_CHANCE: f64 = 0.05;
/// The highest trunk looked at for a nest.
const TRUNK: i32 = 16;
/// Bees a new nest has, at least and at most.
const NEW_BEES: std::ops::RangeInclusive<usize> = 2..=3;

/// Whether a flower that bees like is within two blocks of the sapling at `pos`,
/// a block up or down.
fn beside_flower(world: &impl BlockSource, pos: IVec3) -> bool {
    (-2..=2)
        .flat_map(|x| (-1..=1).flat_map(move |y| (-2..=2).map(move |z| IVec3::new(x, y, z))))
        .filter_map(|offset| block_id(world, pos + offset))
        .any(|block| FLOWERS.contains(&block))
}

/// The flowers that stand on the ground, as the vanilla bee lists them.
const FLOWERS: &[BlockId] = &[
    BlockId::POPPY,
    BlockId::BLUE_ORCHID,
    BlockId::ALLIUM,
    BlockId::AZURE_BLUET,
    BlockId::RED_TULIP,
    BlockId::ORANGE_TULIP,
    BlockId::WHITE_TULIP,
    BlockId::PINK_TULIP,
    BlockId::OXEYE_DAISY,
    BlockId::CORNFLOWER,
    BlockId::LILY_OF_THE_VALLEY,
    BlockId::DANDELION,
    BlockId::WITHER_ROSE,
    BlockId::SUNFLOWER,
    BlockId::LILAC,
    BlockId::ROSE_BUSH,
    BlockId::PEONY,
    BlockId::PITCHER_PLANT,
    BlockId::TORCHFLOWER,
    BlockId::PINK_PETALS,
    BlockId::OPEN_EYEBLOSSOM,
    BlockId::WILDFLOWERS,
];

/// Hang a bee nest on the tree that just grew at `foot`: under its lowest
/// leaves, on a side but the north, facing south into the open (Java Edition's
/// places; not measured on BDS).
fn hang_nest<T: LitTarget>(world: &mut T, foot: IVec3, rng: &mut impl Rng) {
    const SIDES: [IVec3; 3] = [IVec3::X, IVec3::Z, IVec3::NEG_X];
    let leaves = |at: IVec3| {
        world
            .block_at(at)
            .and_then(|state| world.registry().get_by_runtime_id(state))
            .is_some_and(|block| block.has_tag("minecraft:leaves"))
    };
    let Some(crown) = (1..TRUNK).find(|&up| {
        let trunk = foot + IVec3::Y * up;
        SIDES.iter().any(|&side| leaves(trunk + side))
    }) else {
        return;
    };
    let trunk = foot + IVec3::Y * (crown - 1).max(1);
    let spots: Vec<IVec3> = SIDES
        .into_iter()
        .map(|side| trunk + side)
        .filter(|&at| empty(world, at) && empty(world, at + IVec3::Z))
        .collect();
    if spots.is_empty() {
        return;
    }
    let at = spots[rng.gen_range(0..spots.len())];
    // `direction` 0 is south.
    super::place(
        world,
        at,
        BlockId::BEE_NEST,
        &[("direction", StateValue::Int(0))],
    );
    world.house_bees(at, rng.gen_range(NEW_BEES));
}

/// Put what `place` makes at `origin` into the world, in place of the plants on
/// `cleared`: all of it, or nothing. A feature that `digs` takes blocks away too.
pub(super) fn build<T: LitTarget>(
    world: &mut T,
    place: impl FnOnce(&mut Plot<'_>, &mut FeatureRandom, BlockPos) -> bool,
    origin: IVec3,
    cleared: &[IVec3],
    digs: bool,
    rng: &mut impl Rng,
) -> Result<(), NotBuilt> {
    let changes = {
        let mut plot = Plot::new(&*world, cleared, rng.next_u64() as i64);
        let mut random = FeatureRandom::new(rng.next_u64() as i64);
        let at = BlockPos::new(origin.x, origin.y, origin.z);
        let fits = place(&mut plot, &mut random, at);
        if plot.unloaded {
            return Err(NotBuilt::NotLoaded);
        }
        if !fits {
            return Err(NotBuilt::NoRoom);
        }
        plot.finish(cleared, digs)
    };
    // What a chest or a sign in the way holds would be gone.
    if changes.iter().any(|&(pos, _)| world.has_actor(pos)) {
        return Err(NotBuilt::NoRoom);
    }
    for &(pos, state) in &changes {
        world.write(pos, state);
    }
    // Only blocks around the new ones have something to react to; most cells
    // of a tree have none.
    let grown: HashSet<IVec3> = changes.iter().map(|&(pos, _)| pos).collect();
    for &(pos, _) in &changes {
        let beside = NEIGHBOURS.iter().any(|&offset| {
            let at = pos + offset;
            !grown.contains(&at) && !is(world, at, BlockId::AIR)
        });
        if beside {
            world.settle(pos);
        }
    }
    Ok(())
}

/// The offsets of four saplings that grow together, from their north-west one.
const SQUARE: [IVec3; 4] = [IVec3::ZERO, IVec3::X, IVec3::Z, IVec3::new(1, 0, 1)];

/// The square of four `block`s `pos` is part of.
fn square<T: LitTarget>(world: &T, pos: IVec3, block: BlockId) -> Option<[IVec3; 4]> {
    SQUARE.iter().find_map(|&offset| {
        let square = SQUARE.map(|corner| pos - offset + corner);
        square
            .iter()
            .all(|&at| is(world, at, block))
            .then_some(square)
    })
}

/// The first growth of a sapling only makes it ready; the second makes a
/// tree, a giant one when four stand in a square.
fn grow_sapling<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    sapling: Sapling,
    rng: &mut impl Rng,
) {
    if byte(world, state, "age_bit") != Some(true) {
        let ready = with(world, state, "age_bit", StateValue::Byte(1));
        set(world, pos, ready);
        return;
    }
    let Some(block) = block_id(world, pos) else {
        return;
    };
    if let Some(giant) = sapling.giant(rng)
        && let Some(square) = square(world, pos, block)
    {
        grow(world, giant, square[0], &square, rng);
    } else if let Some(single) = sapling.single(rng) {
        let nests = matches!(sapling, Sapling::Oak | Sapling::Birch | Sapling::Cherry)
            && beside_flower(world, pos);
        if grow(world, single, pos, &[pos], rng) && nests && roll(rng, NEST_CHANCE) {
            hang_nest(world, pos, rng);
        }
    }
}

pub(super) fn tick_sapling<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    sapling: Sapling,
    rng: &mut impl Rng,
) {
    if !one_in(rng, SAPLING_ONE_IN) || world.light_now(pos) < CROP_MIN_LIGHT {
        return;
    }
    // Getting ready is one write; only a ready sapling tries a tree.
    let ready = byte(world, state, "age_bit") == Some(true);
    if !ready || world.try_tree() {
        grow_sapling(world, pos, state, sapling, rng);
    }
}

pub(super) fn feed_sapling<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    sapling: Sapling,
    rng: &mut impl Rng,
) -> bool {
    if roll(rng, BONE_MEAL_TREE_CHANCE) {
        grow_sapling(world, pos, state, sapling, rng);
    }
    true
}

fn grow_mangrove<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) {
    let tree = if roll(rng, 0.85) {
        Feature::TallMangrove
    } else {
        Feature::Mangrove
    };
    grow(world, tree, pos, &[pos], rng);
}

/// A hanging propagule ripens with every random tick; a planted one grows
/// like a sapling, in any light.
pub(super) fn tick_propagule<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    if byte(world, state, "hanging") == Some(true) {
        advance(world, pos, state, "propagule_stage", LAST_PROPAGULE_STAGE);
    } else if one_in(rng, SAPLING_ONE_IN) && world.try_tree() {
        grow_mangrove(world, pos, rng);
    }
}

pub(super) fn feed_propagule<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) -> bool {
    if byte(world, state, "hanging") == Some(true) {
        return advance(world, pos, state, "propagule_stage", LAST_PROPAGULE_STAGE);
    }
    if roll(rng, BONE_MEAL_TREE_CHANCE) {
        grow_mangrove(world, pos, rng);
    }
    true
}

pub(super) fn feed_azalea<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    if roll(rng, BONE_MEAL_TREE_CHANCE) {
        grow(world, Feature::Azalea, pos, &[pos], rng);
    }
    true
}

pub(super) fn feed_mushroom<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let huge = if is(world, pos, BlockId::RED_MUSHROOM) {
        Feature::RedMushroom
    } else {
        Feature::BrownMushroom
    };
    if roll(rng, BONE_MEAL_FUNGUS_CHANCE) {
        grow(world, huge, pos, &[pos], rng);
    }
    true
}

/// A fungus grows only on the nylium of its own forest.
pub(super) fn feed_fungus<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let (huge, nylium) = if is(world, pos, BlockId::CRIMSON_FUNGUS) {
        (Feature::CrimsonFungus, BlockId::CRIMSON_NYLIUM)
    } else {
        (Feature::WarpedFungus, BlockId::WARPED_NYLIUM)
    };
    if !is(world, pos - IVec3::Y, nylium) {
        return false;
    }
    if roll(rng, BONE_MEAL_FUNGUS_CHANCE) {
        grow(world, huge, pos, &[pos], rng);
    }
    true
}

pub(super) fn feed_nylium<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let above = pos + IVec3::Y;
    if !empty(world, above) {
        return false;
    }
    if is(world, pos, BlockId::CRIMSON_NYLIUM) {
        grow(world, Feature::CrimsonVegetation, above, &[], rng);
    } else {
        grow(world, Feature::WarpedVegetation, above, &[], rng);
        grow(world, Feature::NetherSprouts, above, &[], rng);
        if one_in(rng, 8) {
            grow(world, Feature::TwistingVines, above, &[], rng);
        }
    }
    true
}

pub(super) fn feed_moss<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let above = pos + IVec3::Y;
    if !empty(world, above) {
        return false;
    }
    let patch = if is(world, pos, BlockId::MOSS_BLOCK) {
        Feature::Moss
    } else {
        Feature::PaleMoss
    };
    grow(world, patch, above, &[], rng);
    true
}
