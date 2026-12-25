//! What a creative pick of a block gives where that is not the block's own
//! item, measured from BDS 1.26.51 (`data/measured/block_picks.json`,
//! `tools/bds-sweep/technical.py run picks`): every block whose own name
//! `/give` refuses was picked, and a few it knows.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::Deserialize;

/// What picking one block gives.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BlockPick {
    /// The item identifier (`minecraft:oak_sign`).
    pub item: String,
    /// What the pick with data gives, when it differs.
    #[serde(default)]
    pub with_data: Option<DataPick>,
}

/// The item of a pick with data and its name and lore.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DataPick {
    pub item: String,
    pub text: Vec<String>,
}

/// The measured pick table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BlockPicks {
    pub blocks: BTreeMap<String, BlockPick>,
    /// Blocks whose pick BDS ignores.
    pub no_item: BTreeSet<String>,
}

/// The table measured from BDS 1.26.51.
pub fn vanilla() -> &'static BlockPicks {
    static DATA: LazyLock<BlockPicks> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../data/measured/block_picks.json"))
            .expect("embedded measured block pick table decodes")
    });
    &DATA
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_measured_table_names_known_blocks_and_items() {
        let table = vanilla();
        for (block, pick) in &table.blocks {
            assert!(crate::blocks::get(block).is_some(), "{block}");
            assert!(crate::items::get(&pick.item).is_some(), "{block}");
            // The server gives the same item and only adds the lore.
            if let Some(data) = &pick.with_data {
                assert_eq!(data.item, pick.item, "{block}");
                assert_eq!(data.text, ["", "(+DATA)"], "{block}");
            }
        }
        assert!(table.blocks.len() > 300);
    }
}
