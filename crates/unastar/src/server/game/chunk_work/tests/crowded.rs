//! More work than a chunk does in a tick, in a live world, against BDS 1.26.51
//! (`technical/event_queue.json`; the queue alone: `chunk_work/queue/tests.rs`).

use std::collections::BTreeMap;

use serde_json::Value;

use super::*;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::blocks::set_block;

const FLOOR: i32 = 70;

fn recorded() -> Value {
    let path = format!(
        "{}/../unastar-data/data/measured/technical/event_queue.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    recorded["cases"].clone()
}

fn state(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(&format!("minecraft:{name}"))
        .unwrap()
}

/// The `n`-th place of a field (`tools/bds-sweep/technical/fields.js`).
fn spot(n: i32) -> IVec3 {
    IVec3::new(n % 8 * 2, FLOOR + n / 48 * 2, n / 8 % 6 * 2)
}

fn numbers(text: &str) -> Vec<i32> {
    text.split(' ')
        .flat_map(|run| {
            let (from, to) = run.split_once('-').unwrap_or((run, run));
            from.parse::<i32>().unwrap()..=to.parse().unwrap()
        })
        .collect()
}

/// Which corals of a field died in which tick.
fn died(scene: &Value) -> BTreeMap<u64, Vec<i32>> {
    let rows = scene["rows"].as_array().unwrap().iter();
    rows.filter(|row| row[1] == "died")
        .map(|row| {
            (
                row[0].as_u64().unwrap(),
                numbers(row[2][1].as_str().unwrap()),
            )
        })
        .collect()
}

/// Play a field of `count` corals set in tick 5, with what `meddle` does before each tick.
fn play(
    count: i32,
    ticks: u64,
    mut meddle: impl FnMut(&mut World, u64),
) -> BTreeMap<u64, Vec<i32>> {
    let mut h = Harness::new();
    let world = h.world();
    let coral = state("tube_coral_block");
    let mut alive: Vec<i32> = (0..count).collect();
    let mut died = BTreeMap::new();
    for tick in 0..ticks {
        if tick == 5 {
            for n in 0..count {
                set_block(world, spot(n), coral, false);
            }
        }
        meddle(world, tick);
        if tick > 5 {
            let (left, gone): (Vec<i32>, Vec<i32>) = alive
                .iter()
                .partition(|n| world.block_at(spot(**n)) == Some(coral));
            if !gone.is_empty() {
                died.insert(tick, gone);
            }
            alive = left;
        }
        tick_chunks(world);
    }
    died
}

#[test]
fn a_field_of_coral_dies_a_hundred_a_tick_in_the_order_of_bds() {
    let recorded = recorded();
    for count in [99, 100, 101, 250, 1000] {
        let ours = play(count, 62, |_, _| {});
        assert_eq!(ours, died(&recorded[format!("field {count}")]), "{count}");
    }
}

/// Corals replaced before their time take their places all the same, and sand told of
/// changes beside it takes one for each.
#[test]
fn blocks_that_are_gone_and_blocks_told_twice_take_places_as_on_bds() {
    let recorded = recorded();
    for gone in ["air", "stone"] {
        let state = state(gone);
        let ours = play(300, 56, |world, tick| {
            if tick == 30 {
                for n in 0..200 {
                    set_block(world, spot(n), state, false);
                }
            }
        });
        assert_eq!(ours, died(&recorded[format!("gone to {gone}")]), "{gone}");
    }
}

/// A block that waits its few ticks beside a field of a thousand has its turn when that is
/// worked off, and without the field in its time (the scenes `kind`).
#[test]
fn every_kind_of_block_waits_behind_the_others_as_on_bds() {
    let recorded = recorded();
    let at = IVec3::new(1, FLOOR, 13);
    let when = |scene: &Value, what: &str, since: u64| {
        let rows = scene["rows"].as_array().unwrap().iter();
        rows.filter(|row| row[1] == what)
            .find_map(|row| row[0].as_u64().filter(|tick| *tick > since))
            .unwrap()
    };
    // What is built, what sets it off in tick 48, and the block that shows it.
    type Set = &'static [([i32; 3], &'static str)];
    let scenes: [(&str, Set, Set, [i32; 3], &str); 4] = [
        ("sand", &[], &[([0, 3, 0], "sand")], [0, 3, 0], "here"),
        ("anvil", &[], &[([0, 3, 0], "anvil")], [0, 3, 0], "here"),
        (
            "powder",
            &[],
            &[([0, 3, 0], "white_concrete_powder")],
            [0, 3, 0],
            "here",
        ),
        (
            "scaffolding",
            &[
                ([0, 0, 0], "stone"),
                ([0, 1, 0], "scaffolding"),
                ([0, 2, 0], "scaffolding"),
                ([0, 3, 0], "scaffolding"),
            ],
            &[([0, 0, 0], "air")],
            [0, 1, 0],
            "y1",
        ),
    ];
    for (name, built, change, watched, label) in scenes {
        for (jam, count) in [("jam", 1000), ("alone", 0)] {
            let mut seen = None;
            let mut before = None;
            play(count, 70, |world, tick| {
                let sets = match tick {
                    0 => built,
                    48 => change,
                    _ => &[],
                };
                for (offset, block) in sets {
                    let pos = at + IVec3::from_array(*offset);
                    set_block(world, pos, state(block), false);
                }
                let now = world.block_at(at + IVec3::from_array(watched));
                if tick == 48 {
                    before = now;
                } else if tick > 48 && seen.is_none() && now != before {
                    seen = Some(tick);
                }
            });
            let bds = when(&recorded[format!("kind {name}, {jam}")], label, 48);
            assert_eq!(seen, Some(bds), "{name}, {jam}");
        }
    }
}

/// Lava that hears of a change every tick acts every tick, 30 ticks later; told once it
/// acts once in 30.
#[test]
fn lava_told_every_tick_flows_every_tick_as_on_bds() {
    let recorded = recorded();
    for every in [true, false] {
        let mut flowed = Vec::new();
        let at = |x: i32, y: i32, z: i32| IVec3::new(x, FLOOR + y, z);
        play(0, 140, |world, tick| {
            if tick == 0 {
                // With a floor, or it would flow down first.
                for x in 0..=3 {
                    for y in -1..=1 {
                        for z in 0..=2 {
                            set_block(world, at(x, y, z), state("glass"), false);
                        }
                    }
                }
                set_block(world, at(2, 0, 1), state("air"), false);
                super::super::super::blocks::write_block(world, at(1, 0, 1), state("lava"), false);
            }
            if tick == 5 || every && tick > 5 {
                let lid = if tick % 2 == 1 { "stone" } else { "glass" };
                set_block(world, at(1, 1, 1), state(lid), false);
            }
            if tick > 0 && world.block_at(at(2, 0, 1)) != Some(state("air")) {
                flowed.push(tick);
                set_block(world, at(2, 0, 1), state("air"), false);
            }
        });
        let scene = if every { "every tick" } else { "once" };
        let bds: Vec<u64> = (recorded[format!("lava told {scene}")]["rows"]
            .as_array()
            .unwrap())
        .iter()
        .map(|row| row[0].as_u64().unwrap())
        .collect();
        assert_eq!(flowed, bds, "{scene}");
    }
}
