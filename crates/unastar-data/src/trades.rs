//! The vanilla economy trade tables, embedded at build time and decoded once
//! (schema and drawing: [`unastar_rules::trade`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use unastar_rules::trade::{TradeTable, decode_table};

/// Build-generated canonical JSON: table by path.
pub const VANILLA_JSON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/trades.json"));

static VANILLA: LazyLock<BTreeMap<String, TradeTable>> = LazyLock::new(|| {
    let rows: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(VANILLA_JSON).expect("embedded trade JSON");
    rows.into_iter()
        .map(|(name, table)| {
            let decoded =
                decode_table(&name, &table).unwrap_or_else(|e| panic!("embedded trade table: {e}"));
            (name, decoded)
        })
        .collect()
});

/// Every table by the path a definition names it by
/// (`trading/economy_trades/farmer_trades.json`).
pub fn vanilla() -> &'static BTreeMap<String, TradeTable> {
    &VANILLA
}

pub fn get(path: &str) -> Option<&'static TradeTable> {
    VANILLA.get(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every table a vanilla definition names is embedded, and a villager's
    /// has the five tiers its badge shows.
    #[test]
    fn every_economy_table_of_the_packs_is_embedded() {
        let mut named = 0;
        for actor in ["minecraft:villager_v2", "minecraft:wandering_trader"] {
            let definition = crate::actor_definitions::get(actor).unwrap();
            let groups = definition.component_groups.values();
            for components in groups.chain([&definition.components]) {
                let path = components
                    .get("minecraft:economy_trade_table")
                    .and_then(|body| body.get("table")?.as_str());
                let Some(path) = path else {
                    continue;
                };
                let table = get(path).unwrap_or_else(|| panic!("{path} is not embedded"));
                let tiers = if actor == "minecraft:villager_v2" {
                    5
                } else {
                    1
                };
                assert_eq!(table.tiers.len(), tiers, "{path}");
                named += 1;
            }
        }
        assert_eq!(named, vanilla().len());
    }
}
