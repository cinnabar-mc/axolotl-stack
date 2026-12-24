//! The BDS 1.26.51 drop sweep (`unastar-data/data/measured/block_drops/`,
//! format in its README) as measured cells to compare drops with.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use unastar_rules::ids::Enchantment;

use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, StateValue};
use crate::registry::item::item_block_state;

/// Measured blocks whose drops are not compared, and why.
pub(super) const NOT_COMPARED: [(&str, &str); 8] = [
    (
        "bed",
        "the sweep's beds had no colour in their block entity and dropped red",
    ),
    ("infested_chiseled_stone_bricks", INFESTED),
    ("infested_cobblestone", INFESTED),
    ("infested_cracked_stone_bricks", INFESTED),
    ("infested_deepslate", INFESTED),
    ("infested_mossy_stone_bricks", INFESTED),
    ("infested_stone", INFESTED),
    ("infested_stone_bricks", INFESTED),
];
const INFESTED: &str = "still drops itself with silk touch, where BDS drops the host";

/// An egg a chicken laid into one of the sweep's 24912 hanging-sign samples.
const STRAY: (&str, &str) = ("pale_oak_hanging_sign", "minecraft:egg");

/// Stacks by item, data value and the block state they describe (0 for items
/// that are no block items), with their total count.
pub(super) type Outcome = BTreeMap<(String, i16, i32), u32>;

/// What breaking a block gave.
pub(super) fn outcome(stacks: &[ItemStack]) -> Outcome {
    let mut total = Outcome::new();
    for stack in stacks {
        let identity = (stack.item_id().to_owned(), stack.damage, stack.runtime_id);
        *total.entry(identity).or_default() += u32::from(stack.count);
    }
    total
}

#[derive(Deserialize)]
struct File {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    fit: Fit,
    states: Vec<BTreeMap<String, Value>>,
    tools: Vec<String>,
    observed: Option<BTreeMap<String, u32>>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Fit {
    Exact,
    Empirical,
    UnstableBlock,
    NotPlaceable,
    ServerCrash,
}

/// A state value as the sweep writes it: byte properties are numbers too.
#[derive(Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(untagged)]
enum Value {
    Number(i32),
    Text(String),
}

impl From<StateValue> for Value {
    fn from(value: StateValue) -> Self {
        match value {
            StateValue::Byte(bit) => Self::Number(bit.into()),
            StateValue::Int(number) => Self::Number(number),
            StateValue::Str(text) => Self::Text(text.to_owned()),
        }
    }
}

/// Cells of one block that dropped the same: every state with every tool.
pub(super) struct Cells {
    pub states: Vec<u32>,
    pub tools: Vec<Tool>,
    /// Samples per outcome of each (state, tool).
    pub outcomes: BTreeMap<Outcome, u32>,
}

/// A measured block and its sampled cells; a block that BDS stored as
/// another one, or that popped off while sampled, has none.
pub(super) struct SweptBlock {
    pub name: String,
    pub entry: &'static BlockEntry,
    pub cells: Vec<Cells>,
}

impl SweptBlock {
    /// What `tool` always drops in `group`'s states. `None` when that varies,
    /// or when a single outcome may be chance: 64 samples of leaves without a
    /// sapling, which the same kind of tool got from other states.
    pub fn fixed_outcome<'a>(&self, group: &'a Cells, tool: &Tool) -> Option<&'a Outcome> {
        let (outcome, _) = group.outcomes.first_key_value()?;
        let varies = |cells: &Cells| {
            cells.outcomes.len() > 1
                && cells.outcomes.contains_key(outcome)
                && cells.tools.iter().any(|other| other.kind() == tool.kind())
        };
        (group.outcomes.len() == 1 && !self.cells.iter().any(varies)).then_some(outcome)
    }
}

/// Every measured block, by name.
pub(super) fn blocks() -> Vec<SweptBlock> {
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../unastar-data/data/measured/block_drops");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|file| file.unwrap().path())
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    names.into_iter().map(|name| block(&dir, name)).collect()
}

