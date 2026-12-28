//! Break times and mining wear against the BDS 1.26.51 mining sweep.
//!
//! `unastar-data/data/measured/mining_ticks.json` records, per block state
//! and held stack (empty hand, every tool tier, Efficiency levels, Haste and
//! Mining Fatigue levels, non-tool items), the server ticks BDS took from the
//! click to the break (±1 tick) and, for held stacks, the durability damage
//! each break added. A break that needs `n` ticks of progress completes
//! `n - 1` ticks after the click tick, so a measurement is
//! [`break_ticks`] − 1.
//!
//! `+underwater` cells are not compared: the sweep's water source ran off
//! the player's head between trials (the recorded in-water flag is the
//! feet's), so most trials did not mine with a submerged head.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::*;
use crate::item::enchant::with_enchantments;
use crate::registry::BlockRegistry;
use crate::server::game::operator_blocks::is_for_operators;

const MEASURED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../unastar-data/data/measured/mining_ticks.json"
));

#[derive(Deserialize)]
struct Cell {
    ticks: Vec<Option<u32>>,
    median: Option<u32>,
    tool_item: Option<ToolItem>,
    #[serde(default)]
    commands: Vec<String>,
    #[serde(default)]
    wear: Option<Vec<Option<i32>>>,
}

#[derive(Deserialize)]
struct ToolItem {
    item: String,
    #[serde(default)]
    enchants: BTreeMap<String, u8>,
}

/// Block state key (`minecraft:oak_log[pillar_axis="y"]`) to its cells.
fn measured() -> BTreeMap<String, BTreeMap<String, Cell>> {
    serde_json::from_str(MEASURED).expect("measured mining table decodes")
}

fn block_of(state_key: &str) -> &'static BlockEntry {
    let name = state_key.split('[').next().unwrap();
    BlockRegistry::vanilla()
        .get_by_name(name)
        .unwrap_or_else(|| panic!("{name} is not a vanilla block"))
}

fn held(cell: &Cell) -> Option<ItemStack> {
    let tool = cell.tool_item.as_ref()?;
    let stack = crate::item::test_support::stack(&tool.item, 1);
    let enchants: Vec<_> = tool
        .enchants
        .iter()
        .map(|(name, level)| {
            let enchantment = name
                .parse::<Enchantment>()
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            (enchantment, *level)
        })
        .collect();
    Some(if enchants.is_empty() {
        stack
    } else {
        with_enchantments(&stack, enchants)
    })
}

/// The effect levels the cell's `/effect` commands gave the player (the
/// command's amplifier is 0-based).
fn conditions(cell: &Cell) -> MiningConditions {
    let mut conditions = MiningConditions {
        on_ground: true,
        ..MiningConditions::default()
    };
    for command in &cell.commands {
        let words: Vec<&str> = command.split_whitespace().collect();
        let [_, _, effect, _, amplifier, ..] = words[..] else {
            panic!("unexpected sweep command {command}");
        };
        let level = amplifier.parse::<u8>().unwrap() + 1;
        match effect {
            "haste" => conditions.haste = level,
            "mining_fatigue" => conditions.mining_fatigue = level,
            _ => panic!("unexpected sweep effect {effect}"),
        }
    }
    conditions
}

