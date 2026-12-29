//! How plants (and amethyst) grow: by the random ticks of
//! [`super::random_ticks`] and by bone meal ([`bone_meal`]).
//!
//! Wheat, carrots, potatoes, beetroots, sugar cane, grass, leaves and copper
//! are measured on BDS 1.26.51 and live in [`super::random_ticks`]. Here,
//! only the cactus is: its field (`random_ticks/random_cane.json`) is
//! replayed by distribution. The other rates and bone meal chances follow
//! public references of both editions, and saplings, stems, berries, bamboo,
//! torchflowers and pitcher crops need the light measured for wheat;
//! `docs/parity` lists them as provisional.
//!
//! Sniffer eggs keep time instead ([`sniffer_egg`]).
//!
//! Growth reads and writes loaded chunks only: a cell that is not loaded is
//! never empty, and a tree or chorus flower that would look at one does not
//! grow. The work of one random tick is bounded (the largest is one tree), and
//! so are the trees of a game tick
//! ([`TREES_PER_TICK`](super::random_ticks::TREES_PER_TICK)).

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};
use rand::rngs::StdRng;
use rand::{Rng, RngCore, SeedableRng};

use super::block_update::UpdateTarget;
use super::random_ticks::{LitTarget, Live, block_id, int, set, with};
use super::types::BlockRegistryResource;
use crate::entity::EntityRandom;
use crate::entity::mob::constants::LEVEL_EVENT_PARTICLES_CROP_GROWTH;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};

mod columns;
mod crops;
mod flowers;
pub(crate) mod harvest;
#[cfg(all(feature = "java-data", not(feature = "bedrock-worldgen")))]
mod placed;
mod poplar;
pub(crate) mod shade;
pub(super) mod sniffer_egg;
mod spread;
#[cfg(test)]
mod tests;
mod trees;

pub(super) use crops::stem_after;
#[cfg(all(feature = "java-data", not(feature = "bedrock-worldgen")))]
pub(crate) use placed::place_feature;
#[cfg(all(feature = "java-data", not(feature = "bedrock-worldgen")))]
pub(crate) use trees::NotBuilt;

/// What a block that grows by this module is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Sapling(trees::Sapling),
    Propagule,
    Azalea,
    Mushroom,
    Fungus,
    Nylium,
    Moss,
    Stem,
    NetherWart,
    Cocoa,
    BerryBush,
    Torchflower,
    PitcherCrop,
    /// Only by bone meal: its random ticks are in [`super::random_ticks`].
    SugarCane,
    Cactus,
    Bamboo,
    BambooShoot,
    Climber(columns::Climber),
    Vine,
    ChorusFlower,
    SeaPickle,
    BuddingAmethyst,
    BigDripleaf,
    SmallDripleaf,
    HangingMoss,
    Seagrass,
    MangroveLeaves,
    ShortGrass,
    GlowLichen,
    Petals,
    DryGrass,
    Bush,
    Flower,
    /// Two blocks high: it gives its item and stays.
    TallFlower,
    Netherrack,
}

impl Kind {
    /// Whether its random ticks are here; the others only take bone meal.
    pub(super) fn has_random_ticks(self) -> bool {
        !matches!(
            self,
            Self::Azalea
                | Self::Fungus
                | Self::Moss
                | Self::SugarCane
                | Self::SeaPickle
                | Self::BigDripleaf
                | Self::SmallDripleaf
                | Self::HangingMoss
                | Self::Seagrass
                | Self::MangroveLeaves
                | Self::ShortGrass
                | Self::GlowLichen
                | Self::Petals
                | Self::DryGrass
                | Self::Bush
                | Self::Flower
                | Self::TallFlower
                | Self::Netherrack
        )
    }
}

