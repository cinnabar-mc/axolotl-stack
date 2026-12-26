//! What the blocks and items of an older world are in 1.26.70.
//!
//! A world keeps every chunk as the version that last saved it did, with the names and
//! states of that time. Source: `output/block_upgrades.json`, written by
//! `tools/extract_block_upgrades.py` from pmmp's BedrockBlockUpgradeSchema and
//! BedrockItemUpgradeSchema (CC0-1.0): one step for each change of names between 1.9 and
//! 1.26.70. The tool takes every state of every palette from 1.9 on through the steps and
//! stops at one that does not end in the palette of 1.26.70.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use serde::Deserialize;

use crate::legacy_names::{LegacyStates, LegacyValue};

/// The version of the block states of 1.26.70: 1.21.60.33, which did not change since,
/// not even when 1.26.60 and 1.26.70 gave five blocks more states.
pub const CURRENT_VERSION: i32 = 18_168_865;

/// A block as a world of some version names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OldBlock {
    /// With its namespace.
    pub name: String,
    pub states: LegacyStates,
}

/// A name made of a state's value.
#[derive(Debug, Deserialize)]
struct Flattened {
    prefix: String,
    property: String,
    suffix: String,
    /// The part of the name for a value, where it is not the value itself.
    values: HashMap<String, String>,
}

impl Flattened {
    fn name(&self, states: &LegacyStates) -> Option<String> {
        let value = match states.get(&self.property)? {
            LegacyValue::Bool(value) => u8::from(*value).to_string(),
            LegacyValue::Int(value) => value.to_string(),
            LegacyValue::String(value) => value.clone(),
        };
        let part = self.values.get(&value).unwrap_or(&value);
        Some(format!("{}{part}{}", self.prefix, self.suffix))
    }
}

#[derive(Debug, Deserialize)]
struct Changed {
    name: String,
    /// Old values and what they became; one that is not listed stays.
    values: Vec<(LegacyValue, LegacyValue)>,
}

/// A row for one state or several of a block.
#[derive(Debug, Deserialize)]
struct Row {
    /// What a state has to have for the row to be its own.
    old: LegacyStates,
    new: LegacyStates,
    /// The states that stay as they are.
    copied: Vec<String>,
    name: Option<String>,
    flattened: Option<Flattened>,
}

/// One change of the names. Everything is listed by the old name of the block, and by
/// the old names of its states.
#[derive(Debug, Deserialize)]
struct Step {
    /// The version of the block states after it.
    version: i32,
    renamed: HashMap<String, String>,
    added: HashMap<String, LegacyStates>,
    removed: HashMap<String, Vec<String>>,
    changed: HashMap<String, BTreeMap<String, Changed>>,
    flattened: HashMap<String, Flattened>,
    /// The first row that fits is all that happens to a state.
    states: HashMap<String, Vec<Row>>,
}

impl Step {
    fn take(&self, block: &mut OldBlock) {
        let OldBlock { name, states } = block;
        for row in self.states.get(&*name).into_iter().flatten() {
            let fits = |(key, old): (&String, _)| states.get(key) == Some(old);
            if !row.old.iter().all(fits) {
                continue;
            }
            let flat = || row.flattened.as_ref()?.name(states);
            let Some(new) = row.name.clone().or_else(flat) else {
                continue;
            };
            let copied = row.copied.iter();
            let copied = copied.filter_map(|key| Some((key.clone(), states.get(key)?.clone())));
            let states = row.new.clone().into_iter().chain(copied).collect();
            *block = OldBlock { name: new, states };
            return;
        }
        let mut new = self.renamed.get(&*name).cloned();
        if let Some(rule) = self.flattened.get(&*name)
            && let Some(flat) = rule.name(states)
        {
            new = Some(flat);
            states.remove(&rule.property);
        }
        for (key, value) in self.added.get(&*name).into_iter().flatten() {
            states.entry(key.clone()).or_insert_with(|| value.clone());
        }
        for key in self.removed.get(&*name).into_iter().flatten() {
            states.remove(key);
        }
        for (key, changed) in self.changed.get(&*name).into_iter().flatten() {
            let Some(old) = states.remove(key) else {
                continue;
            };
            let mut values = changed.values.iter();
            let value = values.find(|(before, _)| *before == old);
            let value = value.map_or(old, |(_, after)| after.clone());
            states.insert(changed.name.clone(), value);
        }
        if let Some(new) = new {
            *name = new;
        }
    }
}

#[derive(Debug, Deserialize)]
struct DataValues {
    version: i32,
    /// The blocks of 1.12 by their data values.
    blocks: HashMap<String, BTreeMap<i32, OldBlock>>,
}

#[derive(Debug, Deserialize)]
struct ItemStep {
    renamed: HashMap<String, String>,
    data_values: HashMap<String, BTreeMap<i32, String>>,
}

#[derive(Debug, Deserialize)]
struct Upgrades {
    steps: Vec<Step>,
    data_values: DataValues,
    numbers: HashMap<u8, String>,
    items: Vec<ItemStep>,
    item_numbers: HashMap<i32, String>,
}

