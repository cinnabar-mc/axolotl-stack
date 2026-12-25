//! Brewing stands: slots 0 ingredient, 1..=3 bottles, 4 fuel.
//!
//! Recorded on BDS 1.26.51 (`testdata/bds-brewing.jsonl`):
//! - The window's three values (ticks left, brews of fuel left, brews of the
//!   last blaze powder) come before `ContainerOpen`, zeros included.
//! - A brew starts in the tick after an ingredient, a bottle it brews and fuel
//!   are there. Without fuel left one blaze powder is used up at once, for 20
//!   brews. The time counts down from 400, one a tick.
//! - At 0 every bottle the ingredient brews becomes its result with
//!   `{wasJustBrewed: 1}`, then one ingredient and one brew of fuel are used.
//!   Viewers get the changed slots, bottles first, then the values;
//!   `potion.brewed` plays a tick later.
//! - The block shows which bottle slots are filled; only potions go there (a
//!   glass bottle is refused).
//!
//! Not recorded, after public references: a brew ends without a result when
//! nothing would brew any more or the ingredient becomes another item, and the
//! faces a hopper feeds.

use std::collections::HashMap;
use std::ops::Range;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::recipes::{BrewedPotion, POTION_CONTAINERS, RecipeRegistry};
use zuri_nbt::{NBTTag, tag};

use super::super::types::{BlockRegistryResource, RecipeRegistryResource};
use super::{container, container_mut, queue_sound, save, send_slots};
use crate::block_entity::ContainerKind;
use crate::entity::components::Inventory;
use crate::item::ItemStack;
use crate::registry::block::StateValue;

const INGREDIENT: usize = 0;
pub(super) const BOTTLES: Range<usize> = 1..4;
const FUEL: usize = 4;
/// `ContainerSetData` values a brewing stand's window has.
pub(super) const VALUES: usize = 3;
/// Ticks of one brew.
const BREW_TICKS: i32 = 400;
/// Brews one blaze powder fuels.
const BREWS_PER_POWDER: i32 = 20;
/// The block states that show a filled bottle slot, in slot order.
const BOTTLE_BITS: [&str; 3] = [
    "brewing_stand_slot_a_bit",
    "brewing_stand_slot_b_bit",
    "brewing_stand_slot_c_bit",
];

/// A running brew is saved whenever its time left is a multiple of this, and
/// with every change of its items: a chunk saved each tick of a brew would
/// never rest. A reload takes a brew back by less than this.
const SAVE_EVERY: i32 = 100;

/// Whether `stack` fuels a brewing stand.
pub(crate) fn is_fuel(stack: &ItemStack) -> bool {
    !stack.is_empty() && stack.item_id() == "minecraft:blaze_powder"
}

/// Whether `stack` goes in a bottle slot.
pub(crate) fn is_bottle(stack: &ItemStack) -> bool {
    POTION_CONTAINERS.contains(&stack.item_id())
}

/// What the ingredient of `items` makes of the bottle in `slot`.
fn brewed<'a>(
    recipes: &'a RecipeRegistry,
    items: &Inventory,
    slot: usize,
) -> Option<BrewedPotion<'a>> {
    let ingredient = items.item(INGREDIENT).filter(|stack| !stack.is_empty())?;
    let bottle = items.item(slot).filter(|stack| !stack.is_empty())?;
    recipes.brewing_result(ingredient.item_id(), bottle.item_id(), bottle.damage)
}

/// Brew every bottle that brews and use up one ingredient; the slots changed,
/// in the order BDS sends them.
fn brew(world: &World, recipes: &RecipeRegistry, items: &mut Inventory) -> Vec<usize> {
    let mut changed = Vec::new();
    for slot in BOTTLES {
        let Some(result) = brewed(recipes, items, slot) else {
            continue;
        };
        let Some(potion) = super::super::items::world_stack(world, result.item, 1) else {
            tracing::warn!(item = result.item, "a brewed potion is no known item");
            continue;
        };
        let just_brewed = tag::Compound(HashMap::from([(
            "wasJustBrewed".to_owned(),
            NBTTag::Byte(tag::Byte(1)),
        )]));
        let potion =
            crate::item::enchant::with_item_tag(&potion.with_damage(result.aux), just_brewed);
        let _ = items.set_item(slot, potion.into_slot());
        changed.push(slot);
    }
    if let Some(ingredient) = items.item_mut(INGREDIENT) {
        *ingredient = ingredient.grow(-1).into_slot();
    }
    changed.push(INGREDIENT);
    changed
}

