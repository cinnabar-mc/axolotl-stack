//! Pointed dripstone that hangs from a block with a liquid on it drips: it fills
//! a cauldron below, dries mud above it to clay, and, under water on a block of
//! dripstone, grows itself or the spike on the ground below.
//!
//! Not measured on BDS 1.26.51: chances, lengths and distances are Java
//! Edition's. A drip into a cauldron raises water by a third of a full one, two
//! of Bedrock's six levels, and fills it with lava at once.

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::{block, water_depth};
use crate::entity::mob::net::sound::{level_event, play_level_sound};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, LiquidKind, StateValue};
use crate::server::game::block_update::spikes::{hangs, holds, is_tip};
use crate::server::game::blocks::set_block;

/// Chance that a random tick of the root drips water, or lava.
const WATER_CHANCE: f64 = 0.175_781_25;
const LAVA_CHANCE: f64 = 0.058_593_75;
/// Chance that a random tick of the root grows a spike.
const GROW_CHANCE: f64 = 0.011_377_778;
/// The longest column that drips, and that grows.
const DRIPS: i32 = 11;
const GROWS: i32 = 7;
/// `LevelEvent` of a drop that falls from the tip, as public translators between the
/// editions send it at the same moment (Geyser). The drops in between are the client's.
const DRIPS_EVENT: i32 = 2028;
/// Blocks below the tip in which a cauldron, or the ground, is found.
const BELOW: i32 = 10;
/// Levels a full cauldron has, and that a drop of water adds.
const FULL: i32 = 6;
const DROP: i32 = 2;

fn entry_at(world: &World, pos: IVec3) -> Option<(&BlockEntry, u32)> {
    let state = world.block_at(pos)?;
    Some((world.registry().get_by_runtime_id(state)?, state))
}

/// The spike at `pos`, when it hangs as `hanging` says.
fn spike(world: &World, pos: IVec3, hanging: bool) -> Option<(&BlockEntry, u32)> {
    entry_at(world, pos).filter(|(entry, state)| {
        entry.block_id() == BlockId::POINTED_DRIPSTONE && hangs(entry, *state) == hanging
    })
}

/// The tip of the hanging column whose root is at `root`, if it ends in the
/// open within `most` blocks.
fn tip(world: &World, root: IVec3, most: i32) -> Option<IVec3> {
    (0..most)
        .map(|down| root - IVec3::Y * down)
        .take_while(|&at| spike(world, at, true).is_some())
        .last()
        .filter(|&at| {
            spike(world, at, true).is_some_and(|(entry, state)| {
                is_tip(entry, state)
                    && entry.state_value(state, "dripstone_thickness")
                        == Some(StateValue::Str("tip"))
            })
        })
}

