//! Pointed dripstone and sulfur spikes: which way they point, how thick each
//! segment of a column is, what holds them, and the fall of a hanging one.
//!
//! BDS 1.26.51: a spike stands on the block below it or hangs from the one
//! above and goes when that goes (`block_updates/support.json`); every
//! thickness a lone spike is set with becomes `tip` at the next change beside
//! it (`redstone/redstone_dust_blocks.json`, all five of the sulfur spike).
//! The thickness along a column is the one the world generator builds. Java
//! Edition's rules fill in the rest: a full face holds a spike, two tips that
//! meet become `merge`, and a hanging column falls when it loses its hold.

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::plants::full_face;
use super::support::Face;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};

pub(crate) fn is_spike(entry: &BlockEntry) -> bool {
    matches!(
        entry.block_id(),
        BlockId::POINTED_DRIPSTONE | BlockId::SULFUR_SPIKE
    )
}

/// Whether the spike `state` hangs (points down).
pub(crate) fn hangs(entry: &BlockEntry, state: u32) -> bool {
    entry.state_value(state, "hanging") == Some(StateValue::Byte(1))
}

/// Whether `state` ends its column.
pub(crate) fn is_tip(entry: &BlockEntry, state: u32) -> bool {
    matches!(
        entry.state_value(state, "dripstone_thickness"),
        Some(StateValue::Str("tip" | "merge"))
    )
}

/// The block at `pos`, when it is the same kind of spike.
fn spike_at(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry) -> Option<u32> {
    blocks
        .block_at(pos)
        .filter(|state| (entry.min_state_id..=entry.max_state_id).contains(state))
}

/// The side a spike is held on.
fn root(hanging: bool) -> Face {
    if hanging { Face::Up } else { Face::Down }
}

/// Whether a spike of `entry` pointing that way is held at `pos`: by the full
/// face behind it or by the next segment of its column.
pub(crate) fn holds(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    hanging: bool,
) -> bool {
    let root = root(hanging);
    match spike_at(blocks, pos + root.offset(), entry) {
        Some(behind) => hangs(entry, behind) == hanging,
        None => full_face(blocks, pos, root),
    }
}

/// `state` with the thickness its column gives it. `merge`: it joins the tip
/// of a spike that points at it (a tip already joined always does).
fn thickness(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    merge: bool,
) -> u32 {
    let hanging = hangs(entry, state);
    let behind = root(hanging);
    let ahead = spike_at(blocks, pos + behind.opposite().offset(), entry);
    let is_merged = |state: u32| {
        entry.state_value(state, "dripstone_thickness") == Some(StateValue::Str("merge"))
    };
    let opposes = |ahead: u32| hangs(entry, ahead) != hanging;
    let name = match ahead {
        None => "tip",
        Some(ahead) if opposes(ahead) && is_tip(entry, ahead) && (merge || is_merged(ahead)) => {
            "merge"
        }
        Some(ahead) if opposes(ahead) => "tip",
        Some(ahead) if is_tip(entry, ahead) => "frustum",
        Some(_) => match spike_at(blocks, pos + behind.offset(), entry) {
            Some(behind) if hangs(entry, behind) == hanging => "middle",
            _ => "base",
        },
    };
    entry
        .with_state_value(state, "dripstone_thickness", StateValue::Str(name))
        .unwrap_or(state)
}

/// `state` at `pos` after a change beside it.
pub(crate) fn shaped(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry, state: u32) -> u32 {
    let merged = entry.state_value(state, "dripstone_thickness") == Some(StateValue::Str("merge"));
    thickness(blocks, pos, entry, state, merged)
}

/// The check due at `pos`, planned where a long column stopped falling
/// (`MAX_FALLING_SEGMENTS`): the change above it is told again. Whether the
/// block is a spike.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if !is_spike(entry) {
        return false;
    }
    let hanging = hangs(entry, state);
    if !holds(&*world, pos, entry, hanging) {
        super::world_changed(world, pos + root(hanging).offset(), false);
    }
    true
}

/// The spike a click places at `pos`: hanging from a block clicked from below
/// (`under`), else on the floor, whatever the player looks at (BDS 1.26.51, on a wall
/// between a floor and a ceiling at pitches -60 to 60); the other way round where
/// only that holds, and `None` where neither does. `merge`: it joins a tip that
/// points at it, which a sneaking player prevents.
pub(crate) fn placed(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    under: bool,
    merge: bool,
) -> Option<u32> {
    let hanging = [under, !under]
        .into_iter()
        .find(|&hanging| holds(blocks, pos, entry, hanging))?;
    let state = entry.with_state_value(state, "hanging", StateValue::Byte(u8::from(hanging)))?;
    Some(thickness(blocks, pos, entry, state, merge))
}
