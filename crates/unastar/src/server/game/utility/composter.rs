//! Composters turn plants into bone meal.
//!
//! Captured: an item is used up whether or not the level rises
//! (`block.composter.fill_success` or `.fill` at the centre, `LevelEvent` 2005
//! three quarters up); an empty composter always takes the first one; level 7
//! becomes 8 twenty ticks later (`.ready`); a click on level 8 pops one bone
//! meal and empties it (`.empty`).
//!
//! The chances are `unastar_data::utility_blocks::composting_chance`, or the
//! item's own `minecraft:compostable` component.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::{Click, Due, Kind, at, centre, exchange, int, level_event, schedule, set_state, sound};
use crate::entity::EntityRandom;
use crate::entity::mob::constants::LEVEL_EVENT_PARTICLES_CROP_GROWTH;
use crate::item::ItemStack;
use crate::registry::block::StateValue;

const LEVEL: &str = "composter_fill_level";
/// Full of compost: ready after [`READY_TICKS`].
const COMPOST: i32 = 7;
/// Bone meal lies on top.
const READY: i32 = 8;
const READY_TICKS: u64 = 20;

/// The percent chance that `stack` raises the level; `None` when it does not
/// compost.
fn chance(stack: &ItemStack) -> Option<u32> {
    let item = stack.item()?;
    item.components()
        .compostable
        .as_ref()
        .map(|compostable| compostable.composting_chance)
        .or_else(|| unastar_data::utility_blocks::composting_chance(item.identifier()))
        .filter(|chance| *chance > 0)
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let level = click.int(LEVEL);
    if level >= READY {
        empty(world, click.pos);
        return Some(false);
    }
    let chance = chance(click.held.as_ref()?)?;
    if level == COMPOST {
        // One that filled before its chunk was last loaded forgot its tick.
        schedule(world, click.pos, READY_TICKS, Due::ComposterReady);
        return Some(false);
    }
    add(world, click.pos, level, chance);
    exchange(world, click.player, None);
    Some(true)
}

/// The level of the composter at `pos`, if there is one.
fn level_at(world: &World, pos: IVec3) -> Option<i32> {
    let (block, state) = at(world, pos)?;
    (Kind::of(&block) == Some(Kind::Composter)).then(|| int(&block, state, LEVEL))
}

/// A farmer takes the bone meal out of the composter at `pos`; whether there
/// was some.
pub(crate) fn empty_composter(world: &mut World, pos: IVec3) -> bool {
    let ready = level_at(world, pos).is_some_and(|level| level >= READY);
    if ready {
        empty(world, pos);
    }
    ready
}

/// A farmer puts one of `item` into the composter at `pos`. Whether it is
/// used up: not when the composter is full, gone or does not take it.
pub(crate) fn fill_composter(world: &mut World, pos: IVec3, item: &ItemStack) -> bool {
    match (level_at(world, pos), chance(item)) {
        (Some(level), Some(chance)) if level < COMPOST => {
            add(world, pos, level, chance);
            true
        }
        (Some(COMPOST), _) => {
            // As a click does: its tick may have been forgotten.
            schedule(world, pos, READY_TICKS, Due::ComposterReady);
            false
        }
        _ => false,
    }
}

/// The bone meal pops out of the full composter at `pos`.
fn empty(world: &mut World, pos: IVec3) {
    if let Some(meal) = crate::server::game::world_stack(world, "minecraft:bone_meal", 1) {
        crate::server::game::block_drops::pop_resource(world, pos, meal);
    }
    set_state(world, pos, LEVEL, StateValue::Int(0));
    sound(world, centre(pos), "block.composter.empty", -1);
}

/// One item goes into the composter at `pos`, which is at `level`.
fn add(world: &mut World, pos: IVec3, level: i32, chance: u32) {
    let rises = level == 0
        || world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(0..100)
            < chance;
    let heard = if rises {
        set_state(world, pos, LEVEL, StateValue::Int(level + 1));
        if level + 1 == COMPOST {
            schedule(world, pos, READY_TICKS, Due::ComposterReady);
        }
        "block.composter.fill_success"
    } else {
        "block.composter.fill"
    };
    sound(world, centre(pos), heard, -1);
    let above = pos.as_dvec3() + DVec3::new(0.0, 0.75, 0.0);
    level_event(world, above, LEVEL_EVENT_PARTICLES_CROP_GROWTH, 0);
}

/// Compost becomes bone meal.
pub(super) fn ready(world: &mut World, pos: IVec3) {
    let full = at(world, pos).is_some_and(|(block, state)| {
        Kind::of(&block) == Some(Kind::Composter) && int(&block, state, LEVEL) == COMPOST
    });
    if full {
        set_state(world, pos, LEVEL, StateValue::Int(READY));
        sound(world, centre(pos), "block.composter.ready", -1);
    }
}
