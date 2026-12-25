//! Mending: experience orbs repair what the player holds and wears.
//!
//! An orb a player collects first repairs one of its damaged items with
//! Mending, drawn at random from the selected hotbar slot, the off hand and
//! the armour: two durability for each point. What the item does not need is
//! experience as usual. Only orbs mend; `/xp` and what a furnace or a
//! grindstone drops as orbs behave as their orbs do. Unmeasured (Minecraft
//! Wiki "Mending").

use bevy_ecs::prelude::*;
use rand::Rng;
use unastar_rules::ids::Enchantment;

use super::durability::max_durability;
use crate::entity::EntityRandom;
use crate::entity::components::{ArmourInventory, HeldSlot, MainInventory, OffhandSlot};
use crate::entity::mob::combat::enchant::level;
use crate::item::ItemStack;
use crate::item::enchant::{durability_damage, with_durability_damage};

/// Durability one point of experience repairs.
const DURABILITY_PER_POINT: u32 = 2;

/// Where a mendable item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Hotbar(usize),
    Offhand,
    Armour(usize),
}

/// Whether Mending can repair `stack`.
fn mendable(stack: &ItemStack) -> bool {
    !stack.is_empty()
        && level(stack, Enchantment::Mending) > 0
        && stack.item().is_some_and(|entry| max_durability(entry) > 0)
        && durability_damage(stack) > 0
}

/// The items of `player` that Mending can repair.
fn candidates(world: &World, player: Entity) -> Vec<(Place, ItemStack)> {
    let held = world.get::<HeldSlot>(player).and_then(|slot| {
        let slot = usize::from(slot.0);
        let stack = world.get::<MainInventory>(player)?.0.item(slot)?;
        Some((Place::Hotbar(slot), stack))
    });
    let offhand = world
        .get::<OffhandSlot>(player)
        .map(|offhand| (Place::Offhand, &offhand.0));
    let armour = world
        .get::<ArmourInventory>(player)
        .map_or(&[][..], ArmourInventory::slots)
        .iter()
        .enumerate()
        .map(|(slot, stack)| (Place::Armour(slot), stack));
    held.into_iter()
        .chain(offhand)
        .chain(armour)
        .filter(|(_, stack)| mendable(stack))
        .map(|(place, stack)| (place, stack.clone()))
        .collect()
}

/// `points` of an orb `player` collected: repair one item with Mending and
/// return the points left for the player's experience.
pub fn mend(world: &mut World, player: Entity, points: u32) -> u32 {
    let mut items = candidates(world, player);
    if items.is_empty() {
        return points;
    }
    let drawn = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0..items.len());
    let (place, stack) = items.swap_remove(drawn);
    let damage = durability_damage(&stack);
    let repaired = points
        .saturating_mul(DURABILITY_PER_POINT)
        .min(damage.unsigned_abs());
    let mended = with_durability_damage(&stack, damage - repaired as i32);
    match place {
        Place::Hotbar(slot) => {
            if let Some(mut inventory) = world.get_mut::<MainInventory>(player) {
                let _ = inventory.0.set_item(slot, mended.clone());
            }
            super::send_slot(world, player, slot, &mended);
        }
        Place::Offhand => {
            if let Some(mut offhand) = world.get_mut::<OffhandSlot>(player) {
                offhand.0 = mended;
            }
            super::send_offhand(world, player);
        }
        Place::Armour(slot) => {
            if let Some(mut armour) = world.get_mut::<ArmourInventory>(player) {
                let _ = armour.set_slot(slot, mended);
            }
            super::send_armour_slot(world, player, slot);
        }
    }
    points - repaired / DURABILITY_PER_POINT
}
