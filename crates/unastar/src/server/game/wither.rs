//! Building the wither: three wither skeleton skulls on a T of four blocks of
//! soul sand or soul soil. The skull placed last builds it, whichever of the
//! three it is, from a player's hand or a dispenser.
//!
//! The T may stand, lie or hang in any direction, as a golem's body may
//! ([`super::golems`]); the two cells beside its foot must be air. The blocks
//! go without drops and the wither starts to grow ([`crate::entity::mob::boss`])
//! at the T's foot.
//!
//! No pack states the pattern and BDS was not asked: the shape, the empty
//! cells, the place and that nothing is built on Peaceful or in the lowest two
//! layers are Java Edition's.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::blocks::write_block;
use super::golems::{DIRECTIONS, clear_away};
use super::{block_actors, block_update};
use crate::dimension::build_range;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::Difficulty;

const WITHER: &str = "minecraft:wither";
const SKULL: &str = "minecraft:wither_skeleton_skull";
/// How far above the bottom of the T's foot the wither stands.
const LIFT: f64 = 0.55;

/// The T with one of its skulls in `skull`: its cells, the foot last. With
/// `whole` all three skulls must be there, else only the T.
fn built_at(blocks: &impl BlockSource, skull: IVec3, whole: bool) -> Option<[IVec3; 7]> {
    let is = |pos: IVec3, wanted: &[BlockId]| {
        blocks
            .block_at(pos)
            .and_then(|state| blocks.registry().block_id(state))
            .is_some_and(|block| wanted.contains(&block))
    };
    let soul = |pos| is(pos, &[BlockId::SOUL_SAND, BlockId::SOUL_SOIL]);
    let head = |pos| !whole || is(pos, &[BlockId::WITHER_SKELETON_SKULL]);
    for down in DIRECTIONS {
        for arm in [IVec3::X, IVec3::Y, IVec3::Z] {
            if arm.dot(down) != 0 {
                continue;
            }
            for along in -1..=1 {
                let top = skull + arm * along;
                let (chest, foot) = (top + down, top + down * 2);
                let body = [chest, chest - arm, chest + arm, foot];
                if body.into_iter().all(soul)
                    && [top, top - arm, top + arm].into_iter().all(head)
                    && [foot - arm, foot + arm]
                        .into_iter()
                        .all(|pos| is(pos, &[BlockId::AIR]))
                {
                    let [chest, left, right, foot] = body;
                    return Some([top, top - arm, top + arm, chest, left, right, foot]);
                }
            }
        }
    }
    None
}

/// Whether a wither may be built with a skull at `pos`.
fn allowed(world: &World, pos: IVec3) -> bool {
    pos.y >= build_range(world).start + 2
        && world.get_resource::<Difficulty>() != Some(&Difficulty::Peaceful)
}

/// A block was placed at `pos`: when it is the skull that completes a wither,
/// the blocks become the wither.
pub(super) fn block_placed(world: &mut World, pos: IVec3) {
    let placed = world
        .block_at(pos)
        .and_then(|state| world.registry().block_id(state));
    if placed != Some(BlockId::WITHER_SKELETON_SKULL) || !allowed(world, pos) {
        return;
    }
    let Some(built) = built_at(&*world, pos, true) else {
        return;
    };
    let foot = built[built.len() - 1];
    let feet = foot.as_dvec3() + DVec3::new(0.5, LIFT, 0.5);
    // The wither comes first: if it cannot, its blocks stay.
    if let Err(error) = spawn_mob(world, WITHER, feet, 0.0, SpawnCause::Spawned) {
        tracing::warn!(%error, "a built wither could not spawn");
        return;
    }
    clear_away(world, &built);
}

/// A dispenser puts a wither skeleton skull into the air at `pos`, on a T that
/// waits for its skulls: whether it did. It builds the wither when it is the
/// last one.
pub(super) fn skull_dispensed(world: &mut World, pos: IVec3) -> bool {
    if world.block_at(pos) != Some(*AIR)
        || !allowed(world, pos)
        || built_at(&*world, pos, false).is_none()
    {
        return false;
    }
    let Some(skull) = world.registry().default_state_id_by_name(SKULL) else {
        return false;
    };
    write_block(world, pos, skull, true);
    if let Some(actor) = block_actors::default_compound(SKULL, pos)
        && let Some(stored) = block_actors::write(world, pos, actor)
    {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
    block_update::world_changed(world, pos, false);
    block_placed(world, pos);
    true
}

#[cfg(test)]
mod tests;
