//! Economy tables indexed by the path in the actor definition.
use std::collections::BTreeMap;
use unastar_packs::packs::{Family, PackStack};
use unastar_rules::trade::{TradeTable, decode_table};

pub(crate) fn load(stack: &PackStack) -> Result<BTreeMap<String, TradeTable>, String> {
    crate::runtime::documents(stack, Family::Trading)?
        .into_iter()
        .filter(|(path, _)| path.starts_with("economy_trades/"))
        .map(|(path, value)| {
            let name = format!("trading/{path}");
            let table = decode_table(&name, &value).map_err(|e| e.to_string())?;
            Ok((name, table))
        })
        .collect()
}

pub fn vanilla() -> &'static BTreeMap<String, TradeTable> {
    &crate::runtime::data().trades
}

pub fn get(path: &str) -> Option<&'static TradeTable> {
    vanilla().get(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every table a vanilla definition names is embedded, and a villager's
    /// has the five tiers its badge shows.
    #[test]
    fn every_economy_table_of_the_packs_is_embedded() {
        if !crate::runtime::test_pack() {
            return;
        }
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
