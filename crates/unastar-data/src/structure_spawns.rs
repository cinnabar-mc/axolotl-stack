//! What spawns inside generated structures (`data/overrides/structure_spawns.json`;
//! its `source` says where each part comes from), as spawn rules in the packs'
//! own format.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use serde::Deserialize;

use crate::spawn_rules::{SpawnRuleFile, decode};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    #[serde(rename = "source")]
    _source: HashMap<String, String>,
    structures: BTreeMap<String, Vec<serde_json::Value>>,
}

static TABLE: LazyLock<BTreeMap<String, Vec<SpawnRuleFile>>> = LazyLock::new(|| {
    let table: Table =
        serde_json::from_str(include_str!("../data/overrides/structure_spawns.json"))
            .expect("embedded structure spawns decode");
    let rules = |(structure, rules): (String, Vec<serde_json::Value>)| {
        let rules = rules
            .iter()
            .map(|rule| decode(&structure, rule).unwrap_or_else(|error| panic!("{error}")))
            .collect();
        (structure, rules)
    };
    table.structures.into_iter().map(rules).collect()
});

/// The spawn rules of each structure, by its name.
pub fn vanilla() -> &'static BTreeMap<String, Vec<SpawnRuleFile>> {
    &TABLE
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_fortress_has_its_five_kinds() {
        let fortress = &super::vanilla()["minecraft:fortress"];
        let kinds: Vec<&str> = fortress.iter().map(|rule| rule.identifier()).collect();
        assert_eq!(kinds.len(), 5);
        assert!(kinds.contains(&"minecraft:blaze"));
        assert!(kinds.contains(&"minecraft:wither_skeleton"));
    }
}
