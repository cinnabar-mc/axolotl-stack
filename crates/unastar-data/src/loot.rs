//! Pack loot with measured block drops for blocks without a pack table.
use unastar_packs::packs::{Family, PackStack};
use unastar_rules::loot::{LootTable, LootTables, decode_table};

pub(crate) fn load(stack: &PackStack) -> Result<LootTables, String> {
    let mut tables = LootTables::default();
    let overrides: crate::runtime::Documents =
        serde_json::from_str(include_str!("../data/overrides/loot_tables/blocks.json"))
            .map_err(|e| e.to_string())?;
    for (name, table) in overrides {
        if name.starts_with("//") {
            continue;
        }
        tables.insert(
            decode_table(&name, "unastar_block_loot_override", &table)
                .map_err(|e| e.to_string())?,
        );
    }
    for (file, value) in crate::runtime::documents(stack, Family::LootTables)? {
        let name = file.trim_end_matches(".json");
        tables.insert(
            decode_table(name, "vanilla_behavior_pack", &value)
                .map_err(|e| format!("loot_tables/{file}: {e}"))?,
        );
    }
    Ok(tables)
}

pub fn vanilla() -> &'static LootTables {
    &crate::runtime::data().loot
}

pub fn get(name: &str) -> Option<&'static LootTable> {
    vanilla().get(name)
}