/// The random tick of the dripstone `state` at `pos`. Only the root of a
/// hanging column has something to do.
pub(super) fn random_tick(world: &mut World, pos: IVec3, state: u32, rng: &mut impl Rng) {
    let hanging = world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| hangs(entry, state));
    if !hanging || spike(world, pos + IVec3::Y, true).is_some() {
        return;
    }
    let (drips, grows) = (rng.r#gen::<f64>(), rng.r#gen::<f64>());
    if drips < WATER_CHANCE {
        drip(world, pos, drips);
    }
    if grows < GROW_CHANCE {
        grow(world, pos, rng.r#gen::<bool>());
    }
}

/// The liquid over the block that holds the column of `root`.
fn liquid_above(world: &World, root: IVec3) -> Option<LiquidKind> {
    let over = root + IVec3::Y * 2;
    if water_depth(world, over) == Some(0) {
        return Some(LiquidKind::Water);
    }
    world
        .registry()
        .liquid_state(world.block_at(over)?)
        .filter(|liquid| liquid.kind == LiquidKind::Lava && liquid.depth == 0)
        .map(|liquid| liquid.kind)
}

fn drip(world: &mut World, root: IVec3, roll: f64) {
    let holder = root + IVec3::Y;
    let mud = block(world, holder) == Some(BlockId::MUD);
    let liquid = if mud {
        Some(LiquidKind::Water)
    } else {
        liquid_above(world, root)
    };
    let Some(liquid) = liquid else {
        return;
    };
    if liquid == LiquidKind::Lava && roll >= LAVA_CHANCE {
        return;
    }
    let Some(tip) = tip(world, root, DRIPS) else {
        return;
    };
    if mud {
        if let Some(clay) = default_state(world, BlockId::CLAY) {
            set_block(world, holder, clay, false);
        }
        return;
    }
    level_event(world, tip.as_dvec3() + 0.5, DRIPS_EVENT, 0);
    fill_cauldron(world, tip, liquid);
}

fn default_state(world: &World, block: BlockId) -> Option<u32> {
    world
        .registry()
        .get(block.0)
        .map(|entry| entry.default_state_id)
}

/// Whether a drop falls through the block at `pos`.
fn lets_through(world: &World, pos: IVec3) -> bool {
    entry_at(world, pos).is_some_and(|(entry, _)| !entry.data.blocks_motion && !entry.data.liquid)
}

fn fill_cauldron(world: &mut World, tip: IVec3, liquid: LiquidKind) {
    let below = (1..=BELOW)
        .map(|down| tip - IVec3::Y * down)
        .find(|&at| !lets_through(world, at));
    let Some(at) = below else {
        return;
    };
    let Some((entry, state)) = entry_at(world, at) else {
        return;
    };
    if entry.string_id != "minecraft:cauldron" {
        return;
    }
    let level = match entry.state_value(state, "fill_level") {
        Some(StateValue::Int(level)) => level,
        _ => return,
    };
    let (name, next) = match liquid {
        LiquidKind::Water => ("water", (level + DROP).min(FULL)),
        LiquidKind::Lava => ("lava", FULL),
    };
    let holds = entry.state_value(state, "cauldron_liquid") == Some(StateValue::Str(name));
    // Lava goes only into an empty one, water on water that is not full.
    let takes = level == 0 || holds && liquid == LiquidKind::Water && level < FULL;
    let filled = entry
        .with_state_value(state, "fill_level", StateValue::Int(next))
        .and_then(|state| entry.with_state_value(state, "cauldron_liquid", StateValue::Str(name)));
    let Some(filled) = filled.filter(|_| takes) else {
        return;
    };
    if crate::server::game::utility::is_mixed_cauldron(world, at) {
        return;
    }
    set_block(world, at, filled, false);
    crate::server::game::vibration::at_block(
        world,
        at,
        crate::server::game::vibration::GameEvent::BlockChange,
        None,
    );
    // Random ticks tell their blocks at the end.
    crate::server::game::blocks::together::tell(world);
    let sound = format!("cauldron_drip.{name}.pointed_dripstone");
    let centre = at.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, None, centre, &sound, -1);
}

/// Water over a block of dripstone makes its column longer, or the one on the
/// ground below it.
fn grow(world: &mut World, root: IVec3, down: bool) {
    let fed = block(world, root + IVec3::Y) == Some(BlockId::DRIPSTONE_BLOCK)
        && liquid_above(world, root) == Some(LiquidKind::Water);
    if !fed {
        return;
    }
    let Some(tip) = tip(world, root, GROWS) else {
        return;
    };
    if down {
        put_spike(world, tip - IVec3::Y, true);
        return;
    }
    for step in 1..=BELOW {
        let at = tip - IVec3::Y * step;
        if let Some((entry, state)) = spike(world, at, false) {
            if is_tip(entry, state) {
                put_spike(world, at + IVec3::Y, false);
            }
            return;
        }
        let stands = world
            .registry()
            .get(BlockId::POINTED_DRIPSTONE.0)
            .is_some_and(|entry| holds(world, at, entry, false));
        if stands && block(world, at) == Some(BlockId::AIR) {
            put_spike(world, at, false);
            return;
        }
        if !lets_through(world, at) {
            return;
        }
    }
}

/// A spike of its column at `pos`, if there is room: its tip, or, against the
/// tip of one that points at it, both their middle.
fn put_spike(world: &mut World, pos: IVec3, hanging: bool) {
    if block(world, pos) != Some(BlockId::AIR) {
        return;
    }
    let ahead = if hanging { IVec3::NEG_Y } else { IVec3::Y };
    let meets =
        spike(world, pos + ahead, !hanging).is_some_and(|(entry, state)| is_tip(entry, state));
    let thickness = StateValue::Str(if meets { "merge" } else { "tip" });
    let state = world
        .registry()
        .get(BlockId::POINTED_DRIPSTONE.0)
        .and_then(|entry| {
            let state = entry.with_state_value(
                entry.default_state_id,
                "hanging",
                StateValue::Byte(u8::from(hanging)),
            )?;
            entry.with_state_value(state, "dripstone_thickness", thickness)
        });
    if let Some(state) = state {
        set_block(world, pos, state, false);
    }
}
