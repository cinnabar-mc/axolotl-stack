//! Live coral out of water dies (BDS 1.26.51,
//! `crates/unastar-data/data/measured/block_updates/coral_timing.json`,
//! `coral_water.json`, `coral_death.json`).
//!
//! - A coral block set where no water touches it dies [`PLACED_TICKS`] later;
//!   one whose last water goes, after a draw from [`DRY_TICKS`]. Set beside
//!   water it is not looked at until a neighbour changes.
//! - A coral plant set in the open stays as it is until a neighbour changes,
//!   and is dead [`PLANT_TICKS`] after that. A plant that lost its floor, dead
//!   or alive, breaks at the same check (`support.json`).
//! - A fan brings its own water when it is set (`liquids::stored`) and dies
//!   only when that is taken from it.
//!
//! A check looks at the block that stands there when it is due, whoever asked
//! for it: two of round 2's coral blocks died to the check of the block before
//! them.

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::{NEIGHBOURS, support};
use crate::registry::block::{BlockEntry, BlockId, LiquidKind};
use crate::server::game::block_use::schedule;
use crate::server::game::blocks::{block_at, layer_at, pop_unheld_block, set_block};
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

/// What a coral block is to these checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coral {
    /// A live block.
    Block,
    /// A plant, which also needs its floor.
    Plant { live: bool },
    /// A live fan.
    Fan,
}

fn coral(entry: &BlockEntry) -> Option<Coral> {
    let name = entry.string_id.strip_prefix("minecraft:")?;
    let live = !name.starts_with("dead_");
    if name.ends_with("_coral") {
        Some(Coral::Plant { live })
    } else if !live {
        None
    } else if name.ends_with("_coral_block") {
        Some(Coral::Block)
    } else if name.ends_with("_coral_fan") || name.ends_with("_coral_wall_fan") {
        Some(Coral::Fan)
    } else {
        None
    }
}

fn coral_at(world: &World, pos: IVec3) -> Option<Coral> {
    let state = block_at(world, (pos.x, pos.y, pos.z))?;
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    coral(registry.get_by_runtime_id(state)?)
}

/// Whether water keeps the coral at `pos` alive: in it, or beside it as a
/// block, inside a block, or frozen (what ice does to coral on BDS is not
/// measured).
fn is_wet(world: &World, pos: IVec3) -> bool {
    let Some(registry) = world.get_resource::<BlockRegistryResource>() else {
        return true;
    };
    let is_water = |state: u32| {
        registry
            .0
            .liquid_state(state)
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
    };
    layer_at(world, pos).is_some_and(is_water)
        || NEIGHBOURS.iter().any(|offset| {
            let at = pos + *offset;
            block_at(world, (at.x, at.y, at.z))
                .is_some_and(|state| is_water(state) || registry.0.is(state, BlockId::ICE))
                || layer_at(world, at).is_some_and(is_water)
        })
}

/// The block at `pos` changed (`placed`: a block was set there; otherwise it
/// went, or only the water in it did): plan the checks of the coral there and
/// beside it. A plant is always checked, for its floor.
pub(crate) fn changed(world: &mut World, pos: IVec3, placed: bool) {
    match coral_at(world, pos) {
        Some(Coral::Block) if placed && !is_wet(world, pos) => schedule(world, pos, PLACED_TICKS),
        Some(Coral::Plant { live: true } | Coral::Fan) if !placed && !is_wet(world, pos) => {
            schedule(world, pos, PLANT_TICKS);
        }
        _ => {}
    }
    for offset in NEIGHBOURS {
        let at = pos + offset;
        let ticks = match coral_at(world, at) {
            Some(Coral::Plant { .. }) => PLANT_TICKS,
            Some(Coral::Fan) if !is_wet(world, at) => PLANT_TICKS,
            Some(Coral::Block) if !is_wet(world, at) => {
                use rand::Rng;
                world
                    .get_resource_or_init::<crate::entity::EntityRandom>()
                    .0
                    .gen_range(DRY_TICKS)
            }
            _ => continue,
        };
        schedule(world, at, ticks);
    }
}

/// The check due at `pos`, where `state` of `entry` stands: a plant without a
/// floor breaks, and other live coral still dry becomes its dead form. Whether
/// the block is coral that has checks.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    let Some(coral) = coral(entry) else {
        return false;
    };
    if matches!(coral, Coral::Plant { .. }) && !support::stays(&*world, pos, entry, state) {
        pop_unheld_block(world, pos, state);
        super::world_changed(world, pos, false);
        return true;
    }
    if coral != (Coral::Plant { live: false }) && !is_wet(world, pos) {
        let dead = entry.string_id.replacen("minecraft:", "minecraft:dead_", 1);
        let dead = world
            .get_resource::<BlockRegistryResource>()
            .and_then(|registry| registry.0.get_by_name(&dead))
            .map(|dead| dead.state_like(entry, state));
        if let Some(dead) = dead {
            set_block(world, pos, dead, false);
            // A dead block waits once more, for nothing: that takes a place among the
            // hundred of a tick, and moves others in the list
            // (`technical/event_queue.json`; BDS's save has these waits).
            if coral == Coral::Block {
                schedule(world, pos, PLACED_TICKS);
            }
        }
    }
    true
}
