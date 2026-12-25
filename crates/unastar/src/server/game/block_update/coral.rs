//! Live coral out of water dies (BDS 1.26.51,
//! `crates/unastar-data/data/measured/block_updates/coral_timing.json`,
//! `coral_water.json`, `coral_death.json`).
//!
//! - A coral block set where no water touches it dies [`PLACED_TICKS`] later;
//!   one whose last water goes, after a draw from [`DRY_TICKS`]. Set beside
//!   water it is not looked at until a neighbour changes.
//! - A coral plant set in the open stays as it is until a neighbour changes,
//!   and is dead [`PLANT_TICKS`] after that.
//! - A fan brings its own water when it is set (`liquids::stored`) and dies
//!   only when that is taken from it.
//!
//! A check looks at the block that stands there when it is due, whoever asked
//! for it: two of round 2's coral blocks died to the check of the block before
//! them.

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::NEIGHBOURS;
use crate::registry::block::{BlockEntry, LiquidKind};
use crate::server::game::block_use::schedule;
use crate::server::game::blocks::{block_at, layer_at, set_block};
use crate::server::game::types::BlockRegistryResource;

/// Ticks after a live coral block is placed out of water (by a player, set
/// with a block update or by `/setblock`) until BDS 1.26.51 checks it: 45 in
/// all 23 tick-by-tick cells (`coral_timing.json`).
pub(crate) const PLACED_TICKS: u64 = 45;

/// Ticks after a neighbour of a live coral block changes, leaving it with no
/// water, until it is checked: BDS 1.26.51 killed a coral block whose water
/// was removed 54 to 184 ticks later (15 tick-by-tick cells,
/// `coral_timing.json`; 10 more read every 10 ticks, `coral_water.json`). The
/// draw is uniform over that range: the cells do not pin down BDS's own
/// distribution.
pub(crate) const DRY_TICKS: std::ops::RangeInclusive<u64> = 54..=184;

/// Ticks from a change beside a live coral plant out of water to its death: 5
/// in all 5 tick-by-tick cells (`coral_timing.json`) and in
/// `liquids/liquids_logged.json`. Fans, whose water no sweep took, use it too.
pub(crate) const PLANT_TICKS: u64 = 5;

/// The forms of live coral.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Live {
    Block,
    /// A plant or a fan, which can hold water itself.
    Plant,
}

fn live(entry: &BlockEntry) -> Option<Live> {
    let name = entry.string_id.strip_prefix("minecraft:")?;
    if name.starts_with("dead_") {
        None
    } else if name.ends_with("_coral_block") {
        Some(Live::Block)
    } else if ["_coral", "_coral_fan", "_coral_wall_fan"]
        .iter()
        .any(|form| name.ends_with(form))
    {
        Some(Live::Plant)
    } else {
        None
    }
}

/// The live coral at `pos` that no water touches.
fn dry(world: &World, pos: IVec3) -> Option<Live> {
    let state = block_at(world, (pos.x, pos.y, pos.z))?;
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let live = live(registry.get_by_runtime_id(state)?)?;
    let is_water = |state: u32| {
        registry
            .liquid_state(state)
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
    };
    let wet = NEIGHBOURS.iter().any(|offset| {
        let at = pos + *offset;
        block_at(world, (at.x, at.y, at.z)).is_some_and(is_water)
            || layer_at(world, at).is_some_and(is_water)
    }) || layer_at(world, pos).is_some_and(is_water);
    (!wet).then_some(live)
}

/// The block at `pos` changed (`placed`: a block was set there; otherwise it
/// went, or only the water in it did): plan the checks of the live coral there
/// and beside it that is now dry.
pub(crate) fn changed(world: &mut World, pos: IVec3, placed: bool) {
    match dry(world, pos) {
        Some(Live::Block) if placed => schedule(world, pos, PLACED_TICKS),
        Some(Live::Plant) if !placed => schedule(world, pos, PLANT_TICKS),
        _ => {}
    }
    for offset in NEIGHBOURS {
        let at = pos + offset;
        let ticks = match dry(world, at) {
            None => continue,
            Some(Live::Plant) => PLANT_TICKS,
            Some(Live::Block) => {
                use rand::Rng;
                world
                    .get_resource_or_init::<crate::entity::EntityRandom>()
                    .0
                    .gen_range(DRY_TICKS)
            }
        };
        schedule(world, at, ticks);
    }
}

/// The check due at `pos`, where `state` of `entry` stands: live coral still
/// dry becomes its dead form. Whether the block is live coral.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if live(entry).is_none() {
        return false;
    }
    if dry(world, pos).is_some() {
        let dead = entry.string_id.replacen("minecraft:", "minecraft:dead_", 1);
        let dead = world
            .get_resource::<BlockRegistryResource>()
            .and_then(|registry| registry.0.get_by_name(&dead))
            .map(|dead| dead.state_like(entry, state));
        if let Some(dead) = dead {
            set_block(world, pos, dead, false);
        }
    }
    true
}