/// Read when the first old name is met.
static UPGRADES: LazyLock<Upgrades> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../output/block_upgrades.json"))
        .expect("the embedded upgrades decode")
});

/// Makes of `block`, saved with the block state version `version`, what it is today.
/// A name nobody ever changed stays, known or not.
pub fn upgrade(block: &mut OldBlock, version: i32) {
    let steps = &UPGRADES.steps;
    for (index, step) in steps.iter().enumerate() {
        // The game did not always count the version up. Then a state of it does not say
        // which of the steps it has behind it, and all are taken.
        let beside = [index.checked_sub(1), Some(index + 1)];
        let shared = beside.into_iter().flatten();
        let shared = shared
            .filter_map(|beside| steps.get(beside))
            .any(|beside| beside.version == step.version);
        if version < step.version || (version == step.version && shared) {
            step.take(block);
        }
    }
}

/// The canonical state today of the one that had `number` in 1.26.51 (`None`: it had no
/// such number). What this server saved until it became 1.26.70 can hold such numbers:
/// the stacks of a player, and chunks from before 2026-11-11.
pub fn numbered_in_1_26_51(number: u32) -> Option<u32> {
    /// The first number of a run then, how many there are, and the first one today.
    static RUNS: LazyLock<Vec<[u32; 3]>> = LazyLock::new(|| {
        let runs: Vec<[u32; 2]> =
            serde_json::from_str(include_str!("../output/old_block_numbers.json"))
                .expect("the embedded numbers decode");
        let mut then = 0;
        let run = |[length, today]: [u32; 2]| {
            then += length;
            [then - length, length, today]
        };
        runs.into_iter().map(run).collect()
    });
    let after = RUNS.partition_point(|[then, ..]| *then <= number);
    let [then, length, today] = RUNS[after.checked_sub(1)?];
    (number - then < length).then(|| today + number - then)
}

/// The block of today of the 1.12 block `name` (with its namespace) and data value
/// `data`, which older saves have too. A value it never had is 0, as BDS reads it
/// (`tools/bds-sweep/old_chunks.py`). `None` for a block 1.12 did not have.
pub fn with_data_value(name: &str, data: i32) -> Option<OldBlock> {
    let table = &UPGRADES.data_values;
    let rows = table.blocks.get(name)?;
    let mut block = rows.get(&data).or_else(|| rows.get(&0))?.clone();
    upgrade(&mut block, table.version);
    Some(block)
}

/// The block of today of a block number, from before blocks were saved by name. A number
/// no block had is air, as BDS reads it.
pub fn numbered(number: u8, data: u8) -> OldBlock {
    let name = UPGRADES.numbers.get(&number);
    let block = name.and_then(|name| with_data_value(name, i32::from(data)));
    block.unwrap_or_else(|| OldBlock {
        name: "minecraft:air".to_owned(),
        states: LegacyStates::new(),
    })
}

/// The item of today of the item `name` (with its namespace) with the data value `data`,
/// and its data value.
///
/// A saved item has no version, so every step is tried. The old names today's registry
/// still lists (`minecraft:wool`) are no items anybody can have.
pub fn item(name: &str, data: i32) -> (String, i32) {
    /// Every name a step changes. Nearly every item is none of them.
    static CHANGED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
        let steps = UPGRADES.items.iter();
        let names = steps.flat_map(|step| step.renamed.keys().chain(step.data_values.keys()));
        names.map(String::as_str).collect()
    });
    if !CHANGED.contains(name) {
        return (name.to_owned(), data);
    }
    let (mut name, mut data) = (name.to_owned(), data);
    for step in &UPGRADES.items {
        let new = step.data_values.get(&name).and_then(|new| new.get(&data));
        if let Some(new) = new {
            (name, data) = (new.clone(), 0);
        } else if let Some(new) = step.renamed.get(&name) {
            name.clone_from(new);
        }
    }
    (name, data)
}

