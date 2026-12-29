//! What the names of structures stand for: those `/locate` takes, and the
//! destinations of explorer maps (`data/overrides/structure_names.json`; its
//! `source` says where each part comes from).

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// The mark an explorer map has at its destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapIcon {
    Monument,
    Mansion,
    /// The cross on a buried treasure map.
    Treasure,
    VillageSnowy,
    VillageTaiga,
    VillagePlains,
    VillageSavanna,
    VillageDesert,
    JungleTemple,
    WitchHut,
    TrialChambers,
    AbandonedCamp,
    AncientCity,
    Mineshaft,
    DesertPyramid,
    WarmOceanRuins,
}

/// The map to one destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplorerMap {
    /// The data value of its filled map.
    pub data: i16,
    pub icon: MapIcon,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    #[serde(rename = "source")]
    _source: HashMap<String, String>,
    java: HashMap<String, Vec<String>>,
    maps: HashMap<String, ExplorerMap>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let mut table: Table =
        serde_json::from_str(include_str!("../data/overrides/structure_names.json"))
            .expect("embedded structure names decode");
    for names in table.java.values_mut() {
        for name in names {
            name.insert_str(0, "minecraft:");
        }
    }
    table
});

/// `name` without the vanilla namespace.
fn bare(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// The Java structures `name` stands for, with their namespace; none for a
/// structure only Bedrock has.
pub fn java(name: &str) -> &'static [String] {
    TABLE.java.get(bare(name)).map_or(&[], Vec::as_slice)
}

/// The explorer map to `destination`.
pub fn map(destination: &str) -> Option<ExplorerMap> {
    TABLE.maps.get(bare(destination)).copied()
}

/// The destination of the map with a data value, if it is an explorer map.
pub fn destination(data: i16) -> Option<&'static str> {
    let mut maps = TABLE.maps.iter();
    maps.find(|(_, map)| map.data == data)
        .map(|(name, _)| name.as_str())
}

/// The data value of a locked map: the texture between the treasure map's and
/// the snowy village's.
pub const LOCKED_MAP_DATA: i16 = 6;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const PACK: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/vanilla_bp");

    /// Each map has the texture and the name the pack gives its data value.
    #[test]
    fn map_data_values_are_the_packs_texture_positions() {
        if !crate::runtime::test_pack() {
            return;
        }
        let path = format!("{PACK}/resource_pack/textures/item_texture.json");
        let text = std::fs::read_to_string(path).unwrap();
        let start = text.find("\"textures/items/map_filled\"").unwrap();
        let end = start + text[start..].find(']').unwrap();
        let list = format!("[{}]", &text[start..end]);
        let textures: Vec<String> = serde_json::from_str(&list).unwrap();
        let texture = |data: i16| {
            textures[data as usize]
                .strip_prefix("textures/items/map_")
                .unwrap()
        };
        assert_eq!(texture(LOCKED_MAP_DATA), "locked");
        assert_eq!(texture(map("buriedtreasure").unwrap().data), "nautilus");
        for name in ["monument", "mansion", "jungle_temple", "trial_chambers"] {
            assert_eq!(texture(map(name).unwrap().data), name);
        }
        for biome in ["snowy", "taiga", "plains", "savanna", "desert"] {
            let village = map(&format!("village_{biome}")).unwrap();
            assert_eq!(texture(village.data), format!("{biome}_village"));
        }
        let mut used: Vec<i16> = TABLE.maps.values().map(|map| map.data).collect();
        used.sort_unstable();
        let explorers: Vec<i16> = (3..textures.len() as i16)
            .filter(|data| *data != LOCKED_MAP_DATA)
            .collect();
        assert_eq!(used, explorers, "one map for each texture");
    }

    /// The destinations of every `exploration_map` the pack ships are known.
    #[test]
    fn every_destination_of_the_pack_has_a_map() {
        if !crate::runtime::test_pack() {
            return;
        }
        fn destinations(value: &Value, found: &mut Vec<String>) {
            match value {
                Value::Object(fields) => {
                    if fields.get("function").and_then(Value::as_str) == Some("exploration_map") {
                        found.push(fields["destination"].as_str().unwrap().to_owned());
                    }
                    fields.values().for_each(|value| destinations(value, found));
                }
                Value::Array(values) => {
                    values.iter().for_each(|value| destinations(value, found));
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        for table in crate::loot::vanilla().iter() {
            destinations(&table.canonical, &mut found);
        }
        let trades =
            format!("{PACK}/behavior_pack/trading/economy_trades/cartographer_trades.json");
        let trades = std::fs::read_to_string(trades).unwrap();
        destinations(&serde_json::from_str(&trades).unwrap(), &mut found);
        assert!(found.len() > 20, "{found:?}");
        for destination in found {
            assert!(map(&destination).is_some(), "{destination}");
        }
    }

    #[test]
    fn a_name_covers_the_structures_of_every_biome() {
        assert_eq!(java("minecraft:village").len(), 5);
        assert_eq!(java("minecraft:mansion"), ["minecraft:mansion"]);
        assert!(java("minecraft:abandoned_camp_taiga").is_empty());
    }
}
