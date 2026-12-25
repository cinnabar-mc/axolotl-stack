//! Plants that grow block by block in a column: cacti, sugar cane (by bone
//! meal), bamboo, kelp and the twisting, weeping and cave vines.

use glam::IVec3;
use rand::Rng;

use super::{
    BlockId, StateValue, block_id, empty, in_world, int, is, one_in, place, roll, run, set,
    state_of, with,
};
use crate::entity::systems::BlockSource;
use crate::registry::block::LiquidKind;
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::random_ticks::{CROP_MIN_LIGHT, LitTarget, byte, entry};

/// Tallest cactus or sugar cane that grows by itself.
const COLUMN_HEIGHT: i32 = 3;
/// A cactus of this age grows a block.
const LAST_CACTUS_AGE: i32 = 15;
/// The age at which a cactus may flower; a full column stops there.
const CACTUS_FLOWER_AGE: i32 = 8;

/// The top block of a cactus ages. Reaching [`CACTUS_FLOWER_AGE`] it flowers
/// with chance 0.1 (0.25 in a column three tall) and starts over; if it does
/// not, a shorter column goes on to grow a block and a full one stays at that
/// age for good (BDS 1.26.51, `random_ticks/random_cane.json`).
pub(super) fn tick_cactus<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    let above = pos + IVec3::Y;
    if !empty(world, above) {
        return;
    }
    let full = run(world, pos, IVec3::NEG_Y, BlockId::CACTUS, COLUMN_HEIGHT) + 1 >= COLUMN_HEIGHT;
    let age = int(world, state, "age").unwrap_or(0);
    if full && age >= CACTUS_FLOWER_AGE {
        return;
    }
    let grown = if age >= LAST_CACTUS_AGE {
        Some(BlockId::CACTUS)
    } else if age + 1 == CACTUS_FLOWER_AGE && roll(rng, if full { 0.25 } else { 0.1 }) {
        Some(BlockId::CACTUS_FLOWER)
    } else {
        None
    };
    let next = if grown.is_some() { 0 } else { age + 1 };
    let next = with(world, state, "age", StateValue::Int(next));
    set(world, pos, next);
    if let Some(grown) = grown {
        place(world, above, grown, &[]);
    }
}

/// Bone meal grows sugar cane to its full height at once.
pub(super) fn feed_sugar_cane<T: UpdateTarget>(world: &mut T, pos: IVec3) -> bool {
    let up = run(world, pos, IVec3::Y, BlockId::REEDS, COLUMN_HEIGHT);
    let down = run(world, pos, IVec3::NEG_Y, BlockId::REEDS, COLUMN_HEIGHT);
    let top = pos + IVec3::Y * up;
    let mut grew = false;
    for i in 1..=COLUMN_HEIGHT - (up + down + 1) {
        let at = top + IVec3::Y * i;
        if !empty(world, at) {
            break;
        }
        place(world, at, BlockId::REEDS, &[]);
        grew = true;
    }
    grew
}

/// Tallest bamboo.
const BAMBOO_HEIGHT: i32 = 16;
/// From this height a new top may be the last.
const BAMBOO_LAST_HEIGHT: i32 = 11;
const LEAVES: &str = "bamboo_leaf_size";
const THICKNESS: &str = "bamboo_stalk_thickness";
const NO_LEAVES: StateValue = StateValue::Str("no_leaves");
const SMALL_LEAVES: StateValue = StateValue::Str("small_leaves");
const LARGE_LEAVES: StateValue = StateValue::Str("large_leaves");
const THIN: StateValue = StateValue::Str("thin");
const THICK: StateValue = StateValue::Str("thick");
/// Set on a top that does not grow any more.
const BAMBOO_DONE: &str = "age_bit";

/// The bamboo state at `pos`.
fn bamboo_at(world: &impl BlockSource, pos: IVec3) -> Option<u32> {
    world
        .block_at(pos)
        .filter(|&state| world.registry().is(state, BlockId::BAMBOO))
}

fn value(world: &impl BlockSource, state: u32, property: &str) -> Option<StateValue> {
    entry(world, state)?.state_value(state, property)
}

/// Whether the bamboo top `state` at `pos` still grows, `height` tall.
fn bamboo_grows(world: &impl BlockSource, pos: IVec3, state: u32, height: i32) -> bool {
    height < BAMBOO_HEIGHT
        && byte(world, state, BAMBOO_DONE) != Some(true)
        && empty(world, pos + IVec3::Y)
}

pub(super) fn tick_bamboo<T: LitTarget>(world: &mut T, pos: IVec3, state: u32, rng: &mut impl Rng) {
    if !empty(world, pos + IVec3::Y) || !one_in(rng, 3) {
        return;
    }
    let height = run(world, pos, IVec3::NEG_Y, BlockId::BAMBOO, BAMBOO_HEIGHT) + 1;
    if bamboo_grows(world, pos, state, height) && world.light_now(pos + IVec3::Y) >= CROP_MIN_LIGHT
    {
        raise_bamboo(world, pos, state, height, rng);
    }
}

