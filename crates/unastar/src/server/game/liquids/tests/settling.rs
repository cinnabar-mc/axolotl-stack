//! What the liquids of new terrain do in their first ticks, beside what BDS 1.26.51 did
//! with the 18 of 128 chunks that changed (`liquids_settling.json`, two worlds).
//!
//! The table has the cells that changed, each with the tick of its first change and its
//! state after 200, and not the rock around them. So the rest is stone here. What came
//! from a cell the table does not have (the first ticks, a flow from the next chunk) is
//! put in as it was recorded, at the end of a run from a source elsewhere, and the engine
//! has to do all the others by itself.

use std::collections::{BTreeMap, HashMap, HashSet};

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
    let (name, depth) = match seen {
        Some((LiquidKind::Water, depth)) => ("water", depth),
        Some((LiquidKind::Lava, depth)) => ("lava", depth),
        None => return *blocks::STONE,
    };
    state(name, &serde_json::json!({ "liquid_depth": depth }))
}

fn seen_at(grid: &Grid, pos: IVec3) -> Seen {
    let liquid = registry().liquid_state(grid.block_at(pos).unwrap())?;
    Some((liquid.kind, liquid.depth))
}

const AROUND: [IVec3; 4] = [IVec3::NEG_X, IVec3::X, IVec3::NEG_Z, IVec3::Z];

/// Lay a run from a source through the rock that keeps the liquid at `pos` as it is, or it
/// would dry up. It touches no cell of the table but that one.
fn feed(grid: &mut Grid, table: &HashSet<IVec3>, pos: IVec3) {
    let Some((kind, depth)) = seen_at(grid, pos) else {
        return;
    };
    let step = match kind {
        LiquidKind::Water => 1,
        LiquidKind::Lava => 2,
    };
    let (start, depth) = if depth < 8 {
        let fed = AROUND.iter().any(|&way| {
            let beside = pos + way;
            let as_deep = |(other, deep): (LiquidKind, u8)| {
                let level = if deep < 8 { deep } else { 0 };
                other == kind && level + step == depth
            };
            table.contains(&beside) && seen_at(grid, beside).is_some_and(as_deep)
        });
        if fed {
            return;
        }
        (pos, depth)
    } else {
        let above = pos + IVec3::Y;
        if table.contains(&above) {
            return;
        }
        grid.set(above, state_of(Some((kind, depth - 8))));
        (above, depth - 8)
    };
    let cells = i32::from(depth.div_ceil(step));
    for way in AROUND {
        let run: Vec<IVec3> = (1..=cells).map(|i| start + way * i).collect();
        let clear = run.iter().all(|&cell| {
            let ways = AROUND.into_iter().chain([IVec3::Y, IVec3::NEG_Y]);
            let alone = |beside: IVec3| {
                beside == start
                    || run.contains(&beside)
                    || !table.contains(&beside) && seen_at(grid, beside).is_none()
            };
            let free = !table.contains(&cell) && seen_at(grid, cell).is_none();
            free && ways.into_iter().all(|side| alone(cell + side))
        });
        if clear {
            for (cell, i) in run.into_iter().zip(1..) {
                grid.set(cell, state_of(Some((kind, depth.saturating_sub(step * i)))));
            }
            return;
        }
    }
}

/// How many steps of `chunk` the engine had to take by itself, and those it took otherwise.
fn replayed(chunk: &Value) -> (usize, Vec<String>) {
    let steps = steps(chunk);
    let table: HashSet<IVec3> = steps.iter().map(|step| step.pos).collect();
    let mut grid = Grid::new(None);
    grid.rock = true;
    for step in &steps {
        let before = step.before.map_or(*blocks::AIR, |it| state_of(Some(it)));
        grid.set(step.pos, before);
    }
    let states = super::super::LiquidStates::resolve(registry()).unwrap();
    let mut liquids = Liquids::seeded(3, states);
    let (by_itself, given): (Vec<&Step>, Vec<&Step>) =
        steps.iter().partition(|step| has_cause(step, &steps));
    let mut last: HashMap<IVec3, Seen> = table
        .iter()
        .map(|&pos| (pos, seen_at(&grid, pos)))
        .collect();
    let mut first_change: HashMap<IVec3, u64> = HashMap::new();
    for tick in 0..=200 {
        let now: Vec<&&Step> = given.iter().filter(|step| step.tick == tick).collect();
        for step in &now {
            grid.set(step.pos, state_of(step.after));
        }
        for step in &now {
            feed(&mut grid, &table, step.pos);
        }
        for step in &now {
            liquids.placed(&mut grid, step.pos);
            changed(&mut liquids, &mut grid, step.pos);
        }
        for (&pos, before) in &mut last {
            let here = seen_at(&grid, pos);
            if here != *before {
                first_change.entry(pos).or_insert(tick);
                *before = here;
            }
        }
        liquids.step(&mut grid);
    }
    let wrong = by_itself.iter().filter_map(|step| {
        let ours = (first_change.get(&step.pos).copied(), last[&step.pos]);
        (ours != (Some(step.tick), step.after)).then(|| {
            format!(
                "{} {}: BDS {} {:?}, ours {ours:?}",
                chunk["chunk"], step.pos, step.tick, step.after
            )
        })
    });
    (by_itself.len(), wrong.collect())
}

#[test]
fn flows_the_generator_left_go_on_like_bds() {
    let table = table();
    let (mut sure, mut unsure) = ((0, Vec::new()), (0, Vec::new()));
    for chunk in table["chunks"].as_array().unwrap() {
        let (steps, wrong) = replayed(chunk);
        // Cells that changed in one of the two worlds alone are only counted.
        let alike = chunk["other"] == serde_json::json!([0, 0]);
        let sum = if alike { &mut sure } else { &mut unsure };
        sum.0 += steps;
        sum.1.extend(wrong);
    }
    let _ = std::io::Write::write_fmt(
        &mut std::io::stderr(),
        format_args!(
            "liquids_settling: {} of {} steps differ, and {} of {} where the worlds did\n",
            sure.1.len(),
            sure.0,
            unsure.1.len(),
            unsure.0
        ),
    );
    assert!(sure.0 >= 48, "{}", sure.0);
    assert!(sure.1.is_empty(), "{}", sure.1.join("\n"));
    // Where cells are missing in the table, ours go round them.
    assert!(
        unsure.1.len() * 5 <= unsure.0 * 2,
        "{} of {}:\n{}",
        unsure.1.len(),
        unsure.0,
        unsure.1.join("\n")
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
