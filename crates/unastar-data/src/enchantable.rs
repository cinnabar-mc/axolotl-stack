//! Which enchantments each item takes and how well, for items without a
//! `minecraft:enchantable` component.
//!
//! `data/measured/enchantable_items.json` gives per item its enchantment slot
//! bits, as BDS 1.26.51 sends them with the item's enchanting-table offers, and
//! its enchantability (provenance in the file's `source`).

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer};
use unastar_rules::enchanting::ItemEnchanting;

/// How an item takes enchantments, as the file spells it.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(deserialize_with = "slot_bits")]
    slots: u32,
    value: i32,
}

/// `0x`-prefixed hexadecimal slot bits.
fn slot_bits<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.strip_prefix("0x")
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not a 0x bit mask")))
}

impl From<Row> for ItemEnchanting {
    fn from(row: Row) -> Self {
        Self {
            slots: row.slots,
            value: row.value,
        }
    }
}

/// A book item and how it takes enchantments.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    pub item: String,
    #[serde(deserialize_with = "slot_bits")]
    slots: u32,
    value: i32,
}

impl Book {
    pub fn enchanting(&self) -> ItemEnchanting {
        ItemEnchanting {
            slots: self.slots,
            value: self.value,
        }
    }
}

/// The book the table enchants and the enchanted book it becomes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Books {
    pub plain: Book,
    pub enchanted: Book,
}

#[derive(Deserialize)]
struct Table {
    items: HashMap<String, Row>,
    books: Books,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/measured/enchantable_items.json"))
        .expect("embedded enchantable items decode")
});

/// Slots and enchantability of the item `identifier`; `None` for books and for
/// items whose slots are not measured.
pub fn item(identifier: &str) -> Option<ItemEnchanting> {
    TABLE.items.get(identifier).copied().map(Into::into)
}

/// The plain and the enchanted book.
pub fn books() -> &'static Books {
    &TABLE.books
}

#[cfg(test)]
mod tests {
    use super::*;
    use unastar_rules::enchanting::slot;

    #[test]
    fn rows_are_registered_items_whose_packs_say_nothing() {
        let packs = crate::item_components::decode_vanilla().unwrap();
        let books = [&TABLE.books.plain.item, &TABLE.books.enchanted.item];
        for identifier in TABLE.items.keys().chain(books) {
            assert!(crate::items::get(identifier).is_some(), "{identifier}");
            let component = packs
                .iter()
                .find(|item| item.identifier == *identifier)
                .and_then(|item| item.components.enchantable.as_ref());
            assert_eq!(component, None, "{identifier} would never use its row");
        }
    }

    #[test]
    fn slots_and_enchantability_decode() {
        let facts = |name| item(name).map(|facts| (facts.slots, facts.value));
        assert_eq!(facts("minecraft:iron_sword"), Some((slot::SWORD, 14)));
        assert_eq!(facts("minecraft:mace"), Some((slot::MACE, 10)));
        assert_eq!(facts("minecraft:elytra"), Some((slot::ELYTRA, 0)));
        assert_eq!(facts("minecraft:book"), None);
        assert_eq!(books().plain.enchanting().slots, slot::ALL);
        assert_eq!(books().enchanted.enchanting().value, 0);
    }
}