/// Bone meal grows bamboo by one or two blocks, from any of its blocks.
pub(super) fn feed_bamboo<T: UpdateTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let up = run(world, pos, IVec3::Y, BlockId::BAMBOO, BAMBOO_HEIGHT);
    let down = run(world, pos, IVec3::NEG_Y, BlockId::BAMBOO, BAMBOO_HEIGHT);
    let mut grew = false;
    for i in 0..rng.gen_range(1..=2) {
        let top = pos + IVec3::Y * (up + i);
        let height = up + down + 1 + i;
        let Some(state) = bamboo_at(world, top) else {
            break;
        };
        if !bamboo_grows(world, top, state, height) {
            break;
        }
        raise_bamboo(world, top, state, height, rng);
        grew = true;
    }
    grew
}

/// Grow a block on the bamboo top `state` at `top`, `height` tall so far. The
/// leaves move up with the top, and a stalk of three blocks thickens.
fn raise_bamboo<T: UpdateTarget>(
    world: &mut T,
    top: IVec3,
    state: u32,
    height: i32,
    rng: &mut impl Rng,
) {
    let (below, second) = (top - IVec3::Y, top - IVec3::Y * 2);
    let under = bamboo_at(world, below).zip(bamboo_at(world, second));
    let leafy =
        bamboo_at(world, below).is_some_and(|under| value(world, under, LEAVES) != Some(NO_LEAVES));
    if let Some((under, lowest)) = under.filter(|_| leafy) {
        let small = with(world, under, LEAVES, SMALL_LEAVES);
        let bare = with(world, lowest, LEAVES, NO_LEAVES);
        set(world, below, small);
        set(world, second, bare);
    }
    let thick = under.is_some() || value(world, state, THICKNESS) == Some(THICK);
    let done = height + 1 == BAMBOO_HEIGHT || height >= BAMBOO_LAST_HEIGHT && roll(rng, 0.25);
    place(
        world,
        top + IVec3::Y,
        BlockId::BAMBOO,
        &[
            (LEAVES, if leafy { LARGE_LEAVES } else { SMALL_LEAVES }),
            (THICKNESS, if thick { THICK } else { THIN }),
            (BAMBOO_DONE, StateValue::Byte(u8::from(done))),
        ],
    );
    if !thick {
        return;
    }
    for i in 0..height {
        let at = top - IVec3::Y * i;
        let Some(stalk) = bamboo_at(world, at) else {
            break;
        };
        if value(world, stalk, THICKNESS) == Some(THICK) {
            break;
        }
        let thickened = with(world, stalk, THICKNESS, THICK);
        set(world, at, thickened);
    }
}

pub(super) fn tick_bamboo_shoot<T: LitTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) {
    if one_in(rng, 3) && world.light_now(pos + IVec3::Y) >= CROP_MIN_LIGHT {
        grow_bamboo_shoot(world, pos);
    }
}

/// A bamboo shoot with room above becomes bamboo two blocks tall.
pub(super) fn grow_bamboo_shoot<T: UpdateTarget>(world: &mut T, pos: IVec3) -> bool {
    let above = pos + IVec3::Y;
    if !empty(world, above) {
        return false;
    }
    let thin = |leaves| [(LEAVES, leaves), (THICKNESS, THIN)];
    place(world, pos, BlockId::BAMBOO, &thin(NO_LEAVES));
    place(world, above, BlockId::BAMBOO, &thin(SMALL_LEAVES));
    true
}

/// A plant that grows at its head, away from what it stands on or hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::server::game) enum Climber {
    Kelp,
    TwistingVines,
    WeepingVines,
    CaveVines,
}

/// The age at which a head stops growing.
const LAST_CLIMBER_AGE: i32 = 25;
/// Chance that a new cave vine head carries glow berries.
const GLOW_BERRY_CHANCE: f64 = 0.11;
/// Chance that bone meal grows the nether vines by one more block; it falls
/// by the same factor with each.
const NETHER_VINE_FALLOFF: f64 = 0.826;