fn block(dir: &Path, name: String) -> SweptBlock {
    let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
    let file: File = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name}: {error}"));
    let entry = BlockRegistry::vanilla()
        .get_by_name(&format!("minecraft:{name}"))
        .unwrap_or_else(|| panic!("{name} is no block"));
    let states: BTreeMap<BTreeMap<String, Value>, u32> = (entry.min_state_id..=entry.max_state_id)
        .map(|state| {
            let values = entry.data.properties.iter().map(|property| {
                let value = entry.state_value(state, property.name).unwrap();
                (property.name.to_owned(), value.into())
            });
            (values.collect(), state)
        })
        .collect();
    let cells = file
        .cases
        .into_iter()
        .filter(|case| matches!(case.fit, Fit::Exact | Fit::Empirical))
        .map(|case| {
            let mut outcomes = BTreeMap::new();
            for (observed, samples) in case.observed.expect("sampled outcomes") {
                *outcomes.entry(swept_outcome(&name, &observed)).or_default() += samples;
            }
            Cells {
                states: case.states.iter().map(|values| states[values]).collect(),
                tools: case.tools.iter().map(|key| Tool::new(key)).collect(),
                outcomes,
            }
        })
        .collect();
    SweptBlock { name, entry, cells }
}

/// `name@data` + `x` + count per stack, joined by `;`, `""` for nothing.
fn swept_outcome(block: &str, observed: &str) -> Outcome {
    let mut total = Outcome::new();
    for stack in observed.split(';').filter(|stack| !stack.is_empty()) {
        let (identity, count) = stack.rsplit_once('x').unwrap();
        let (item, data) = identity.rsplit_once('@').unwrap();
        if (block, item) != STRAY {
            let identity = swept_identity(item, data.parse().unwrap());
            *total.entry(identity).or_default() += count.parse::<u32>().unwrap();
        }
    }
    total
}

/// The item, data value and described block state of a stack the sweep read
/// as `item` with `data`. For a block item it read the data off the block
/// state the stack describes, whatever state was broken: never 0 where
/// `/give`'s stack describes another state than the block's first (a chest
/// facing north reads 2), else 0, but for the few drops that describe a
/// state `/give` does not (mushroom blocks 14, glow lichen 63): the value of
/// their only property.
fn swept_identity(item: &str, data: i16) -> (String, i16, i32) {
    let registry = BlockRegistry::vanilla();
    let Some(given) = item_block_state(registry, item) else {
        return (item.to_owned(), data, 0);
    };
    let block = registry.get_by_runtime_id(given).unwrap();
    let state = if data != 0 && given == block.min_state_id {
        let [property] = block.data.properties else {
            panic!("{item}@{data}: which state?");
        };
        block
            .with_state_value(given, property.name, StateValue::Int(data.into()))
            .unwrap_or_else(|| panic!("{item}@{data}: no such state"))
    } else {
        assert_eq!(data == 0, given == block.min_state_id, "{item}@{data}");
        given
    };
    (item.to_owned(), 0, i32::try_from(state).unwrap())
}

/// A tool of the sweep.
pub(super) struct Tool {
    pub key: String,
    /// `None`: the hand.
    pub stack: Option<ItemStack>,
}

impl Tool {
    /// From its key: `hand`, `shears`, `diamond_pickaxe+fortune2`.
    fn new(key: &str) -> Self {
        let (item, enchantment) = key.split_once('+').unwrap_or((key, ""));
        let stack = (item != "hand").then(|| {
            let stack = crate::item::test_support::stack(&format!("minecraft:{item}"), 1);
            let Some(digits) = enchantment.find(|c: char| c.is_ascii_digit()) else {
                return stack;
            };
            let (name, level) = enchantment.split_at(digits);
            let name: Enchantment = name.parse().unwrap_or_else(|e| panic!("{key}: {e}"));
            with_enchantments(&stack, [(name, level.parse().unwrap())])
        });
        Self {
            key: key.to_owned(),
            stack,
        }
    }

    /// The key without its tier: `pickaxe+fortune2`.
    pub fn kind(&self) -> &str {
        let item = self.key.split('+').next().unwrap_or_default();
        &self.key[item.find('_').map_or(0, |at| at + 1)..]
    }

    /// What decides random drops besides the block: the enchantment, or
    /// `shears`, or `plain`.
    pub fn enchantment(&self) -> &str {
        match self.key.split_once('+') {
            Some((_, enchantment)) => enchantment,
            None if self.key == "shears" => "shears",
            None => "plain",
        }
    }
}