/// The kind of `entry`, if it grows by this module.
pub(super) fn kind(entry: &BlockEntry) -> Option<Kind> {
    use columns::Climber;
    use trees::Sapling;
    Some(match entry.block_id() {
        BlockId::OAK_SAPLING => Kind::Sapling(Sapling::Oak),
        BlockId::SPRUCE_SAPLING => Kind::Sapling(Sapling::Spruce),
        BlockId::BIRCH_SAPLING => Kind::Sapling(Sapling::Birch),
        BlockId::JUNGLE_SAPLING => Kind::Sapling(Sapling::Jungle),
        BlockId::ACACIA_SAPLING => Kind::Sapling(Sapling::Acacia),
        BlockId::CHERRY_SAPLING => Kind::Sapling(Sapling::Cherry),
        BlockId::DARK_OAK_SAPLING => Kind::Sapling(Sapling::DarkOak),
        BlockId::PALE_OAK_SAPLING => Kind::Sapling(Sapling::PaleOak),
        BlockId::POPLAR_SAPLING => Kind::Sapling(Sapling::Poplar),
        BlockId::MANGROVE_PROPAGULE => Kind::Propagule,
        BlockId::AZALEA | BlockId::FLOWERING_AZALEA => Kind::Azalea,
        BlockId::RED_MUSHROOM | BlockId::BROWN_MUSHROOM => Kind::Mushroom,
        BlockId::CRIMSON_FUNGUS | BlockId::WARPED_FUNGUS => Kind::Fungus,
        BlockId::CRIMSON_NYLIUM | BlockId::WARPED_NYLIUM => Kind::Nylium,
        BlockId::MOSS_BLOCK | BlockId::PALE_MOSS_BLOCK => Kind::Moss,
        BlockId::MELON_STEM | BlockId::PUMPKIN_STEM => Kind::Stem,
        BlockId::NETHER_WART => Kind::NetherWart,
        BlockId::COCOA => Kind::Cocoa,
        BlockId::SWEET_BERRY_BUSH => Kind::BerryBush,
        BlockId::TORCHFLOWER_CROP => Kind::Torchflower,
        BlockId::PITCHER_CROP => Kind::PitcherCrop,
        BlockId::REEDS => Kind::SugarCane,
        BlockId::CACTUS => Kind::Cactus,
        BlockId::BAMBOO => Kind::Bamboo,
        BlockId::BAMBOO_SAPLING => Kind::BambooShoot,
        BlockId::KELP => Kind::Climber(Climber::Kelp),
        BlockId::TWISTING_VINES => Kind::Climber(Climber::TwistingVines),
        BlockId::WEEPING_VINES => Kind::Climber(Climber::WeepingVines),
        BlockId::CAVE_VINES
        | BlockId::CAVE_VINES_BODY_WITH_BERRIES
        | BlockId::CAVE_VINES_HEAD_WITH_BERRIES => Kind::Climber(Climber::CaveVines),
        BlockId::VINE => Kind::Vine,
        BlockId::CHORUS_FLOWER => Kind::ChorusFlower,
        BlockId::SEA_PICKLE => Kind::SeaPickle,
        BlockId::BUDDING_AMETHYST => Kind::BuddingAmethyst,
        BlockId::BIG_DRIPLEAF => Kind::BigDripleaf,
        BlockId::SMALL_DRIPLEAF_BLOCK => Kind::SmallDripleaf,
        BlockId::PALE_HANGING_MOSS => Kind::HangingMoss,
        BlockId::SEAGRASS => Kind::Seagrass,
        BlockId::MANGROVE_LEAVES => Kind::MangroveLeaves,
        BlockId::SHORT_GRASS | BlockId::FERN => Kind::ShortGrass,
        BlockId::GLOW_LICHEN => Kind::GlowLichen,
        BlockId::PINK_PETALS | BlockId::WILDFLOWERS => Kind::Petals,
        BlockId::SHORT_DRY_GRASS => Kind::DryGrass,
        BlockId::BUSH | BlockId::FIREFLY_BUSH => Kind::Bush,
        BlockId::DANDELION | BlockId::CLOSED_EYEBLOSSOM => Kind::Flower,
        BlockId::ROSE_BUSH | BlockId::SUNFLOWER | BlockId::LILAC | BlockId::PEONY => {
            Kind::TallFlower
        }
        BlockId::NETHERRACK => Kind::Netherrack,
        _ => return None,
    })
}