impl Climber {
    fn age(self) -> &'static str {
        match self {
            Self::Kelp => "kelp_age",
            Self::TwistingVines => "twisting_vines_age",
            Self::WeepingVines => "weeping_vines_age",
            Self::CaveVines => "growing_plant_age",
        }
    }

    /// Where it grows.
    fn step(self) -> IVec3 {
        match self {
            Self::Kelp | Self::TwistingVines => IVec3::Y,
            Self::WeepingVines | Self::CaveVines => IVec3::NEG_Y,
        }
    }

    /// Chance that a random tick grows it.
    fn chance(self) -> f64 {
        match self {
            Self::Kelp => 0.14,
            _ => 0.1,
        }
    }

    fn owns(self, block: BlockId) -> bool {
        match self {
            Self::Kelp => block == BlockId::KELP,
            Self::TwistingVines => block == BlockId::TWISTING_VINES,
            Self::WeepingVines => block == BlockId::WEEPING_VINES,
            Self::CaveVines => matches!(
                block,
                BlockId::CAVE_VINES
                    | BlockId::CAVE_VINES_BODY_WITH_BERRIES
                    | BlockId::CAVE_VINES_HEAD_WITH_BERRIES
            ),
        }
    }

    /// Whether it can grow into `pos`: kelp into water, the vines into air.
    fn fits(self, world: &impl BlockSource, pos: IVec3) -> bool {
        match self {
            Self::Kelp => {
                in_world(pos)
                    && world
                        .block_at(pos)
                        .and_then(|state| world.registry().liquid_state(state))
                        .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
            }
            _ => empty(world, pos),
        }
    }

    /// The head of the plant `pos` is part of.
    fn head(self, world: &impl BlockSource, pos: IVec3) -> IVec3 {
        let mut head = pos;
        // Ends at the edge of the world at the latest: it is air out there.
        while block_id(world, head + self.step()).is_some_and(|block| self.owns(block)) {
            head += self.step();
        }
        head
    }
}

pub(super) fn tick_climber<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    climber: Climber,
    rng: &mut impl Rng,
) {
    let young = int(world, state, climber.age()).is_some_and(|age| age < LAST_CLIMBER_AGE);
    if young && roll(rng, climber.chance()) {
        extend(world, pos, climber, rng);
    }
}

/// Grow a block past the head at `head`, one step older; `false` without
/// room.
fn extend<T: UpdateTarget>(
    world: &mut T,
    head: IVec3,
    climber: Climber,
    rng: &mut impl Rng,
) -> bool {
    let next = head + climber.step();
    if !climber.fits(world, next) {
        return false;
    }
    let age = world
        .block_at(head)
        .and_then(|state| int(world, state, climber.age()))
        .unwrap_or(0);
    let grown = match climber {
        Climber::Kelp => BlockId::KELP,
        Climber::TwistingVines => BlockId::TWISTING_VINES,
        Climber::WeepingVines => BlockId::WEEPING_VINES,
        Climber::CaveVines if roll(rng, GLOW_BERRY_CHANCE) => BlockId::CAVE_VINES_HEAD_WITH_BERRIES,
        Climber::CaveVines => BlockId::CAVE_VINES,
    };
    if is(world, head, BlockId::CAVE_VINES_HEAD_WITH_BERRIES) {
        place(
            world,
            head,
            BlockId::CAVE_VINES_BODY_WITH_BERRIES,
            &[(climber.age(), StateValue::Int(age))],
        );
    }
    // Kelp stands in a source, also where the water was flowing (BDS 1.26.51
    // leaves one behind when kelp breaks, `block_updates/support.json`), and
    // the liquid layer only keeps a source that is there already.
    let flowing = world
        .block_at(next)
        .and_then(|state| world.registry().liquid_state(state))
        .is_some_and(|liquid| liquid.depth != 0);
    if flowing
        && let Some(source) = state_of(
            world,
            BlockId::WATER,
            &[("liquid_depth", StateValue::Int(0))],
        )
    {
        world.write(next, source);
    }
    let age = (age + 1).min(LAST_CLIMBER_AGE);
    place(world, next, grown, &[(climber.age(), StateValue::Int(age))]);
    true
}

/// Bone meal gives the clicked cave vine berries, kelp one block and the
/// nether vines several.
pub(super) fn feed_climber<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    climber: Climber,
    rng: &mut impl Rng,
) -> bool {
    if climber == Climber::CaveVines {
        if !is(world, pos, BlockId::CAVE_VINES) {
            return false;
        }
        let ripe = if climber.head(world, pos) == pos {
            BlockId::CAVE_VINES_HEAD_WITH_BERRIES
        } else {
            BlockId::CAVE_VINES_BODY_WITH_BERRIES
        };
        let age = int(world, state, climber.age()).unwrap_or(0);
        place(world, pos, ripe, &[(climber.age(), StateValue::Int(age))]);
        return true;
    }
    let mut head = climber.head(world, pos);
    let mut chance = 1.0;
    let mut grew = false;
    // The chance falls to nothing within some dozens of blocks.
    while roll(rng, chance) && extend(world, head, climber, rng) {
        grew = true;
        if climber == Climber::Kelp {
            break;
        }
        head += climber.step();
        chance *= NETHER_VINE_FALLOFF;
    }
    grew
}