/// What BDS dropped and what unastar did in the same mix of cells.
#[derive(Default)]
pub(super) struct Sides {
    bds: Histogram,
    ours: Histogram,
}

/// Both sides of every group of cells, by a label that says which.
#[derive(Default)]
pub(super) struct Groups(BTreeMap<String, Sides>);

impl Groups {
    pub fn record(&mut self, label: String, bds: &BTreeMap<Outcome, u32>, ours: &Histogram) {
        let sides = self.0.entry(label).or_default();
        for (outcome, &samples) in bds {
            sides.bds.add(outcome, samples);
        }
        for (outcome, &breaks) in &ours.0 {
            sides.ours.add(outcome, breaks);
        }
    }

    pub fn different(&self, by: impl Fn(&Sides) -> Vec<String>) -> Vec<String> {
        let of_group = |(label, sides)| by(sides).into_iter().map(move |w| format!("{label}: {w}"));
        self.0.iter().flat_map(of_group).collect()
    }
}

/// Breaks by what they dropped.
#[derive(Default)]
pub(super) struct Histogram(BTreeMap<Outcome, u32>);

impl Histogram {
    pub fn add(&mut self, outcome: &Outcome, breaks: u32) {
        match self.0.get_mut(outcome) {
            Some(seen) => *seen += breaks,
            None => {
                self.0.insert(outcome.clone(), breaks);
            }
        }
    }

    fn breaks(&self) -> f64 {
        self.0.values().map(|&breaks| f64::from(breaks)).sum()
    }

    /// The mean and variance of a number that depends on the outcome.
    fn moments(&self, number: impl Fn(&Outcome) -> f64) -> (f64, f64) {
        let sum = |power| -> f64 {
            let term = |(outcome, &breaks): (&Outcome, &u32)| {
                f64::from(breaks) * number(outcome).powi(power)
            };
            self.0.iter().map(term).sum()
        };
        let mean = sum(1) / self.breaks();
        (mean, (sum(2) / self.breaks() - mean * mean).max(0.0))
    }
}

/// Standard errors two shares or means may lie apart. With the sweep's sample
/// counts a right table passes with any seed but a few in ten thousand.
const BOUND: f64 = 5.0;

impl Sides {
    /// The outcomes whose shares differ.
    pub fn different_shares(&self) -> Vec<String> {
        let (n, m) = (self.bds.breaks(), self.ours.breaks());
        let mut wrong = Vec::new();
        let outcomes = self.bds.0.keys().chain(self.ours.0.keys());
        for outcome in outcomes.collect::<std::collections::BTreeSet<_>>() {
            let count = |side: &Histogram| f64::from(side.0.get(outcome).copied().unwrap_or(0));
            let (bds, ours) = (count(&self.bds), count(&self.ours));
            let pooled = (bds + ours) / (n + m);
            let error = (pooled * (1.0 - pooled) * (1.0 / n + 1.0 / m)).sqrt();
            if (bds / n - ours / m).abs() > BOUND * error {
                wrong.push(format!(
                    "{outcome:?}: BDS {:.4}, ours {:.4}",
                    bds / n,
                    ours / m
                ));
            }
        }
        wrong
    }

    /// The items whose mean count per break differs.
    pub fn different_means(&self) -> Vec<String> {
        let items: std::collections::BTreeSet<&str> = [&self.bds, &self.ours]
            .into_iter()
            .flat_map(|side| side.0.keys().flat_map(|outcome| outcome.keys()))
            .map(|(item, ..)| item.as_str())
            .collect();
        let mut wrong = Vec::new();
        for item in items {
            let count = |outcome: &Outcome| -> f64 {
                let of_item = outcome.iter().filter(|((name, ..), _)| name == item);
                of_item.map(|(_, &count)| f64::from(count)).sum()
            };
            let (bds, bds_variance) = self.bds.moments(count);
            let (ours, our_variance) = self.ours.moments(count);
            let error =
                (bds_variance / self.bds.breaks() + our_variance / self.ours.breaks()).sqrt();
            if (bds - ours).abs() > BOUND * error {
                wrong.push(format!("{item}: BDS {bds:.4} per break, ours {ours:.4}"));
            }
        }
        wrong
    }
}
