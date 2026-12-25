//! Water where it is too hot for it, the Nether (BDS 1.26.51,
//! `docs/research/dimensions-bds-1.26.51.md`, Q8):
//!
//! - the water of a bucket is gone at once, with a `fizz` in the middle of
//!   its cell, and the bucket is empty all the same;
//! - ice that melts or breaks leaves nothing, elsewhere it leaves water;
//! - a wet sponge set there is a dry one at once;
//! - water a command sets stays and flows as it does elsewhere.
//!
//! Commands, dispensers and a survival player's buckets, sponge and pickaxe do
//! the same. A creative player's bucket stays full. Cauldrons fill as elsewhere.
//! Not measured: ice broken with silk touch.

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};

use crate::dimension::{self, WaterRule};
use crate::entity::mob::net::sound::{level_event, play_level_sound};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::blocks::set_block;
use crate::server::game::types::BlockRegistryResource;

/// `LevelEvent` of a sponge that dries. Its place and data are provisional.
const DRIED: i32 = 3501;

/// Whether water does not last in `world`.
pub(crate) fn evaporates(world: &World) -> bool {
    dimension::rules(world).water == WaterRule::Evaporates
}

fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// The water poured into `pos` is heard to go.
pub(crate) fn fizz(world: &World, pos: IVec3) {
    play_level_sound(world, None, centre(pos), "fizz", -1);
}

/// What ice leaves in `world` when it melts.
pub(crate) fn melted_ice(world: &World) -> BlockId {
    if evaporates(world) {
        BlockId::AIR
    } else {
        BlockId::WATER
    }
}

/// The block `broken`, gone from `pos` without silk touch, leaves its water
/// there if it was ice with something under it: a block that stops movement or
/// a liquid (Java Edition's condition; BDS was measured over stone).
pub(crate) fn ice_broke(world: &mut World, pos: IVec3, broken: u32) {
    let Some(registry) = world.get_resource::<BlockRegistryResource>() else {
        return;
    };
    let registry = &registry.0;
    let was_ice = registry.is(broken, BlockId::ICE) || registry.is(broken, BlockId::FROSTED_ICE);
    if !was_ice || evaporates(world) {
        return;
    }
    let held = world.block_at(pos - IVec3::Y).is_some_and(|below| {
        registry.liquid_state(below).is_some()
            || registry
                .get_by_runtime_id(below)
                .is_some_and(|entry| entry.data.blocks_motion)
    });
    if held {
        set_block(world, pos, BlockId::WATER.0, false);
        super::live::wake_placed(world, pos);
    }
}

/// What `state` is once it is set at `pos`: a wet sponge is a dry one from the
/// start where water does not last, and clients never hear of the wet one.
pub(crate) fn dried(world: &World, pos: IVec3, state: u32) -> u32 {
    if !evaporates(world) || !world.registry().is(state, BlockId::WET_SPONGE) {
        return state;
    }
    level_event(world, centre(pos), DRIED, 0);
    BlockId::SPONGE.0
}
