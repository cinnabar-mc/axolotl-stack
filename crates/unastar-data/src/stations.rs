//! Rules of the blocks whose window works on the player's own items: anvil,
//! grindstone, smithing table, enchanting table, stonecutter, cartography table,
//! loom and beacon.
//!
//! `data/measured/stations.json` holds what the BDS 1.26.51 captures show and,
//! under `unmeasured`, which values stand in for ones nobody has captured
//! (decision 0074).

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::LazyLock;

use serde::Deserialize;
use serde::de::IntoDeserializer;

use crate::item_components::RepairItem;

/// A block whose window works on items in the player's UI container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationKind {
    Anvil,
    Grindstone,
    SmithingTable,
    EnchantingTable,
    Stonecutter,
    CartographyTable,
    Loom,
    Beacon,
}

/// The window a station opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    /// `ContainerOpen` container type.
    #[serde(rename = "type")]
    pub container_type: i8,
    /// Slots of the window's `InventoryContent`.
    pub slots: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Station {
    window: Window,
    /// The station's blocks; an anvil's in the order it wears through.
    blocks: Vec<String>,
}

/// Levels anvil work costs before prior-work penalties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnvilLevels {
    pub rename: i32,
    /// Per unit of repair material.
    pub material: i32,
    /// Repairing with another of the same item.
    pub combine: i32,
}

/// How often survival work wears an anvil: `worn` of `uses`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wear {
    pub worn: u32,
    pub uses: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnvilRules {
    pub levels: AnvilLevels,
    /// Survival work costing this many levels or more is refused.
    pub too_expensive: i32,
    /// Characters a new name may have.
    pub max_name_length: usize,
    /// An enchanted book charges an item's levels divided by this, at least 1.
    pub book_divisor: i32,
    pub wear: Wear,
}

/// What repairs items the packs carry no `minecraft:repairable` for and whose
/// tier says nothing.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialRule {
    pub items: Vec<String>,
    /// Written as the component's rows are.
    pub with: RepairItem,
}

/// How two items, or an item and a material, repair.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairRules {
    /// Durability added when two items combine, in percent of the maximum.
    pub combine_bonus_percent: i32,
    /// Item tags whose items share the repair material of their tier's spear.
    pub tiers: Vec<String>,
    /// Goes before the tier's material.
    pub materials: Vec<MaterialRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnchantingRules {
    /// The item an enchant is paid with.
    pub material: String,
    pub bookshelf: String,
    /// Bookshelves beyond this many add nothing.
    pub max_bookshelves: u8,
    /// Words of the offer names, in draw order.
    pub name_words: Vec<String>,
}

#[derive(Deserialize)]
struct Table {
    stations: HashMap<StationKind, Station>,
    anvil: AnvilRules,
    repair: RepairRules,
    enchanting: EnchantingRules,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/measured/stations.json"))
        .expect("embedded station rules decode")
});

static BY_BLOCK: LazyLock<HashMap<&'static str, StationKind>> = LazyLock::new(|| {
    TABLE
        .stations
        .iter()
        .flat_map(|(kind, station)| station.blocks.iter().map(|block| (block.as_str(), *kind)))
        .collect()
});

/// The anvil of old worlds whose damage says broken. It works like the others until it
/// wears (not measured: BDS 1.26.51 gives it out and calls it broken).
const LEGACY_ANVIL: &str = "minecraft:deprecated_anvil";

/// The station the block `identifier` is.
pub fn of_block(identifier: &str) -> Option<StationKind> {
    if identifier == LEGACY_ANVIL {
        return Some(StationKind::Anvil);
    }
    BY_BLOCK.get(identifier).copied()
}

/// What an anvil block becomes when it wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worn {
    /// The next, more damaged anvil block.
    Damaged(&'static str),
    /// Nothing is left.
    Broken,
}

/// What the anvil block `identifier` wears into; `None` for other blocks.
pub fn worn_anvil(identifier: &str) -> Option<Worn> {
    if identifier == LEGACY_ANVIL {
        return Some(Worn::Broken);
    }
    let blocks = &TABLE.stations[&StationKind::Anvil].blocks;
    let stage = blocks.iter().position(|block| block == identifier)?;
    Some(
        blocks
            .get(stage + 1)
            .map_or(Worn::Broken, |next| Worn::Damaged(next)),
    )
}

impl FromStr for StationKind {
    type Err = serde::de::value::Error;

    /// The name the file and the recipes' station tags use
    /// (`stonecutter`, `cartography_table`).
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::deserialize(name.into_deserializer())
    }
}

impl StationKind {
    pub const ALL: [Self; 8] = [
        Self::Anvil,
        Self::Grindstone,
        Self::SmithingTable,
        Self::EnchantingTable,
        Self::Stonecutter,
        Self::CartographyTable,
        Self::Loom,
        Self::Beacon,
    ];

    pub fn window(self) -> Window {
        TABLE.stations[&self].window
    }
}

pub fn anvil() -> &'static AnvilRules {
    &TABLE.anvil
}

pub fn repair() -> &'static RepairRules {
    &TABLE.repair
}

pub fn enchanting() -> &'static EnchantingRules {
    &TABLE.enchanting
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_station_has_a_window_and_registered_blocks() {
        for kind in StationKind::ALL {
            let station = &TABLE.stations[&kind];
            assert!(station.window.slots >= 1, "{kind:?}");
            assert!(!station.blocks.is_empty(), "{kind:?}");
            for block in &station.blocks {
                assert!(crate::blocks::get(block).is_some(), "{block}");
                assert_eq!(of_block(block), Some(kind));
            }
        }
        assert_eq!(TABLE.stations.len(), StationKind::ALL.len());
        assert_eq!(of_block("minecraft:crafting_table"), None);
        assert_eq!("stonecutter".parse(), Ok(StationKind::Stonecutter));
        assert!("crafting_table".parse::<StationKind>().is_err());
    }

    #[test]
    fn an_anvil_wears_through_its_blocks_and_breaks() {
        let mut block = "minecraft:anvil";
        let mut stages = vec![block];
        while let Some(Worn::Damaged(next)) = worn_anvil(block) {
            block = next;
            stages.push(block);
        }
        assert_eq!(stages.len(), 3);
        assert_eq!(worn_anvil(block), Some(Worn::Broken));
        assert_eq!(worn_anvil("minecraft:grindstone"), None);
        // The one of old worlds is an anvil too, the last.
        assert_eq!(of_block(LEGACY_ANVIL), Some(StationKind::Anvil));
        assert_eq!(worn_anvil(LEGACY_ANVIL), Some(Worn::Broken));
        assert!(crate::blocks::get(LEGACY_ANVIL).is_some());
    }

    #[test]
    fn named_items_and_blocks_exist() {
        let rules = enchanting();
        assert!(crate::items::get(&rules.material).is_some());
        assert!(crate::blocks::get(&rules.bookshelf).is_some());
        for item in repair().materials.iter().flat_map(|rule| &rule.items) {
            assert!(crate::items::get(item).is_some(), "{item}");
        }
        assert!(anvil().wear.worn < anvil().wear.uses);
    }
}
