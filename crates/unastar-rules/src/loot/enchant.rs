//! Enchantments loot functions put on an item.
//!
//! `enchant_with_levels` and `enchant_random_gear` draw like the enchanting
//! table ([`select_enchantments`]), whose draws are measured on BDS 1.26.51
//! (decision 0075). How BDS picks for the other functions is not measured:
//! they take each choice as equally likely.

use rand::Rng;

use super::SpecificEnchant;
use crate::enchanting::{
    EnchantmentInstance, ItemEnchanting, add_enchantment, select_enchantments, slot,
};
use crate::ids::Enchantment;

/// Add the enchantments of enchanting level `level`.
pub(super) fn with_levels(
    list: &mut Vec<EnchantmentInstance>,
    item: ItemEnchanting,
    level: i32,
    treasure: bool,
    rng: &mut impl Rng,
) {
    for enchantment in select_enchantments(item, level, treasure, rng) {
        add_enchantment(list, item.slots, enchantment);
    }
}

/// Add one enchantment the item takes, at any of its levels.
pub(super) fn randomly(
    list: &mut Vec<EnchantmentInstance>,
    item: ItemEnchanting,
    treasure: bool,
    rng: &mut impl Rng,
) {
    if item.slots == 0 {
        return;
    }
    let choices: Vec<Enchantment> = Enchantment::ALL
        .into_iter()
        .filter(|enchantment| {
            let rules = enchantment.definition();
            let fits = item.slots == slot::ALL
                || (rules.primary_slots | rules.secondary_slots) & item.slots != 0;
            fits && rules.discoverable && (treasure || !rules.treasure_only)
        })
        .collect();
    if choices.is_empty() {
        return;
    }
    let enchantment = choices[rng.gen_range(0..choices.len())];
    let level = rng.gen_range(1..=enchantment.max_level().max(1));
    add_enchantment(list, item.slots, (enchantment, level).into());
}

/// Put `wanted` on the item at one of its levels, in place of a level it had.
pub(super) fn specific(
    list: &mut Vec<EnchantmentInstance>,
    wanted: &SpecificEnchant,
    rng: &mut impl Rng,
) {
    let level = if wanted.max_level > wanted.min_level {
        rng.gen_range(wanted.min_level..=wanted.max_level)
    } else {
        wanted.min_level
    };
    list.retain(|had| had.enchantment != wanted.enchantment);
    if level > 0 {
        list.push((wanted.enchantment, level).into());
    }
}
