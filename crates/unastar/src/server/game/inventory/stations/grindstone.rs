//! What a grindstone makes: an item without its enchantments, or one item out
//! of two.
//!
//! BDS 1.26.51 (`testdata/bds-grindstone.jsonl`, `bds-grindstone-combine.jsonl`):
//! the result loses its enchantments and carries a `RepairCost` of 0, and the
//! player is paid experience for them. Refusing cursed items and making a
//! plain book of an enchanted one were observed in runs that are not committed
//! (the row's `provisional`).

use unastar_data::enchantable;

use super::repair::Repairs;
use crate::item::ItemStack;
use crate::item::enchant::{
    custom_name, enchantment_list, repair_cost, with_custom_name, with_durability_damage,
    with_enchantments, with_repair_cost,
};
use crate::item::enchanting::is_enchanted_book;
use crate::registry::ItemRegistry;
use crate::server::game::durability::max_durability;

/// Work a grindstone can do on its two input slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Ground {
    pub output: ItemStack,
    /// The removed enchantments' lowest enchanting costs, summed.
    pub value: i32,
}

/// Whether the grindstone's slots take `stack`: an item that wears, or one
/// with enchantments.
pub fn accepts(stack: &ItemStack) -> bool {
    stack.item().is_some_and(|item| max_durability(item) > 0) || !stack.enchantments().is_empty()
}

/// Grind the items in the two slots; `None` when that makes nothing.
pub fn grind(
    input: &ItemStack,
    additional: &ItemStack,
    items: &ItemRegistry,
    repairs: &Repairs,
) -> Option<Ground> {
    let (first, second) = if input.is_empty() {
        (additional, input)
    } else {
        (input, additional)
    };
    let item = first.item()?;
    let mut value = 0;
    for removed in [first, second].into_iter().flat_map(enchantment_list) {
        if removed.enchantment.is_curse() {
            return None;
        }
        value += removed.enchantment.min_cost(removed.level).max(0);
    }
    let mut output = first.clone();
    if !second.is_empty() {
        let same = second.item()?.network_id() == item.network_id();
        if !same || max_durability(item) == 0 || first.count != 1 || second.count != 1 {
            return None;
        }
        output = with_durability_damage(&output, repairs.combined_damage(first, second));
    } else if value == 0 && repair_cost(first) == 0 {
        return None;
    }
    let output = if is_enchanted_book(item) {
        let book = items.stack(&enchantable::books().plain.item, first.count)?;
        match custom_name(first) {
            Some(name) => with_custom_name(&book, Some(&name)),
            None => book,
        }
    } else {
        with_repair_cost(&with_enchantments(&output, NO_ENCHANTMENTS), 0)
    };
    Some(Ground { output, value })
}

const NO_ENCHANTMENTS: [unastar_rules::enchanting::EnchantmentInstance; 0] = [];

/// Experience for removed enchantments worth `value`: half of it, rounded up,
/// plus `roll(half)`, a draw below that half. Ours: the two captured grinds of
/// Sharpness III (value 23) paid 16 and 18.
pub fn experience(value: i32, roll: impl FnOnce(i32) -> i32) -> u32 {
    if value <= 0 {
        return 0;
    }
    let half = value - value / 2;
    u32::try_from(half + roll(half)).unwrap_or(0)
}
