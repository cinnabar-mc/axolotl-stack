//! What bone meal does to the small plants that only it makes more of (BDS 1.26.51,
//! `unastar-data/data/measured/plants/bone_meal.json`, 240 clicks on each).

use glam::IVec3;
use rand::Rng;

use super::super::block_update::{NEIGHBOURS, support};
use super::{UpdateTarget, block_id, empty, is, one_in, roll, set, state_of};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;

/// Walks from a flower that look for a place for another one.
const FLOWER_WALKS: i32 = 8;
/// Chance that a walk that found one leaves a flower there. With the number and length
/// of the walks fitted to how many came and how far away.
const FLOWER_CHANCE: f64 = 0.5;

/// Whether `block` can grow in the air at `pos`; its state there.
fn fits(world: &impl BlockSource, pos: IVec3, block: BlockId) -> Option<u32> {
    let state = state_of(world, block, &[])?;
    let entry = world.registry().get_by_runtime_id(state)?;
    (empty(world, pos) && support::stays(world, pos, entry, state)).then_some(state)
}

/// Short dry grass becomes the tall kind.
pub(super) fn feed_dry_grass<T: UpdateTarget>(world: &mut T, pos: IVec3) -> bool {
    let tall = state_of(world, BlockId::TALL_DRY_GRASS, &[]);
    if let Some(tall) = tall {
        set(world, pos, tall);
    }
    tall.is_some()
}

/// One more bush on a side of the one at `pos` where there is room, but never on the west
/// one: none of the 474 on BDS came up there, about as many on each other side.
pub(super) fn feed_bush<T: UpdateTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let Some(block) = block_id(world, pos) else {
        return false;
    };
    let room: Vec<(IVec3, u32)> = NEIGHBOURS
        .into_iter()
        .filter(|&side| side.y == 0 && side != IVec3::NEG_X)
        .filter_map(|side| Some((pos + side, fits(world, pos + side, block)?)))
        .collect();
    if room.is_empty() {
        return false;
    }
    let (at, state) = room[rng.gen_range(0..room.len())];
    set(world, at, state);
    true
}

/// More flowers around the one at `pos`, up to three blocks away; one in eight of a
/// dandelion's is a poppy.
pub(super) fn feed_flower<T: UpdateTarget>(world: &mut T, pos: IVec3, rng: &mut impl Rng) -> bool {
    let Some(block) = block_id(world, pos) else {
        return false;
    };
    for walk in 0..FLOWER_WALKS {
        let steps = walk * 3 / FLOWER_WALKS + 1;
        let at = (0..steps).fold(pos, |at, _| {
            at + IVec3::new(rng.gen_range(-1..=1), 0, rng.gen_range(-1..=1))
        });
        let flower = if block == BlockId::DANDELION && one_in(rng, 8) {
            BlockId::POPPY
        } else {
            block
        };
        if roll(rng, FLOWER_CHANCE)
            && let Some(state) = fits(world, at, flower)
        {
            set(world, at, state);
        }
    }
    true
}

/// Netherrack turns into a nylium beside it, if nothing is on it. That it takes either
/// where both are, and one at a corner too, is Java Edition's rule.
pub(super) fn feed_netherrack<T: UpdateTarget>(
    world: &mut T,
    pos: IVec3,
    rng: &mut impl Rng,
) -> bool {
    if !empty(world, pos + IVec3::Y) {
        return false;
    }
    let beside = |nylium| {
        (-1..=1).any(|x| {
            (-1..=1).any(|y| (-1..=1).any(|z| is(world, pos + IVec3::new(x, y, z), nylium)))
        })
    };
    let nylium = match (
        beside(BlockId::CRIMSON_NYLIUM),
        beside(BlockId::WARPED_NYLIUM),
    ) {
        (true, true) if rng.r#gen() => BlockId::WARPED_NYLIUM,
        (true, _) => BlockId::CRIMSON_NYLIUM,
        (false, true) => BlockId::WARPED_NYLIUM,
        (false, false) => return false,
    };
    if let Some(state) = state_of(world, nylium, &[]) {
        set(world, pos, state);
    }
    true
}