/// Give the block `state` of `kind` at `pos` one random tick.
pub(super) fn tick<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    kind: Kind,
    rng: &mut impl Rng,
) {
    match kind {
        Kind::Sapling(sapling) => trees::tick_sapling(world, pos, state, sapling, rng),
        Kind::Propagule => trees::tick_propagule(world, pos, state, rng),
        Kind::Mushroom => spread::tick_mushroom(world, pos, rng),
        Kind::Nylium => spread::tick_nylium(world, pos),
        Kind::Stem => crops::tick_stem(world, pos, state, rng),
        Kind::NetherWart => crops::tick_nether_wart(world, pos, state, rng),
        Kind::Cocoa => crops::tick_cocoa(world, pos, state, rng),
        Kind::BerryBush => crops::tick_berry_bush(world, pos, state, rng),
        Kind::Torchflower => crops::tick_torchflower(world, pos, state, rng),
        Kind::PitcherCrop => crops::tick_pitcher_crop(world, pos, state, rng),
        Kind::Cactus => columns::tick_cactus(world, pos, state, rng),
        Kind::Bamboo => columns::tick_bamboo(world, pos, state, rng),
        Kind::BambooShoot => columns::tick_bamboo_shoot(world, pos, rng),
        Kind::Climber(climber) => columns::tick_climber(world, pos, state, climber, rng),
        Kind::Vine => spread::tick_vine(world, pos, state, rng),
        Kind::ChorusFlower => spread::tick_chorus_flower(world, pos, state, rng),
        Kind::BuddingAmethyst => spread::tick_budding_amethyst(world, pos, rng),
        Kind::Azalea
        | Kind::Fungus
        | Kind::Moss
        | Kind::SugarCane
        | Kind::SeaPickle
        | Kind::BigDripleaf
        | Kind::SmallDripleaf
        | Kind::HangingMoss
        | Kind::Seagrass
        | Kind::MangroveLeaves
        | Kind::ShortGrass
        | Kind::GlowLichen
        | Kind::Petals
        | Kind::DryGrass
        | Kind::Bush
        | Kind::Flower
        | Kind::TallFlower
        | Kind::Netherrack => {}
    }
}

/// Use bone meal on the block `state` at `pos`. `None` for a block this
/// module has no bone meal rule for; else whether the bone meal is used up,
/// which it also is when the plant had a chance to grow and did not.
pub(super) fn bone_meal(world: &mut World, pos: IVec3, state: u32) -> Option<bool> {
    let kind = {
        let registry = &world.get_resource::<BlockRegistryResource>()?.0;
        kind(registry.get_by_runtime_id(state)?)?
    };
    let seed = world.get_resource_or_init::<EntityRandom>().0.next_u64();
    let mut rng = StdRng::seed_from_u64(seed);
    let used = crate::server::game::blocks::together::together(world, |world| {
        feed(&mut Live(world), pos, state, kind, &mut rng)
    })?;
    if used && kind == Kind::TallFlower {
        drop_flower(world, pos, state);
    }
    // Short grass grows also where it does not use the bone meal up.
    if used || world.block_at(pos) != Some(state) {
        // Inside a tool's use nothing has been told yet.
        crate::server::game::blocks::together::tell(world);
        crate::entity::mob::net::sound::level_event(
            world,
            pos.as_dvec3(),
            LEVEL_EVENT_PARTICLES_CROP_GROWTH,
            0,
        );
        crate::entity::mob::net::sound::play_level_sound(
            world,
            None,
            pos.as_dvec3() + DVec3::splat(0.5),
            "item.bone_meal.use",
            -1,
        );
    }
    Some(used)
}

/// The item of the tall flower `state` at `pos`, which stays (the public reference;
/// recorded was that the bone meal is used and the flower stands).
fn drop_flower(world: &mut World, pos: IVec3, state: u32) {
    let drops = world
        .get_resource::<crate::world::rules::GameRules>()
        .is_none_or(|rules| rules.do_tile_drops);
    let name = world
        .registry()
        .get_by_runtime_id(state)
        .map(|entry| entry.string_id.clone());
    if drops && let Some(flower) = name.and_then(|name| super::world_stack(world, &name, 1)) {
        super::block_drops::pop_resource(world, pos, flower);
    }
}

