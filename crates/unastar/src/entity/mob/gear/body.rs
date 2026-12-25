//! What a mob wears on its body (`slot.armor.body`) without an inventory to
//! keep it in: the happy ghast's harness. (Horse armour is a slot of the
//! mount's inventory, `mob::mounts::storage`.)
//!
//! An item is in the player's hand, on the mob or on the ground, and nowhere
//! else: a `minecraft:interact` row takes it from the hand as it puts it on,
//! another takes it off, and a dying mob drops it. A mob that wears something
//! never despawns.
//!
//! It is saved as a fifth entry of `Armor`, after the feet. Provisional: no
//! BDS record of a mob with something on its body is committed.

use bevy_ecs::prelude::*;

use super::MobEquipment;
use crate::entity::components::Position;
use crate::entity::mob::components::interact::RowSlot;
use crate::entity::mob::mounts::storage;
use crate::entity::mob::state::Persistent;
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;

/// The item on the mob's body, never an empty one.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BodyGear(pub ItemStack);

/// Put `stack` into `slot` of `mob`: a free one, but what it held in an
/// equipment slot drops. Returns whether it is there now.
pub fn put_on(world: &mut World, mob: Entity, slot: RowSlot, stack: ItemStack) -> bool {
    match slot {
        RowSlot::Gear(slot) => {
            let there = !stack.is_empty();
            if there {
                super::put_in_slot(world, mob, slot, stack);
            }
            there
        }
        RowSlot::Inventory(slot) => storage::equip(world, mob, slot, stack),
        RowSlot::Body => {
            let free = !stack.is_empty() && world.get::<BodyGear>(mob).is_none();
            if free {
                world.entity_mut(mob).insert((BodyGear(stack), Persistent));
            }
            free
        }
    }
}

/// Take what is in `slot` of `mob` out.
pub fn take_off(world: &mut World, mob: Entity, slot: RowSlot) -> Option<ItemStack> {
    match slot {
        RowSlot::Gear(slot) => world
            .get_mut::<MobEquipment>(mob)
            .filter(|equipment| !equipment.get(slot).is_empty())
            .map(|mut equipment| equipment.take(slot).stack),
        RowSlot::Inventory(slot) => storage::take_out(world, mob, slot),
        RowSlot::Body => world.entity_mut(mob).take::<BodyGear>().map(|gear| gear.0),
    }
}

/// A dying mob drops what is on its body (Minecraft Wiki "Happy Ghast"),
/// whoever killed it.
pub fn drop_on_death(world: &mut World, mob: Entity) {
    let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
        return;
    };
    if let Some(stack) = take_off(world, mob, RowSlot::Body) {
        spawn_item_drop(world, feet, stack, None);
    }
}
