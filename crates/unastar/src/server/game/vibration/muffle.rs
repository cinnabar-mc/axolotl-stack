//! Wool. A block of wool between a vibration and its listener stops it, and
//! what is placed, broken or walked on as wool or carpet makes none.
//!
//! The vanilla pack says so for the wool slabs and stairs
//! (`can_occlude_vibrations`, `can_dampen_vibrations`); for wool and carpets,
//! which it ships no document for, it is the Minecraft Wiki's rule. How the
//! line is drawn is Java Edition's: six lines, each from a hair beside the
//! middle of the block the vibration starts in to the middle of the
//! listener's, and it is stopped only if wool lies on all six.

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::entity::mob::ai::sensing::segment_clear;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockEntry;

/// How far beside the middle each line starts.
const BESIDE: f64 = 1.0e-5;

/// Wool in any shape: blocks, slabs and stairs.
pub(super) fn is_wool(block: &BlockEntry) -> bool {
    block.string_id.contains("_wool")
}

/// Whether a vibration that has to do with the block `state` is not heard.
pub(super) fn dampens(world: &World, state: u32) -> bool {
    world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|block| {
            is_wool(block)
                || (block.string_id.ends_with("_carpet")
                    && !block.string_id.ends_with("moss_carpet"))
        })
}

/// Whether wool keeps what happens at `from` from a listener at `to`. An
/// unloaded block does too.
pub(super) fn muffled(world: &World, from: DVec3, to: DVec3) -> bool {
    let middle = |point: DVec3| point.floor() + DVec3::splat(0.5);
    let (from, to) = (middle(from), middle(to));
    let sides = [
        DVec3::X,
        DVec3::NEG_X,
        DVec3::Y,
        DVec3::NEG_Y,
        DVec3::Z,
        DVec3::NEG_Z,
    ];
    sides.into_iter().all(|side| {
        !segment_clear(from + side * BESIDE, to, |cell| {
            world
                .block_at(cell)
                .and_then(|state| world.registry().get_by_runtime_id(state))
                .is_none_or(is_wool)
        })
    })
}
