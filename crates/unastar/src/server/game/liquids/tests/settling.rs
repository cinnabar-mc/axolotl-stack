//! What the liquids of new terrain do in their first ticks, beside what BDS 1.26.51 did
//! with the 18 of 128 chunks that changed (`liquids_settling.json`, two worlds).
//!
//! The table has the cells that changed and not the rock around them. So the rest is
//! stone here; what came from a cell the table does not have (the first ticks, a flow
//! from the next chunk) is put in as it was recorded, and the engine has to do all the
//! others by itself.

use std::collections::{BTreeMap, HashMap};

use glam::IVec3;
use serde_json::Value;

use super::*;
use crate::world::chunk::blocks;

/// A liquid and its depth; `None` for anything else.
type Seen = Option<(LiquidKind, u8)>;

struct Step {
    pos: IVec3,
    tick: u64,
    before: Seen,
    after: Seen,
}

fn table() -> Value {
    let text = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/liquids_settling.json"
    ));
    serde_json::from_str(text).unwrap()
}

fn seen(text: &str) -> Seen {
    let (kind, depth) = text.split_once(' ')?;
    let kind = match kind {
        "water" => LiquidKind::Water,
        "lava" => LiquidKind::Lava,
        _ => return None,
    };
    Some((kind, depth.parse().ok()?))
}

/// The steps of the liquids of a chunk, in their order.
fn steps(chunk: &Value) -> Vec<Step> {
    let cells = chunk["cells"].as_array().unwrap().iter();
    let flows = cells.filter(|cell| !cell[5].as_str().unwrap().starts_with("bubble"));
    flows
        .map(|cell| Step {
            pos: offset(&Value::Array(cell.as_array().unwrap()[..3].to_vec())),
            tick: cell[3].as_u64().unwrap(),
            before: seen(cell[4].as_str().unwrap()),
            after: seen(cell[5].as_str().unwrap()),
        })
        .collect()
}

fn delay(kind: LiquidKind) -> u64 {
    match kind {
        LiquidKind::Water => 5,
        LiquidKind::Lava => 30,
    }
}

/// Whether another cell of the table brought `step` about: the same liquid beside or over
/// it a delay before, or, where lava went, water that had come there.
fn has_cause(step: &Step, all: &[Step]) -> bool {
    all.iter().any(|other| {
        let way = step.pos - other.pos;
        let beside = way.y == 0 && way.abs().element_sum() == 1;
        if !beside && way != IVec3::NEG_Y {
            return false;
        }
        match (step.after, other.after) {
            (Some((kind, _)), Some((source, _))) => {
                kind == source && other.tick + delay(kind) == step.tick
            }
            (None, Some((LiquidKind::Water, _))) => other.tick <= step.tick,
            _ => false,
        }
    })
}

fn state_of(seen: Seen) -> u32 {
    match seen {
        Some((LiquidKind::Water, depth)) => {
            state("water", &serde_json::json!({ "liquid_depth": depth }))
        }
        Some((LiquidKind::Lava, depth)) => {
            state("lava", &serde_json::json!({ "liquid_depth": depth }))
        }
        None => *blocks::STONE,
    }
}

#[test]
fn flows_the_generator_left_go_on_like_bds() {
    let table = table();
    let (mut asked, mut wrong) = (0, Vec::new());
    for chunk in table["chunks"].as_array().unwrap() {
        let steps = steps(chunk);
        if steps.is_empty() {
            continue;
        }
        let mut grid = Grid::new(None);
        let states = super::super::LiquidStates::resolve(registry()).unwrap();
        let mut liquids = Liquids::seeded(3, states);
        let mut first: HashMap<IVec3, u32> = HashMap::new();
        for step in &steps {
            let before = match step.before {
                None => *blocks::AIR,
                before => state_of(before),
            };
            first.entry(step.pos).or_insert(before);
        }
        for pos in first.keys() {
            for way in [IVec3::X, IVec3::Y, IVec3::Z] {
                for beside in [*pos + way, *pos - way] {
                    if !first.contains_key(&beside) {
                        grid.set(beside, *blocks::STONE);
                    }
                }
            }
        }
        for (pos, before) in &first {
            grid.set(*pos, *before);
        }
        let mut given: BTreeMap<u64, Vec<&Step>> = BTreeMap::new();
        let mut expected: BTreeMap<u64, Vec<&Step>> = BTreeMap::new();
        for step in &steps {
            let list = if has_cause(step, &steps) {
                &mut expected
            } else {
                &mut given
            };
            list.entry(step.tick).or_default().push(step);
        }
        let last = steps.iter().map(|step| step.tick).max().unwrap();
        for tick in 0..=last {
            for step in given.remove(&tick).unwrap_or_default() {
                grid.set(step.pos, state_of(step.after));
                liquids.placed(&mut grid, step.pos);
                changed(&mut liquids, &mut grid, step.pos);
            }
            for step in expected.remove(&tick).unwrap_or_default() {
                let here = grid.block_at(step.pos).unwrap();
                let here = registry().liquid_state(here).map(|it| (it.kind, it.depth));
                asked += 1;
                if here != step.after {
                    wrong.push(format!(
                        "{} {} at {tick}: BDS {:?}, ours {here:?}",
                        chunk["chunk"], step.pos, step.after
                    ));
                }
            }
            liquids.step(&mut grid);
        }
    }
    let _ = std::io::Write::write_fmt(
        &mut std::io::stderr(),
        format_args!(
            "liquids_settling: {} of {asked} steps differ\n",
            wrong.len()
        ),
    );
    assert!(asked > 200, "{asked}");
    // Ways out of the table's cells, and which of two chunks came first, are not in it.
    assert!(
        wrong.len() * 10 <= asked,
        "{} of {asked} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The table's bubble columns go up a block a tick, as `bubbles::check` has them.
#[test]
fn recorded_columns_rise_a_block_a_tick() {
    let table = table();
    let mut columns: BTreeMap<(i64, i64), Vec<(i64, i64)>> = BTreeMap::new();
    for chunk in table["chunks"].as_array().unwrap() {
        for cell in chunk["cells"].as_array().unwrap() {
            if cell[5].as_str().unwrap().starts_with("bubble") {
                let [x, y, z, tick] = [0, 1, 2, 3].map(|i| cell[i].as_i64().unwrap());
                columns.entry((x, z)).or_default().push((y, tick));
            }
        }
    }
    assert!(columns.len() > 5);
    for (at, mut cells) in columns {
        cells.sort_unstable();
        for pair in cells.windows(2) {
            let [(low, before), (high, after)] = pair else {
                unreachable!("a window of two");
            };
            assert_eq!(high - low, after - before, "{at:?}");
        }
    }
}
