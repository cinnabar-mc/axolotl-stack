//! Crops that are not in `random_ticks`: stems and their fruit, nether wart,
//! cocoa, sweet berries, torchflowers and pitcher plants.
//!
//! The crop stages in use come from the vanilla resource pack: two pictures
//! of a torchflower crop, five of a pitcher crop with an upper half from the
//! fourth on. Growth values past them exist but are never reached.

use glam::IVec3;
use rand::Rng;

use super::{BlockId, StateValue, advance, empty, is, one_in, place};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockEntry;
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::block_update::support::Face;
use crate::server::game::random_ticks::{
    CROP_MIN_LIGHT, LitTarget, block_id, byte, entry, growth_speed, int, set, with,
};

/// Last stage of a stem; it bears fruit from there.
const LAST_STEM_GROWTH: i32 = 7;
/// Last stage of wheat, carrots, potatoes, beetroots and stems.
pub(super) const LAST_CROP_GROWTH: i32 = LAST_STEM_GROWTH;
/// The side a stem's fruit is on, and its `facing_direction` (0: no fruit).
const STEM_SIDES: [(Face, i32); 4] = [
    (Face::North, 2),
    (Face::South, 3),
    (Face::West, 4),
    (Face::East, 5),
];

pub(super) const LAST_COCOA_AGE: i32 = 2;
/// Last stage of a sweet berry bush, with the most berries.
pub(super) const RIPE_BERRY_GROWTH: i32 = 3;
const LAST_WART_AGE: i32 = 3;
/// Last stage of a torchflower crop before it is a torchflower.
const LAST_TORCHFLOWER_GROWTH: i32 = 1;
const LAST_PITCHER_GROWTH: i32 = 4;
/// First stage of a pitcher crop that is two blocks tall.
const TALL_PITCHER_GROWTH: i32 = 3;

/// The growth roll of a crop: enough light, then the chance the measured
/// crops have.
fn rolls(world: &impl LitTarget, pos: IVec3, rng: &mut impl Rng) -> bool {
    if world.light_now(pos) < CROP_MIN_LIGHT {
        return false;
    }
    let Some(crop) = block_id(world, pos) else {
        return false;
    };
    let range = (25.0 / growth_speed(world, pos, crop)) as i32;
    rng.gen_range(0..=range) == 0
}

/// The fruit of a stem.
fn fruit(stem: BlockId) -> Option<BlockId> {
    match stem {
        BlockId::MELON_STEM => Some(BlockId::MELON_BLOCK),
        BlockId::PUMPKIN_STEM => Some(BlockId::PUMPKIN),
        _ => None,
    }
}

/// A grown stem puts its fruit on a random side when there is room for it on
/// farmland or a dirt-like block, and points at it.
pub(super) fn tick_stem<T: LitTarget>(world: &mut T, pos: IVec3, state: u32, rng: &mut impl Rng) {
    if !rolls(world, pos, rng) || advance(world, pos, state, "growth", LAST_STEM_GROWTH) {
        return;
    }
    let Some(fruit) = block_id(world, pos).and_then(fruit) else {
        return;
    };
    let facing = int(world, state, "facing_direction").unwrap_or(0);
    let bears = STEM_SIDES
        .iter()
        .any(|&(side, value)| value == facing && is(world, pos + side.offset(), fruit));
    if bears {
        return;
    }
    let (side, facing) = STEM_SIDES[rng.gen_range(0..STEM_SIDES.len())];
    let at = pos + side.offset();
    let soil = world
        .block_at(at - IVec3::Y)
        .and_then(|soil| entry(world, soil))
        .is_some_and(|soil| soil.has_tag("dirt"));
    if !soil || !empty(world, at) {
        return;
    }
    place(world, at, fruit, &[]);
    let pointing = with(world, state, "facing_direction", StateValue::Int(facing));
    set(world, pos, pointing);
}

/// The state of `entry` at `pos` after the block on its side `from` changed:
/// a stem whose fruit is gone stops pointing at it, so it bears again. Other
/// blocks keep `state`.
pub(in crate::server::game) fn stem_after(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    from: Face,
) -> u32 {
    let Some(fruit) = fruit(entry.block_id()) else {
        return state;
    };
    let pointed = STEM_SIDES.iter().any(|&(side, facing)| {
        side == from
            && entry.state_value(state, "facing_direction") == Some(StateValue::Int(facing))
    });
    let there = blocks
        .block_at(pos + from.offset())
        .is_none_or(|block| blocks.registry().is(block, fruit));
    if !pointed || there {
        return state;
    }
    entry
        .with_state_value(state, "facing_direction", StateValue::Int(0))
        .unwrap_or(state)
}

pub(super) fn tick_nether_wart<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    if one_in(rng, 10) {
        advance(world, pos, state, "age", LAST_WART_AGE);
    }
}

pub(super) fn tick_cocoa<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    if one_in(rng, 5) {
        advance(world, pos, state, "age", LAST_COCOA_AGE);
    }
}

pub(super) fn tick_berry_bush<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    if one_in(rng, 5) && world.light_now(pos) >= CROP_MIN_LIGHT {
        advance(world, pos, state, "growth", RIPE_BERRY_GROWTH);
    }
}

pub(super) fn tick_torchflower<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    if rolls(world, pos, rng) {
        grow_torchflower(world, pos, state);
    }
}

/// One stage on; past the last one the crop is a torchflower.
pub(super) fn grow_torchflower<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) -> bool {
    if !advance(world, pos, state, "growth", LAST_TORCHFLOWER_GROWTH) {
        place(world, pos, BlockId::TORCHFLOWER, &[]);
    }
    true
}

pub(super) fn tick_pitcher_crop<T: LitTarget>(
    world: &mut T,
    pos: IVec3,
    state: u32,
    rng: &mut impl Rng,
) {
    // The lower half grows for both.
    if byte(world, state, "upper_block_bit") != Some(true) && rolls(world, pos, rng) {
        grow_pitcher_crop(world, pos, state);
    }
}

/// One stage on, from either half; a stage two blocks tall needs room above.
/// `false` when it is grown or has none.
pub(super) fn grow_pitcher_crop<T: UpdateTarget>(world: &mut T, pos: IVec3, state: u32) -> bool {
    let lower = if byte(world, state, "upper_block_bit") == Some(true) {
        pos - IVec3::Y
    } else {
        pos
    };
    if !is(world, lower, BlockId::PITCHER_CROP) {
        return false;
    }
    let Some(growth) = world
        .block_at(lower)
        .and_then(|state| int(world, state, "growth"))
        .filter(|&growth| growth < LAST_PITCHER_GROWTH)
    else {
        return false;
    };
    let next = growth + 1;
    let upper = lower + IVec3::Y;
    if next >= TALL_PITCHER_GROWTH
        && !(empty(world, upper) || is(world, upper, BlockId::PITCHER_CROP))
    {
        return false;
    }
    let half = |upper: u8| {
        [
            ("growth", StateValue::Int(next)),
            ("upper_block_bit", StateValue::Byte(upper)),
        ]
    };
    place(world, lower, BlockId::PITCHER_CROP, &half(0));
    if next >= TALL_PITCHER_GROWTH {
        place(world, upper, BlockId::PITCHER_CROP, &half(1));
    }
    true
}
