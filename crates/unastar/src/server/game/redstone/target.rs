//! Target blocks: a projectile that hits one makes it give power for a moment,
//! the more the nearer the hit is to the middle of the face.
//!
//! Its power is in no block state, so the circuit keeps it
//! ([`super::Redstone::give_out`]) until the block's scheduled tick.
//!
//! Not measured on BDS 1.26.51: strengths and times are Java Edition's, whose
//! numbers the Minecraft Wiki gives for Bedrock too.

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};

use super::live::give_out;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId};
use crate::server::game::scheduled::{is_scheduled, schedule};

/// Ticks an arrow or trident keeps a target powered.
const ARROW_TICKS: u64 = 20;
/// Ticks any other projectile does.
const OTHER_TICKS: u64 = 8;

/// The power of a hit at `at` on the block at `pos`: 15 in the middle of the
/// face, one less for each fifteenth of the way out to its edge, at least 1.
fn strength(pos: IVec3, at: DVec3) -> u8 {
    let mut off = (at - pos.as_dvec3() - DVec3::splat(0.5)).abs().to_array();
    // The largest of the three is the way to the face itself.
    off.sort_by(f64::total_cmp);
    let share = ((0.5 - off[1]) / 0.5).clamp(0.0, 1.0);
    ((15.0 * share).ceil() as u8).max(1)
}

/// A projectile hit the block at `pos` at `at`: a target gives power, unless it
/// still does so for an earlier hit.
pub(crate) fn struck(world: &mut World, pos: IVec3, at: DVec3, arrow: bool) {
    let target = world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::TARGET));
    if !target || is_scheduled(world, pos) {
        return;
    }
    give_out(world, pos, strength(pos, at));
    schedule(world, pos, if arrow { ARROW_TICKS } else { OTHER_TICKS });
}

/// The tick due at `pos`: a target there gives no more power. Whether it is one.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry) -> bool {
    if entry.block_id() != BlockId::TARGET {
        return false;
    }
    give_out(world, pos, 0);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_of_a_target_is_worth_the_most() {
        let pos = IVec3::new(-3, 64, 7);
        let face = |x: f64, y: f64| pos.as_dvec3() + DVec3::new(x, y, 0.0);
        assert_eq!(strength(pos, face(0.5, 0.5)), 15);
        assert_eq!(strength(pos, face(0.5, 0.75)), 8);
        assert_eq!(strength(pos, face(0.01, 0.5)), 1);
        assert_eq!(strength(pos, face(1.0, 1.0)), 1);
        let top = pos.as_dvec3() + DVec3::new(0.5, 1.0, 0.25);
        assert_eq!(strength(pos, top), 8);
    }
}
