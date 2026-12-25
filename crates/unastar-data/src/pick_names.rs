//! What BDS 1.26.51 calls an item a player picked (`GuiDataPickItem`), measured for every
//! item a pick of `data/measured/block_picks.json` gave (`data/measured/pick_names.json`,
//! `tools/bds-sweep/backlog_tables.py pick-names`).

use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(serde::Deserialize)]
struct Table {
    names: BTreeMap<String, String>,
}

static NAMES: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let table: Table = serde_json::from_str(include_str!("../data/measured/pick_names.json"))
        .expect("embedded measured pick names decode");
    table.names
});

/// The measured names, by the identifier of the item.
pub fn vanilla() -> &'static BTreeMap<String, String> {
    &NAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picked_item_has_a_name() {
        for (item, name) in vanilla() {
            assert!(crate::items::get(item).is_some(), "{item}");
            assert!(name.ends_with(".name"), "{item}: {name}");
        }
        let picks = crate::block_picks::vanilla();
        for (block, pick) in &picks.blocks {
            assert!(vanilla().contains_key(&pick.item), "{block}: {}", pick.item);
        }
    }
}
