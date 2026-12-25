//! Block and item names and data values from before the flattening, and what
//! they stand for in BDS 1.26.51.
//!
//! Source: `output/legacy_names.json`, written by
//! `tools/extract_legacy_names.py` from dumps of BDS's own upgrades (every
//! block name and data value of 1.12 in each game version since 1.16, and the
//! item names and data values of 1.16). The tool covers every old name the
//! captured command enums list and compares the result with the measured
//! `/give` sweep and recipe identities.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// A block-state value as the old name spelled it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum LegacyValue {
    /// A byte property.
    Bool(bool),
    /// An int property.
    Int(i32),
    /// A string property.
    String(String),
}

/// Block states by property name.
pub type LegacyStates = BTreeMap<String, LegacyValue>;

/// One state of an old block and the block it is now.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LegacyVariant {
    /// The old block's states, all of them.
    pub old: LegacyStates,
    /// Short identifier of the current block.
    pub block: String,
    /// The current block's states the old ones became.
    pub states: LegacyStates,
}

/// The old names. All names are short (`wool`, not `minecraft:wool`).
#[derive(Debug, Deserialize)]
pub struct LegacyNames {
    /// Old block names whose states did not change with the name; the target
    /// may be an old name itself (`concretepowder` is `concrete_powder`).
    pub renamed_blocks: BTreeMap<String, String>,
    /// Old block names and what each of their states became. The first
    /// variant is the bare name's.
    pub blocks: BTreeMap<String, Vec<LegacyVariant>>,
    /// Old item names that kept their data values under a new name.
    pub renamed_items: BTreeMap<String, String>,
    /// Item names (some still current, such as `sandstone`) and the items
    /// their data values became.
    pub items: BTreeMap<String, BTreeMap<i32, String>>,
}

impl LegacyNames {
    /// The item name and data value that `name` with `data` became, when
    /// either changed. A data value the old name never had is not mapped.
    pub fn item(&self, name: &str, data: i32) -> Option<(&str, i32)> {
        let renamed = self.renamed_items.get(name).map(String::as_str);
        self.items
            .get(renamed.unwrap_or(name))
            .and_then(|values| values.get(&data))
            .map(|item| (item.as_str(), 0))
            .or(renamed.map(|item| (item, data)))
    }
}

/// Decode the embedded table; consumers normally use [`vanilla`].
pub fn decode_vanilla() -> Result<LegacyNames, serde_json::Error> {
    serde_json::from_str(include_str!("../output/legacy_names.json"))
}

/// The embedded table.
pub fn vanilla() -> &'static LegacyNames {
    static TABLE: LazyLock<LegacyNames> =
        LazyLock::new(|| decode_vanilla().expect("embedded legacy names decode"));
    &TABLE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::ALL_BLOCKS;

    /// No old name the command enums list is left without a meaning, and
    /// every meaning is a block of the native palette.
    #[test]
    fn every_listed_block_name_is_a_block_or_an_old_name() {
        let table = decode_vanilla().unwrap();
        let known = |name: &str| {
            ALL_BLOCKS
                .iter()
                .any(|block| block.identifier.strip_prefix("minecraft:") == Some(name))
        };
        let commands = crate::commands::vanilla();
        let listed = commands
            .enums
            .iter()
            .find(|e| e.name == "Block")
            .expect("the Block enum");
        for value in &listed.values {
            let name = value.strip_prefix("minecraft:").unwrap_or(value);
            assert!(
                known(name)
                    || table.blocks.contains_key(name)
                    || table.renamed_blocks.contains_key(name),
                "{name}"
            );
        }
        for variant in table.blocks.values().flatten() {
            assert!(known(&variant.block), "{}", variant.block);
        }
        for target in table.renamed_blocks.values() {
            assert!(
                known(target) || table.blocks.contains_key(target),
                "{target}"
            );
        }
    }

    #[test]
    fn data_values_choose_the_item() {
        let table = vanilla();
        assert_eq!(table.item("wool", 14), Some(("red_wool", 0)));
        assert_eq!(table.item("log2", 1), Some(("dark_oak_log", 0)));
        assert_eq!(table.item("wool", 99), None);
        assert_eq!(table.item("tallgrass", 1), Some(("short_grass", 0)));
        // A renamed item keeps its data values.
        assert_eq!(table.item("stone_slab", 3), Some(("cobblestone_slab", 0)));
        assert_eq!(table.item("reeds", 5), Some(("sugar_cane", 5)));
        // A current name with old data values, and one without.
        assert_eq!(table.item("sandstone", 3), Some(("smooth_sandstone", 0)));
        assert_eq!(table.item("sandstone", 0), None);
        assert_eq!(table.item("diamond", 1), None);
    }

    /// An old name leads to a current one in one step, so looking one up
    /// again cannot go round in circles.
    #[test]
    fn what_an_old_item_became_is_current() {
        let table = vanilla();
        let became = table.items.values().flat_map(BTreeMap::values);
        for item in became {
            assert_eq!(table.item(item, 0), None, "{item}");
        }
        for renamed in table.renamed_items.values() {
            assert!(!table.renamed_items.contains_key(renamed), "{renamed}");
        }
    }
}
