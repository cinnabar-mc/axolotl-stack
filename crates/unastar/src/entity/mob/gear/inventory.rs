//! What a mob carries besides what it holds and wears
//! (`minecraft:inventory`): items its `shareables` entry stores there. They
//! drop with it when it dies, unless the inventory is `private`, and when a
//! transformation drops them. They are saved with the mob
//! ([`super::persist`]).

use bevy_ecs::prelude::*;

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

    /// Put `stack` in `slot`; `false` when the inventory has no such slot.
    pub fn set(&mut self, slot: usize, stack: ItemStack) -> bool {
        self.slots.get_mut(slot).is_some_and(|held| {
            *held = stack;
            true
        })
    }

    /// The carried stacks.
    pub fn items(&self) -> impl Iterator<Item = &ItemStack> {
        self.slots.iter().filter(|stack| !stack.is_empty())
    }

    /// Whether at least one of `stack` fits.
    pub fn has_room_for(&self, stack: &ItemStack) -> bool {
        self.slots.iter().any(|slot| {
            slot.is_empty() || (stackable(slot, stack) && slot.count < slot.max_stack_size())
        })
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

/// Drop everything `mob` carries at its feet. A `private` inventory drops
/// only for a transformation (`dying` false).
pub fn drop_inventory(world: &mut World, mob: Entity, dying: bool) {
    let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
        return;
    };
    let Some(mut inventory) = world.get_mut::<MobInventory>(mob) else {
        return;
    };
    if dying && inventory.private {
        return;
    }
    let dropped: Vec<ItemStack> = inventory
        .slots
        .iter_mut()
        .map(|slot| std::mem::replace(slot, ItemStack::empty()))
        .filter(|stack| !stack.is_empty())
        .collect();
    for stack in dropped {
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