/// A mob with pollen passes over the block at `pos`: a crop, stem, berry bush
/// or cave vine there grows by one stage. Returns whether it did.
///
/// Provisional: which plants, and that each grows by one stage, are Java
/// Edition's `bee_growables`.
pub(crate) fn pollinate(world: &mut World, pos: IVec3) -> bool {
    let Some((block, state)) = block_id(world, pos).zip(world.block_at(pos)) else {
        return false;
    };
    let target = &mut Live(world);
    let grown = match block {
        BlockId::WHEAT
        | BlockId::CARROTS
        | BlockId::POTATOES
        | BlockId::BEETROOT
        | BlockId::MELON_STEM
        | BlockId::PUMPKIN_STEM => advance(target, pos, state, "growth", crops::LAST_CROP_GROWTH),
        BlockId::SWEET_BERRY_BUSH => {
            advance(target, pos, state, "growth", crops::RIPE_BERRY_GROWTH)
        }
        BlockId::TORCHFLOWER_CROP => crops::grow_torchflower(target, pos, state),
        BlockId::PITCHER_CROP => crops::grow_pitcher_crop(target, pos, state),
        BlockId::CAVE_VINES | BlockId::CAVE_VINES_HEAD_WITH_BERRIES => {
            return bone_meal(world, pos, state).unwrap_or(false);
        }
        _ => false,
    };
    if grown {
        crate::entity::mob::net::sound::level_event(
            world,
            pos.as_dvec3(),
            LEVEL_EVENT_PARTICLES_CROP_GROWTH,
            0,
        );
    }
    grown
}

/// A player placed a block at `pos`: a pale moss carpet climbs the walls beside
/// it, each with even chance (Java Edition; not measured on BDS).
pub(super) fn moss_placed(world: &mut World, pos: IVec3) {
    if !is(&*world, pos, BlockId::PALE_MOSS_CARPET) {
        return;
    }
    let seed = world.get_resource_or_init::<EntityRandom>().0.next_u64();
    let mut rng = StdRng::seed_from_u64(seed);
    if let Some(upper) = shade::climbing_moss(&*world, pos, || rng.r#gen::<bool>()) {
        super::blocks::set_block(world, pos + IVec3::Y, upper, false);
    }
}