/// One tick of the brewing stand at `pos`.
pub(super) fn tick(world: &mut World, pos: IVec3) {
    let Some(recipes) = world
        .get_resource::<RecipeRegistryResource>()
        .map(|recipes| recipes.0.clone())
    else {
        return;
    };
    let Some(stand) = container(world, pos) else {
        return;
    };
    let mut state = stand.brewing;
    let mut bottles = BOTTLES;
    let brews = bottles.any(|slot| brewed(&recipes, &stand.items, slot).is_some());
    let powder = stand.items.item(FUEL).is_some_and(is_fuel);
    let starts = brews && (state.fuel_amount > 0 || powder);
    if state.brew_time <= 0 && !starts {
        return;
    }
    let mut items = stand.items.clone();
    let mut changed = Vec::new();
    let mut done = false;
    if state.brew_time <= 0 {
        if state.fuel_amount <= 0
            && let Some(fuel) = items.item_mut(FUEL)
        {
            *fuel = fuel.grow(-1).into_slot();
            changed.push(FUEL);
            state.fuel_amount = BREWS_PER_POWDER;
            state.fuel_total = BREWS_PER_POWDER;
        }
        state.brew_time = BREW_TICKS;
    } else if brews {
        state.brew_time -= 1;
        done = state.brew_time == 0;
        if done {
            changed = brew(world, &recipes, &mut items);
            state.fuel_amount -= 1;
        }
    } else {
        state.brew_time = 0;
    }
    if let Some(mut stand) = container_mut(world, pos) {
        stand.brewing = state;
        stand.items = items;
    }
    if !changed.is_empty() || state.brew_time % SAVE_EVERY == 0 {
        save(world, pos);
    }
    send_slots(world, pos, &changed);
    if done {
        let centre = pos.as_dvec3() + DVec3::splat(0.5);
        queue_sound(world, 1, centre, "potion.brewed", -1);
    }
}

/// A player's request changed the slots from `before` to `after`: another
/// ingredient starts over.
pub(super) fn ingredient_changed(
    world: &mut World,
    pos: IVec3,
    before: &Inventory,
    after: &Inventory,
) {
    let item = |slots: &Inventory| {
        slots
            .item(INGREDIENT)
            .map(|stack| stack.item_id().to_owned())
    };
    if item(before) != item(after)
        && let Some(mut stand) = container_mut(world, pos)
    {
        stand.brewing.brew_time = 0;
    }
}

/// Show on the block at `pos` which bottle slots are filled, when it is a
/// brewing stand.
pub(super) fn show_bottles(world: &mut World, pos: IVec3) {
    let Some(stand) =
        container(world, pos).filter(|stand| stand.kind == ContainerKind::BrewingStand)
    else {
        return;
    };
    let filled: Vec<bool> = BOTTLES
        .map(|slot| {
            stand
                .items
                .item(slot)
                .is_some_and(|stack| !stack.is_empty())
        })
        .collect();
    let Some(state) = super::super::blocks::block_at(world, (pos.x, pos.y, pos.z)) else {
        return;
    };
    let shown = world
        .resource::<BlockRegistryResource>()
        .0
        .get_by_runtime_id(state)
        .and_then(|entry| {
            BOTTLE_BITS
                .into_iter()
                .zip(filled)
                .try_fold(state, |state, (bit, filled)| {
                    entry.with_state_value(state, bit, StateValue::Byte(u8::from(filled)))
                })
        });
    if let Some(shown) = shown.filter(|shown| *shown != state) {
        super::super::blocks::set_block(world, pos, shown, false);
    }
}

/// The slots a hopper puts `stack` in: an ingredient from above, blaze powder
/// and potions from a side.
pub(super) fn hopper_slots(
    world: &World,
    stack: &ItemStack,
    from_above: bool,
) -> Option<Range<usize>> {
    if from_above {
        let recipes = world.get_resource::<RecipeRegistryResource>()?;
        let brews = recipes.0.is_brewing_reagent(stack.item_id());
        return brews.then_some(INGREDIENT..INGREDIENT + 1);
    }
    if is_fuel(stack) {
        return Some(FUEL..FUEL + 1);
    }
    is_bottle(stack).then_some(BOTTLES)
}
