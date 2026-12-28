//! Scaffolding: how far each block is from what holds it, and what happens to
//! one that nothing holds.
//!
//! `stability` is 0 on a block that holds it and one more for every step
//! sideways from there, up to 7: held by nothing. Going up a column keeps it.
//!
//! BDS 1.26.51 (`crates/unastar-data/data/measured/`):
//!
//! - a block set with any stability on stone stores 0, with `stability_check`
//!   off; a check soon after turns that on (`block_updates/support.json` reads
//!   it still off a tick after the block was set, `pistons/pistons_blocks.json`
//!   on);
//! - a checked block that loses its hold breaks into its item, an unchecked one
//!   leaves without (`support.json`: the item shows in every row whose block
//!   had been checked and in no other): it falls, as a block set out of reach
//!   does in Java Edition;
//! - one on redstone dust, which does not hold it and which nothing falls
//!   through, stays with stability 7 (`redstone/redstone_dust_cut.json`).
//!
//! What holds it below is a full top face here; BDS is measured on stone, grass
//! and dust only. The checks are spread over the ticks: a scaffold that changes
//! only asks for its neighbours to be looked at, so a tower comes down a step
//! at a time and no tick follows it to the end.

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::NEIGHBOURS;
use super::plants::full_face;
use super::support::Face;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_use::schedule;
use crate::server::game::blocks::{pop_block, write_block};
use crate::server::game::falling;

/// Ticks from setting a block to its check: `support.json` finds it unchecked one tick
/// after it was set.
pub(crate) const CHECK_TICKS: u64 = 2;

/// Ticks from a change beside it to the check: a column comes down a block a tick, the
/// first in the tick after its ground went (`technical/event_queue.json`, `kind
/// scaffolding`).
const WOKEN_TICKS: u64 = 1;

/// The stability of scaffolding nothing holds.
pub(crate) const UNHELD: i32 = 7;

const SIDES: [IVec3; 4] = [IVec3::NEG_Z, IVec3::Z, IVec3::NEG_X, IVec3::X];

fn is_scaffold(blocks: &impl BlockSource, pos: IVec3) -> bool {
    blocks
        .block_at(pos)
        .is_some_and(|state| blocks.registry().is(state, BlockId::SCAFFOLDING))
}

fn stored(entry: &BlockEntry, state: u32) -> i32 {
    match entry.state_value(state, "stability") {
        Some(StateValue::Int(stability)) => stability,
        _ => UNHELD,
    }
}

/// The stability of the scaffolding at `pos`; `None` for another block.
fn stability_at(blocks: &impl BlockSource, pos: IVec3) -> Option<i32> {
    let state = blocks.block_at(pos)?;
    let entry = blocks.registry().get_by_runtime_id(state)?;
    (entry.block_id() == BlockId::SCAFFOLDING).then(|| stored(entry, state))
}

/// The stability scaffolding at `pos` gets from the blocks around it; `None`
/// when it depends on a chunk that is not loaded.
fn stability(blocks: &impl BlockSource, pos: IVec3) -> Option<i32> {
    let mut least = match stability_at(blocks, pos - IVec3::Y) {
        Some(below) => below,
        None if full_face(blocks, pos, Face::Down)
            || blocks
                .block_at(pos - IVec3::Y)
                .is_some_and(|below| blocks.registry().is(below, BlockId::CAULDRON)) =>
        {
            0
        }
        None => UNHELD,
    };
    for side in SIDES {
        if let Some(beside) = stability_at(blocks, pos + side) {
            least = least.min(beside + 1);
        }
    }
    let unknown = SIDES
        .iter()
        .any(|side| blocks.block_at(pos + *side).is_none());
    (least < UNHELD || !unknown).then_some(least.min(UNHELD))
}

/// `state` as it stands at `pos`: with a `bottom`, in the state since 1.26.60, where it
/// hangs beside what holds it and has no scaffolding under it. As BDS 1.26.71 saves
/// it (`docs/research/changes-bds-1.26.71.md`).
pub(super) fn with_bottom(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
) -> u32 {
    let hangs = stored(entry, state) > 0 && !is_scaffold(blocks, pos - IVec3::Y);
    entry
        .with_state_value(state, "bottom", StateValue::Byte(hangs.into()))
        .unwrap_or(state)
}

fn with(entry: &BlockEntry, state: u32, stability: i32, checked: bool) -> u32 {
    entry
        .with_state_value(state, "stability", StateValue::Int(stability))
        .and_then(|state| {
            entry.with_state_value(state, "stability_check", StateValue::Byte(checked.into()))
        })
        .unwrap_or(state)
}

fn is_checked(entry: &BlockEntry, state: u32) -> bool {
    entry.state_value(state, "stability_check") == Some(StateValue::Byte(1))
}

/// The scaffolding `state` as it is stored when it is set or placed at `pos`:
/// with its stability there. A player may place one that nothing holds; it falls
/// (`block_clicks.json`).
pub(crate) fn set(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry, state: u32) -> u32 {
    let stability = stability(blocks, pos).unwrap_or_else(|| stored(entry, state));
    let state = with(entry, state, stability, is_checked(entry, state));
    with_bottom(blocks, pos, entry, state)
}

/// Where scaffolding clicked onto scaffolding at `clicked` goes: on top of its
/// column, or, clicked on its top `face`, to the end of its row the way the
/// player looks, at most [`UNHELD`] blocks out. `None` without room.
///
/// Java Edition's rule, that of a player who does not sneak; not measured on
/// BDS.
pub(crate) fn extended(
    blocks: &impl BlockSource,
    clicked: IVec3,
    face: u8,
    yaw: f32,
) -> Option<IVec3> {
    const TOP: u8 = 1;
    let (step, most) = if face == TOP {
        let out = crate::server::game::placement::Horizontal::from_yaw(yaw).step();
        (out, UNHELD)
    } else {
        (IVec3::Y, blocks.build_range().len() as i32)
    };
    (1..=most)
        .map(|far| clicked + step * far)
        .find(|&at| !is_scaffold(blocks, at))
}

/// The block at `pos` changed: check the scaffolding there and beside it.
pub(crate) fn changed(world: &mut World, pos: IVec3) {
    if is_scaffold(&*world, pos) {
        schedule(world, pos, CHECK_TICKS);
    }
    wake(world, pos);
}

/// Check the scaffolding around `pos`.
fn wake(world: &mut World, pos: IVec3) {
    for offset in NEIGHBOURS {
        if is_scaffold(&*world, pos + offset) {
            schedule(world, pos + offset, WOKEN_TICKS);
        }
    }
}

/// The check due at `pos`, where `state` of `entry` stands. Whether the block
/// is scaffolding.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if entry.block_id() != BlockId::SCAFFOLDING {
        return false;
    }
    let Some(stability) = stability(&*world, pos) else {
        return true;
    };
    let old = stored(entry, state);
    if stability == UNHELD {
        if is_checked(entry, state) && old < UNHELD {
            pop_block(world, pos, state);
            super::world_changed(world, pos, false);
            return true;
        }
        if falling::is_free(world, pos - IVec3::Y) {
            falling::start_falling(world, pos, with(entry, state, UNHELD, false), None);
            return true;
        }
    }
    let next = with(entry, state, stability, true);
    let next = with_bottom(&*world, pos, entry, next);
    if next != state {
        write_block(world, pos, next, false);
        if stability != old {
            wake(world, pos);
        }
    }
    true
}