#[test]
fn measured_break_times_match_bds_within_a_tick() {
    let mut compared = 0;
    let mut wrong = Vec::new();
    for (state, cells) in measured() {
        let block = block_of(&state);
        for (variant, cell) in &cells {
            // Those are set up with other commands than effects.
            if variant.ends_with("+underwater") {
                continue;
            }
            let effects = conditions(cell);
            // Both effects count otherwise since 1.26.71 (the test below).
            if effects.haste + effects.mining_fatigue > 0 {
                continue;
            }
            let measured = cell
                .median
                .unwrap_or_else(|| panic!("{state}|{variant} did not break: {:?}", cell.ticks));
            let ours = break_ticks(block, held(cell).as_ref(), effects) - 1;
            compared += 1;
            if ours.abs_diff(measured) > 1 {
                wrong.push(format!(
                    "{state}|{variant}: {ours} ticks, BDS {measured} {:?}",
                    cell.ticks
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {compared} cells:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(compared > 150, "only {compared} cells compared");
}

/// Ticks from the hit to the break by hand on BDS 1.26.71, three trials each, all alike
/// (`docs/research/changes-bds-1.26.71.md`).
#[test]
fn haste_and_fatigue_count_as_on_bds_1_26_71() {
    for (block, haste, mining_fatigue, ticks) in [
        ("stone", 1, 0, 124),
        ("stone", 2, 0, 107),
        ("stone", 3, 0, 93),
        ("dirt", 0, 1, 49),
        ("dirt", 0, 2, 166),
    ] {
        let conditions = MiningConditions {
            on_ground: true,
            haste,
            mining_fatigue,
            ..MiningConditions::default()
        };
        let ours = break_ticks(block_of(&format!("minecraft:{block}")), None, conditions) - 1;
        assert_eq!(
            ours, ticks,
            "{block}, Haste {haste}, Fatigue {mining_fatigue}"
        );
    }
}

#[test]
fn measured_mining_wear_matches_bds() {
    let mut compared = 0;
    let mut wrong = Vec::new();
    for (state, cells) in measured() {
        let block = block_of(&state);
        for (variant, cell) in &cells {
            let (Some(wear), Some(stack)) = (cell.wear.as_ref(), held(cell)) else {
                continue;
            };
            let ours = mining_wear(block, &stack);
            for (trial, measured) in wear.iter().enumerate() {
                compared += 1;
                if *measured != Some(ours) {
                    wrong.push(format!(
                        "{state}|{variant} trial {trial}: wear {ours}, BDS {measured:?}"
                    ));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {compared} breaks:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(compared > 0, "the table records no wear");
}

/// Every block a survival player can break, once by hand and once with the
/// diamond tool of its kind, soft ones with shears and a sword as well
/// (`block_breaks.json`, `tools/bds-sweep/technical.py run breaking`).
#[derive(Deserialize)]
struct Breaks {
    /// `[ticks from the hit to the break, wear, Haste level if any]` by block and held
    /// item (`hand` without one). Blocks nobody breaks are in `stands`.
    breaks: BTreeMap<String, BTreeMap<String, Vec<i32>>>,
    stands: Vec<String>,
}

/// How a break differs from BDS, and for which blocks (a `*` stands for the
/// colour); their rows name the same gap.
const BREAKS_DIFFER: &[(&str, &[&str])] = &[];

#[test]
fn every_block_breaks_as_fast_and_wears_as_much_as_on_bds() {
    let bds: Breaks = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/block_breaks.json"
    )))
    .expect("measured breaks decode");
    let block = |name: &str| {
        BlockRegistry::vanilla()
            .get_by_name(&format!("minecraft:{name}"))
            .unwrap_or_else(|| panic!("{name} is not a vanilla block"))
    };
    let known = |name: &str| {
        BREAKS_DIFFER
            .iter()
            .flat_map(|(_, names)| *names)
            .any(|known| match known.strip_prefix('*') {
                Some(end) => name.ends_with(end),
                None => *known == name,
            })
    };
    let (mut wrong, mut mended) = (Vec::new(), Vec::new());
    for (name, by_tool) in &bds.breaks {
        let mut differs = Vec::new();
        for (held, measured) in by_tool {
            let (ticks, wear) = (measured[0].unsigned_abs(), measured[1]);
            // Haste counts otherwise since 1.26.71; the third number is its level.
            if measured.len() > 2 {
                continue;
            }
            let stack = (held != "hand")
                .then(|| crate::item::test_support::stack(&format!("minecraft:{held}"), 1));
            let conditions = MiningConditions {
                on_ground: true,
                ..MiningConditions::default()
            };
            // A break that never ends is `u32::MAX`.
            let ours = break_ticks(block(name), stack.as_ref(), conditions) - 1;
            let worn = stack
                .as_ref()
                .map_or(0, |stack| mining_wear(block(name), stack));
            if ours.abs_diff(ticks) > 1 || worn != wear {
                differs.push(format!(
                    "{name}|{held}: {ours} ticks, wear {worn}; BDS {ticks}, wear {wear}"
                ));
            }
        }
        if !known(name) {
            wrong.append(&mut differs);
        } else if differs.is_empty() {
            mended.push(name);
        }
    }
    for name in &bds.stands {
        // Allow, deny and border blocks have a hardness, but `may_break` keeps
        // them from everybody but operators.
        let breaks = break_ticks(block(name), None, MiningConditions::default()) != u32::MAX
            && !is_for_operators(block(name).block_id());
        if breaks && !known(name) {
            wrong.push(format!("{name} breaks; on BDS it stands"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(mended.is_empty(), "{mended:?} break like on BDS now");
}