/// The name of an item number, from before items were saved by name.
pub fn numbered_item(number: i32) -> Option<&'static str> {
    UPGRADES.item_numbers.get(&number).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{self, StateValue};

    fn old(name: &str, states: &[(&str, LegacyValue)]) -> OldBlock {
        OldBlock {
            name: name.to_owned(),
            states: states
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        }
    }

    fn text(value: &str) -> LegacyValue {
        LegacyValue::String(value.to_owned())
    }

    /// Whether the native palette has exactly this state.
    fn is_of_today(block: &OldBlock) -> bool {
        let Some(data) = blocks::get(&block.name) else {
            return false;
        };
        data.properties.len() == block.states.len()
            && data.properties.iter().all(|property| {
                let value = match block.states.get(property.name) {
                    Some(LegacyValue::Bool(value)) => StateValue::Byte(u8::from(*value)),
                    Some(LegacyValue::Int(value)) => StateValue::Int(*value),
                    Some(LegacyValue::String(value)) => {
                        return property.values.iter().any(
                            |known| matches!(known, StateValue::Str(known) if known == value),
                        );
                    }
                    None => return false,
                };
                property.values.contains(&value)
            })
    }

    /// Two states of every block name that ever changed, one of the oldest version that
    /// had it and one of the newest.
    #[test]
    fn old_states_become_those_the_recorded_palettes_have() {
        type Sample = (String, LegacyStates, i32, String, LegacyStates);
        let samples: Vec<Sample> =
            serde_json::from_str(include_str!("../tests/fixtures/old_block_states.json")).unwrap();
        assert!(samples.len() > 2000);
        for (name, states, version, name_today, states_today) in samples {
            let before = OldBlock { name, states };
            let mut block = before.clone();
            upgrade(&mut block, version);
            let after = OldBlock {
                name: name_today,
                states: states_today,
            };
            assert_eq!(block, after, "{before:?} of {version:#x}");
            assert!(is_of_today(&block), "{block:?}");
        }
    }

    #[test]
    fn a_block_of_each_way_to_change() {
        // Renamed and split by a state.
        let mut wool = old("minecraft:wool", &[("color", text("silver"))]);
        upgrade(&mut wool, 17_563_649);
        assert_eq!(wool, old("minecraft:light_gray_wool", &[]));
        // The version did not change with the name.
        let mut chain = old("minecraft:chain", &[("pillar_axis", text("x"))]);
        upgrade(&mut chain, CURRENT_VERSION);
        assert_eq!(
            chain,
            old("minecraft:iron_chain", &[("pillar_axis", text("x"))])
        );
        // One of a newer game stays as it is.
        let newer = old("minecraft:chain", &[("glow", LegacyValue::Bool(true))]);
        let mut block = newer.clone();
        upgrade(&mut block, CURRENT_VERSION + 1);
        assert_eq!(block, newer);
        let mut unknown = old("minecraft:never_was", &[]);
        upgrade(&mut unknown, 0);
        assert_eq!(unknown, old("minecraft:never_was", &[]));
    }

    #[test]
    fn every_number_and_data_value_is_a_block_of_today() {
        let air = old("minecraft:air", &[]);
        let mut empty = Vec::new();
        for (number, data) in (0..=u8::MAX).flat_map(|n| (0..16).map(move |data| (n, data))) {
            let block = numbered(number, data);
            assert!(is_of_today(&block), "{number}:{data}: {block:?}");
            if block == air && data == 0 {
                empty.push(number);
            }
        }
        // 166 and 230 were never given to a block.
        assert_eq!(empty, [0, 166, 230]);
        assert_eq!(numbered(35, 14), old("minecraft:red_wool", &[]));
        assert_eq!(numbered(1, 15), old("minecraft:stone", &[]));
    }

    /// The numbers 1.26.51 gave stone, air, the first and the last block, and a wire of
    /// signal 5, which has more states today.
    #[test]
    fn numbers_of_1_26_51_are_the_same_blocks_today() {
        for (number, name) in [
            (0, "minecraft:cyan_terracotta"),
            (3317, "minecraft:stone"),
            (7411, "minecraft:wooden_door"),
            (17_025, "minecraft:air"),
        ] {
            let today = numbered_in_1_26_51(number).unwrap();
            assert_eq!(blocks::by_runtime_id(today).unwrap().identifier, name);
        }
        let all: HashSet<u32> = (0..22_091).filter_map(numbered_in_1_26_51).collect();
        assert_eq!(all.len(), 22_091);
        assert_eq!(numbered_in_1_26_51(22_091), None);
        let wire = blocks::get("minecraft:redstone_wire").unwrap();
        let wires = all.iter().filter(|state| {
            let states = wire.min_state_id..=wire.max_state_id;
            states.contains(state)
                && wire.state_value(**state, "redstone_east") == Some(StateValue::Str("none"))
        });
        assert_eq!(wires.count(), 16);
    }

    #[test]
    fn items_have_their_names_of_today() {
        for (name, data, now, now_data) in [
            ("minecraft:wool", 14, "minecraft:red_wool", 0),
            ("minecraft:dye", 4, "minecraft:lapis_lazuli", 0),
            ("minecraft:record_13", 0, "minecraft:music_disc_13", 0),
            ("minecraft:iron_sword", 40, "minecraft:iron_sword", 40),
            ("minecraft:chain", 0, "minecraft:iron_chain", 0),
            ("other:chain", 3, "other:chain", 3),
        ] {
            assert_eq!(item(name, data), (now.to_owned(), now_data), "{name}");
        }
        assert_eq!(numbered_item(264), Some("minecraft:diamond"));
        let names = UPGRADES.item_numbers.values();
        let unknown = names.filter(|name| {
            let (now, _) = item(name, 0);
            crate::items::get(&now).is_none()
        });
        // Those of blocks inside others (`minecraft:item.iron_door`).
        assert!(unknown.count() < 20);
    }
}
