//! What loot functions put on a rolled item, written as item user data.
//!
//! The keys are the ones BDS 1.26.51 writes: `Damage` and `ench` everywhere,
//! a banner's `Type` in its creative inventory, where the illager banner is
//! the one with type 1 and data value 15. `Trim` with bare `Material` and
//! `Pattern` ids is the public format (pmmp, dragonfly), not captured here;
//! the ids are those of BDS's `TrimData`.

use unastar_rules::loot::{ArmorTrim, LootDrop};
use zuri_nbt::{NBTTag, tag};

use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_durability_damage, with_item_tag};
use crate::item::enchanting::enchanted;
use crate::registry::ItemRegistry;
use crate::server::game::durability::max_durability;

/// The banner type of the illager banner, whose data value is
/// [`ILLAGER_BANNER_DATA`].
const ILLAGER_BANNER: i32 = 1;
const ILLAGER_BANNER_DATA: i16 = 15;

/// `stack` with the wear, trim, banner type and enchantments of `drop`; a
/// plain book with enchantments becomes an enchanted book.
pub(crate) fn dress(mut stack: ItemStack, drop: &LootDrop, items: &ItemRegistry) -> ItemStack {
    if let Some(remaining) = drop.durability {
        stack = with_durability_left(stack, remaining);
    }
    if let Some(ArmorTrim { material, pattern }) = &drop.trim {
        let text = |value: &str| NBTTag::String(tag::String(value.to_owned()));
        let trim = [("Material", text(material)), ("Pattern", text(pattern))]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        stack = with_key(&stack, "Trim", NBTTag::Compound(tag::Compound(trim)));
    }
    if let Some(kind) = drop.banner_type {
        stack = with_key(&stack, "Type", NBTTag::Int(tag::Int(kind)));
        if kind == ILLAGER_BANNER {
            stack = stack.with_damage(ILLAGER_BANNER_DATA);
        }
    }
    if !drop.enchantments.is_empty()
        && let Some(result) = enchanted(&stack, &drop.enchantments, items)
    {
        stack = result;
    }
    stack
}

/// `stack` with `remaining` (0 to 1) of its durability left; an item that
/// does not wear is unchanged. The least worn-out item still has one use.
fn with_durability_left(stack: ItemStack, remaining: f32) -> ItemStack {
    let max = stack.item().map_or(0, max_durability);
    if max == 0 {
        return stack;
    }
    let damage = ((1.0 - remaining) * max as f32).floor() as i32;
    with_durability_damage(&stack, damage.clamp(0, max - 1))
}

fn with_key(stack: &ItemStack, key: &str, value: NBTTag) -> ItemStack {
    let mut compound = item_tag(stack).unwrap_or_default();
    compound.0.insert(key.to_owned(), value);
    with_item_tag(stack, compound)
}