/// [`bone_meal`] on any world.
fn feed<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    kind: Kind,
    rng: &mut impl Rng,
) -> Option<bool> {
    Some(match kind {
        // Never consume bone meal for a feature this build cannot place.
        #[cfg(not(feature = "java-data"))]
        Kind::Sapling(sapling)
            if sapling != trees::Sapling::Poplar
                && super::random_ticks::byte(world, state, "age_bit") == Some(true) =>
        {
            false
        }
        #[cfg(not(feature = "java-data"))]
        Kind::Propagule if super::random_ticks::byte(world, state, "hanging") != Some(true) => {
            false
        }
        Kind::Azalea | Kind::Mushroom | Kind::Fungus | Kind::Nylium | Kind::Moss
            if !cfg!(feature = "java-data") =>
        {
            false
        }
        // Grown with the crops (`item_use/on_block.rs`).
        Kind::Stem => return None,
        Kind::Sapling(sapling) => trees::feed_sapling(world, pos, state, sapling, rng),
        Kind::Propagule => trees::feed_propagule(world, pos, state, rng),
        Kind::Azalea => trees::feed_azalea(world, pos, rng),
        Kind::Mushroom => trees::feed_mushroom(world, pos, rng),
        Kind::Fungus => trees::feed_fungus(world, pos, rng),
        Kind::Nylium => trees::feed_nylium(world, pos, rng),
        Kind::Moss => trees::feed_moss(world, pos, rng),
        Kind::Cocoa => advance(world, pos, state, "age", crops::LAST_COCOA_AGE),
        Kind::BerryBush => advance(world, pos, state, "growth", crops::RIPE_BERRY_GROWTH),
        Kind::Torchflower => crops::grow_torchflower(world, pos, state),
        Kind::PitcherCrop => crops::grow_pitcher_crop(world, pos, state),
        Kind::SugarCane => columns::feed_sugar_cane(world, pos),
        Kind::Bamboo => columns::feed_bamboo(world, pos, rng),
        Kind::BambooShoot => columns::grow_bamboo_shoot(world, pos),
        Kind::Climber(climber) => columns::feed_climber(world, pos, state, climber, rng),
        Kind::SeaPickle => spread::feed_sea_pickle(world, pos, state, rng),
        Kind::BigDripleaf => shade::feed_big_dripleaf(world, pos, state),
        Kind::SmallDripleaf => shade::feed_small_dripleaf(world, pos, state, rng),
        Kind::HangingMoss => shade::feed_hanging_moss(world, pos),
        Kind::Seagrass => shade::feed_seagrass(world, pos, state),
        Kind::MangroveLeaves => shade::feed_mangrove_leaves(world, pos),
        Kind::ShortGrass => shade::feed_short_grass(world, pos, rng),
        Kind::GlowLichen => shade::feed_glow_lichen(world, pos, state, rng),
        Kind::Petals => shade::feed_petals(world, pos, state),
        Kind::DryGrass => flowers::feed_dry_grass(world, pos),
        Kind::Bush => flowers::feed_bush(world, pos, rng),
        Kind::Flower => flowers::feed_flower(world, pos, rng),
        // Its item comes in [`bone_meal`].
        Kind::TallFlower => true,
        Kind::Netherrack => flowers::feed_netherrack(world, pos, rng),
        Kind::NetherWart
        | Kind::Cactus
        | Kind::Vine
        | Kind::ChorusFlower
        | Kind::BuddingAmethyst => false,
    })
}

/// Whether `pos` is between the bottom and the top of the world. Blocks
/// outside read as air ([`BlockSource::block_at`]), but nothing grows there.
fn in_world(world: &impl BlockSource, pos: IVec3) -> bool {
    world.build_range().contains(&pos.y)
}

fn is(world: &impl BlockSource, pos: IVec3, block: BlockId) -> bool {
    block_id(world, pos) == Some(block)
}

/// Whether something can grow into `pos`: air in a loaded chunk.
fn empty(world: &impl BlockSource, pos: IVec3) -> bool {
    in_world(world, pos) && is(world, pos, BlockId::AIR)
}

/// How many blocks of `block` follow `pos` in direction `step`, up to `most`.
fn run(world: &impl BlockSource, pos: IVec3, step: IVec3, block: BlockId, most: i32) -> i32 {
    (1..=most)
        .take_while(|&i| is(world, pos + step * i, block))
        .count() as i32
}

/// The default state of `block` with `properties` set.
fn state_of(
    world: &impl BlockSource,
    block: BlockId,
    properties: &[(&str, StateValue)],
) -> Option<u32> {
    let start = world.registry().get(block.0)?.default_state_id;
    Some(properties.iter().fold(start, |state, &(name, value)| {
        with(world, state, name, value)
    }))
}

/// Set `block` with `properties` at `pos`, with block updates.
fn place<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    block: BlockId,
    properties: &[(&str, StateValue)],
) {
    if let Some(state) = state_of(world, block, properties) {
        set(world, pos, state);
    }
}

/// Raise the growth `property` of `state` at `pos` by one, up to `last`;
/// `false` when it is there already.
fn advance<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    property: &str,
    last: i32,
) -> bool {
    let Some(stage) = int(world, state, property).filter(|&stage| stage < last) else {
        return false;
    };
    let next = with(world, state, property, StateValue::Int(stage + 1));
    set(world, pos, next);
    true
}

/// `true` once in `n` on average.
fn one_in(rng: &mut impl Rng, n: u32) -> bool {
    rng.gen_range(0..n) == 0
}

/// `true` with probability `chance`.
fn roll(rng: &mut impl Rng, chance: f64) -> bool {
    rng.r#gen::<f64>() < chance
}
