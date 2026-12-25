//! What a mob carries besides what it holds and wears
//! (`minecraft:inventory`): items its `shareables` entry stores there. They
//! drop with it when it dies, unless the inventory is `private`, and when a
//! transformation drops them. They are saved with the mob
//! ([`super::persist`]).

use bevy_ecs::prelude::*;
use unastar_rules::ids::Enchantment;

use super::PendingEquip;
use super::choice::stackable;
use crate::entity::components::Position;
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;

/// The mob's carried items.
#[derive(Component, Debug, Clone)]
pub struct MobInventory {
    slots: Vec<ItemStack>,
    private: bool,
}

impl MobInventory {
    pub fn new(size: usize, private: bool) -> Self {
        Self {
            slots: vec![ItemStack::empty(); size],
            private,
        }
    }

    pub fn size(&self) -> usize {
        self.slots.len()
    }

    /// Every slot, empty ones included.
    pub fn slots(&self) -> &[ItemStack] {
        &self.slots
    }

    /// Put `stack` in `slot`; `false` when the inventory has no such slot. It
    /// keeps its stack id or gets one, by which a mount's screen names it.
    pub fn set(&mut self, slot: usize, stack: ItemStack) -> bool {
        self.slots.get_mut(slot).is_some_and(|held| {
            *held = stack.into_slot();
            true
        })
    }

    /// The carried stacks.
    pub fn items(&self) -> impl Iterator<Item = &ItemStack> {
        self.slots.iter().filter(|stack| !stack.is_empty())
    }

    /// Take one item out of the first filled slot.
    pub fn take_one(&mut self) -> Option<ItemStack> {
        let slot = self.slots.iter_mut().find(|slot| !slot.is_empty())?;
        let (one, rest) = slot.split(1);
        *slot = rest;
        Some(one)
    }

    /// Take everything out.
    pub fn take_all(&mut self) -> Vec<ItemStack> {
        self.slots
            .iter_mut()
            .map(|slot| std::mem::replace(slot, ItemStack::empty()))
            .filter(|stack| !stack.is_empty())
            .collect()
    }

    /// Whether at least one of `stack` fits.
    pub fn has_room_for(&self, stack: &ItemStack) -> bool {
        self.slots.iter().any(|slot| {
            slot.is_empty() || (stackable(slot, stack) && slot.count < slot.max_stack_size())
        })
    }

    /// How many of `item` it holds in all.
    pub fn count(&self, item: &str) -> u32 {
        self.items()
            .filter(|stack| stack.item_id() == item)
            .map(|stack| u32::from(stack.count))
            .sum()
    }

    /// Take up to `count` out of `slot`.
    pub fn take(&mut self, slot: usize, count: u8) -> ItemStack {
        let Some(held) = self.slots.get_mut(slot) else {
            return ItemStack::empty();
        };
        let (taken, left) = held.split(count);
        *held = left;
        taken
    }

    /// Use up to `count` of `item`; how many there were.
    pub fn use_up(&mut self, item: &str, count: u32) -> u32 {
        let mut used = 0;
        for slot in 0..self.slots.len() {
            let left = u8::try_from(count - used).unwrap_or(u8::MAX);
            if left > 0 && self.slots[slot].item_id() == item {
                used += u32::from(self.take(slot, left).count);
            }
        }
        used
    }

    /// Put `stack` away; what does not fit comes back.
    pub fn add(&mut self, mut stack: ItemStack) -> ItemStack {
        for slot in &mut self.slots {
            if stack.is_empty() {
                break;
            }
            if !slot.is_empty() && stackable(slot, &stack) {
                let moved = stack
                    .count
                    .min(slot.max_stack_size().saturating_sub(slot.count));
                slot.count += moved;
                stack = stack.grow(-i16::from(moved));
            }
        }
        if !stack.is_empty()
            && let Some(slot) = self.slots.iter_mut().find(|slot| slot.is_empty())
        {
            return std::mem::replace(slot, stack);
        }
        stack
    }
}

/// Drop what `mob` carries at its feet: its inventory, and the item it was
/// about to equip ([`PendingEquip`]). When it dies (`dying`) a `private`
/// inventory stays with it and items with Curse of Vanishing are gone; a
/// transformation drops everything.
pub fn drop_inventory(world: &mut World, mob: Entity, dying: bool) {
    let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
        return;
    };
    let pending = world.entity_mut(mob).take::<PendingEquip>();
    let mut dropped: Vec<ItemStack> = pending.into_iter().map(|pending| pending.0).collect();
    if let Some(mut inventory) = world.get_mut::<MobInventory>(mob)
        && !(dying && inventory.private)
    {
        for slot in &mut inventory.slots {
            dropped.push(std::mem::replace(slot, ItemStack::empty()));
        }
    }
    for stack in dropped {
        let vanishes = dying && stack.enchantment_level(Enchantment::Vanishing) > 0;
        if stack.is_empty() || vanishes {
            continue;
        }
        spawn_item_drop(world, feet, stack, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::stack;

    #[test]
    fn stacks_join_then_fill_empty_slots_and_the_rest_comes_back() {
        let mut inventory = MobInventory::new(2, false);
        let nuggets = |count| stack("minecraft:gold_nugget", count);
        assert!(inventory.add(nuggets(60)).is_empty());
        assert!(inventory.add(nuggets(10)).is_empty());
        let counts: Vec<u8> = inventory.items().map(|stack| stack.count).collect();
        assert_eq!(counts, [64, 6]);
        assert_eq!(inventory.add(nuggets(63)).count, 5);
        assert!(!inventory.has_room_for(&nuggets(1)));
        assert_eq!(inventory.add(stack("minecraft:clock", 1)).count, 1);
    }
}
