//! What an anvil makes: a new name, a repair, an item with another's
//! enchantments.
//!
//! BDS 1.26.51 (`testdata/bds-anvil.jsonl`, `bds-anvil-books.jsonl`): the work
//! costs its own levels plus both inputs' prior-work penalty (`RepairCost`),
//! and leaves twice the higher penalty plus one on the result. A rename alone
//! leaves the penalty as it was, written even when it is 0. A sacrifice whose
//! only enchantment the target cannot take makes nothing.

use unastar_data::stations;
use unastar_rules::enchanting::{EnchantmentInstance, add_enchantment};

use super::repair::Repairs;
use crate::item::ItemStack;
use crate::item::enchant::{
    custom_name, durability_damage, enchantment_list, repair_cost, with_custom_name,
    with_durability_damage, with_enchantments, with_repair_cost,
};
use crate::item::enchanting::{anvil_slots, is_enchanted_book};

/// Work an anvil can do on its two input slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub output: ItemStack,
    /// Levels it costs, penalties included.
    pub levels: i32,
    /// How many of the target and of the material slot it takes.
    pub target_used: u8,
    pub material_used: u8,
}

/// What the material slot does to the target, before names and penalties.
struct Change {
    output: ItemStack,
    levels: i32,
    material_used: u8,
}

/// Work `material` into `target` and name the result `name` (`None`: the
/// request carries no name). `None` when nothing would change.
pub fn work(
    target: &ItemStack,
    material: &ItemStack,
    name: Option<&str>,
    repairs: &Repairs,
) -> Option<Work> {
    let rules = stations::anvil();
    if target.is_empty() || name.is_some_and(|name| name.chars().count() > rules.max_name_length) {
        return None;
    }
    let new_name = name.filter(|name| !name.is_empty());
    let renamed = name.is_some() && custom_name(target).as_deref() != new_name;
    let penalties = [repair_cost(target), repair_cost(material)];
    let (change, penalty) = if material.is_empty() {
        let change = Change {
            output: target.clone(),
            levels: 0,
            material_used: 0,
        };
        (renamed.then_some(change)?, penalties[0])
    } else {
        let change =
            repaired(target, material, repairs).or_else(|| combined(target, material, repairs))?;
        let highest = penalties[0].max(penalties[1]);
        (change, highest.saturating_mul(2).saturating_add(1))
    };
    let Change {
        mut output,
        mut levels,
        material_used,
    } = change;
    if renamed {
        output = with_custom_name(&output, new_name);
        levels += rules.levels.rename;
    }
    Some(Work {
        output: with_repair_cost(&output, penalty),
        levels: levels
            .saturating_add(penalties[0])
            .saturating_add(penalties[1]),
        target_used: target.count,
        material_used,
    })
}

/// `target` repaired with as many of a repair material as its damage needs.
fn repaired(target: &ItemStack, material: &ItemStack, repairs: &Repairs) -> Option<Change> {
    let per_unit = repairs.by_material(target, material)?;
    let damage = durability_damage(target);
    let needed = damage.saturating_add(per_unit - 1) / per_unit;
    let used = u8::try_from(needed).unwrap_or(u8::MAX).min(material.count);
    (used > 0).then(|| Change {
        output: with_durability_damage(target, (damage - per_unit * i32::from(used)).max(0)),
        levels: stations::anvil().levels.material * i32::from(used),
        material_used: used,
    })
}

/// `target` with the durability and enchantments of another of the same item,
/// or the enchantments of an enchanted book.
fn combined(target: &ItemStack, other: &ItemStack, repairs: &Repairs) -> Option<Change> {
    let rules = stations::anvil();
    let (item, sacrifice) = (target.item()?, other.item()?);
    let same = item.network_id() == sacrifice.network_id();
    let book = is_enchanted_book(sacrifice);
    if !same && !book {
        return None;
    }
    let mut output = target.clone();
    let mut levels = 0;
    if same && durability_damage(target) > 0 {
        output = with_durability_damage(&output, repairs.combined_damage(target, other));
        levels += rules.levels.combine;
    }
    let slots = anvil_slots(item);
    let mut list = enchantment_list(target);
    for added in enchantment_list(other) {
        let price = added.enchantment.anvil_levels();
        let price = if book {
            (price / rules.book_divisor).max(1)
        } else {
            price
        };
        levels += price * i32::from(add(&mut list, slots, added));
    }
    (levels > 0).then(|| Change {
        output: with_enchantments(&output, list),
        levels,
        material_used: 1,
    })
}

/// Add `added`, at most at its maximum level, to `list` and return the levels
/// gained.
fn add(list: &mut Vec<EnchantmentInstance>, slots: u32, added: EnchantmentInstance) -> u8 {
    let level = |list: &[EnchantmentInstance]| {
        list.iter()
            .find(|e| e.enchantment == added.enchantment)
            .map_or(0, |e| e.level)
    };
    let before = level(list);
    let capped = EnchantmentInstance {
        level: added.level.min(added.enchantment.max_level()),
        ..added
    };
    if !add_enchantment(list, slots, capped) {
        return 0;
    }
    level(list).saturating_sub(before)
}
