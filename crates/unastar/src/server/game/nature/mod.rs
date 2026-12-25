//! Blocks with a life of their own beside growing: sponges, farmland and paths
//! that turn back to dirt, eyeblossoms, dripstone that drips and grows, potent
//! sulfur, and the blocks that rule who may build ([`zones`]).
//!
//! None of them is looked for: a change beside them ([`changed`]), a scheduled
//! block tick ([`check`]) or a random tick ([`random_tick`]) finds them.

use bevy_ecs::prelude::World;
use glam::IVec3;
use rand::Rng;

use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, LiquidKind, StateValue};
use crate::server::game::block_update::NEIGHBOURS;
use crate::server::game::blocks::{layer_at, write_block};
use crate::server::game::redstone::daylight;
use crate::server::game::scheduled::{is_scheduled, schedule};

pub(crate) mod dripstone;
mod eyeblossom;
pub(crate) mod farmland;
mod sponge;
mod sulfur;
pub(super) use sulfur::lift as lift_by_geysers;
#[cfg(test)]
mod tests;
pub(crate) mod zones;

/// The block type at `pos`.
fn block(world: &World, pos: IVec3) -> Option<BlockId> {
    world.registry().block_id(world.block_at(pos)?)
}

/// How deep the water at `pos` is, in a block of its own or in the liquid layer
/// of another: 0 is a source.
fn water_depth(world: &World, pos: IVec3) -> Option<u8> {
    let registry = world.registry();
    let depth = |state: u32| {
        registry
            .liquid_state(state)
            .filter(|liquid| liquid.kind == LiquidKind::Water)
            .map(|liquid| liquid.depth)
    };
    depth(world.block_at(pos)?).or_else(|| depth(layer_at(world, pos)?))
}

/// The block at `pos` changed (`placed`: one was set there): what lives there
/// and beside it looks at it in the next tick.
pub(crate) fn changed(world: &mut World, pos: IVec3, placed: bool) {
    match block(world, pos) {
        Some(BlockId::DAYLIGHT_DETECTOR | BlockId::DAYLIGHT_DETECTOR_INVERTED) if placed => {
            daylight::wake(world, pos);
        }
        Some(BlockId::SEA_PICKLE) => wake(world, pos),
        _ => {}
    }
    for at in NEIGHBOURS.map(|offset| pos + offset) {
        if matches!(
            block(world, at),
            Some(BlockId::DAYLIGHT_DETECTOR | BlockId::DAYLIGHT_DETECTOR_INVERTED)
        ) {
            daylight::wake(world, at);
        }
    }
    for at in std::iter::once(pos).chain(NEIGHBOURS.map(|offset| pos + offset)) {
        if matches!(
            block(world, at),
            Some(BlockId::SPONGE | BlockId::POTENT_SULFUR)
        ) {
            wake(world, at);
        }
    }
}

/// Look at the block at `pos` in the next tick, unless it waits already.
fn wake(world: &mut World, pos: IVec3) {
    if !is_scheduled(world, pos) {
        schedule(world, pos, 1);
    }
}

/// The tick due at `pos`, where `state` of `entry` stands. Whether the block is
/// one of this module.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    match entry.block_id() {
        BlockId::SPONGE => sponge::check(world, pos),
        BlockId::POTENT_SULFUR => sulfur::check(world, pos, entry, state),
        BlockId::OPEN_EYEBLOSSOM | BlockId::CLOSED_EYEBLOSSOM => {
            eyeblossom::check(world, pos);
        }
        BlockId::SEA_PICKLE => light_pickle(world, pos, entry, state),
        _ => return false,
    }
    true
}

/// The random tick of the block `state` at `pos`. Whether it is one of this
/// module.
pub(crate) fn random_tick(world: &mut World, pos: IVec3, state: u32, rng: &mut impl Rng) -> bool {
    match world.registry().block_id(state) {
        Some(BlockId::DAYLIGHT_DETECTOR | BlockId::DAYLIGHT_DETECTOR_INVERTED) => {
            daylight::wake(world, pos);
        }
        Some(BlockId::POTENT_SULFUR) => wake(world, pos),
        Some(BlockId::OPEN_EYEBLOSSOM | BlockId::CLOSED_EYEBLOSSOM) => {
            eyeblossom::random_tick(world, pos);
        }
        Some(BlockId::POINTED_DRIPSTONE) => dripstone::random_tick(world, pos, state, rng),
        _ => return false,
    }
    true
}

/// A sea pickle comes alive in water and dies out of it: with none in its own
/// block nor beside it, for generated ones stand in water that is not stored
/// with them.
///
/// Not measured on BDS 1.26.51 but for a pickle placed out of water, which is
/// dead (`testdata/bds-placements-plants_and_stacks.json`).
fn light_pickle(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) {
    let alive = water_depth(world, pos).is_some();
    let beside = || {
        NEIGHBOURS
            .iter()
            .any(|&offset| water_depth(world, pos + offset).is_some())
    };
    if !alive && beside() {
        return;
    }
    let dead = StateValue::Byte(u8::from(!alive));
    let next = entry.with_state_value(state, "dead_bit", dead);
    if let Some(next) = next.filter(|next| *next != state) {
        write_block(world, pos, next, false);
        crate::server::game::block_update::world_changed(world, pos, false);
    }
}
