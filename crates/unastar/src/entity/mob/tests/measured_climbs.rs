//! Every mob on ladders and vines and in scaffolding, cobweb and powder snow,
//! tick by tick against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/climbs.json`, made by
//! `tools/bds-sweep/backlog_tables.py climbs`).

use std::collections::BTreeMap;

use glam::{DVec3, IVec3};
use serde::Deserialize;
use serde_json::Value;

use super::facets::{Arena, SURFACE, block, floor};
use super::raiders::freeze;
use crate::entity::components::{GameMode, Position, Velocity};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::TeleportConfig;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::rules::Difficulty;

/// `<mob>: <way>` of every difference that waits for its lane, told in
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // One with a mind rises.
    "allay: a fall past ladders",
];

/// Mobs that move alike, and their feet over the floor each tick.
#[derive(Deserialize)]
struct Group {
    mobs: Vec<String>,
    /// Up to where it is `gone`.
    y: Vec<Value>,
}

fn state(name: &str, property: &str, value: i32) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
    entry
        .with_state_value(entry.default_state_id, property, StateValue::Int(value))
        .unwrap()
}

fn fill(a: &mut Arena, low: IVec3, high: IVec3, state: u32) {
    for x in low.x..=high.x {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                a.set_state(IVec3::new(x, 64 + y, z), state);
            }
        }
    }
}

/// The scene of `way` with its cell's corner at x 0, z 0.
fn build(a: &mut Arena, way: &str) {
    let wide = |high| (IVec3::new(-2, 0, -2), IVec3::new(2, high, 2));
    let (stone, plant) = match way {
        "a wall" => (true, None),
        "ladders" | "a fall past ladders" => {
            (true, Some(state("minecraft:ladder", "facing_direction", 4)))
        }
        "vines" => (
            true,
            Some(state("minecraft:vine", "vine_direction_bits", 8)),
        ),
        _ => (false, None),
    };
    if stone {
        let wall = block("minecraft:stone");
        fill(a, IVec3::new(1, 0, -2), IVec3::new(1, 9, 2), wall);
    }
    if let Some(plant) = plant {
        fill(a, IVec3::new(0, 0, -2), IVec3::new(0, 9, 2), plant);
    }
    let (name, high) = match way {
        "scaffolding" => ("minecraft:scaffolding", 5),
        "cobweb" => ("minecraft:web", 3),
        "powder snow" | "powder snow from high" => ("minecraft:powder_snow", 1),
        _ => return,
    };
    let (low, high) = wide(high);
    fill(a, low, high, block(name));
}

#[test]
fn every_mob_climbs_and_sinks_as_on_bds() {
    let table: BTreeMap<String, Vec<Group>> = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/climbs.json"
    )))
    .expect("the table reads");
    let mut found = Vec::new();
    for (way, groups) in &table {
        let pushed = ["a wall", "ladders", "vines"].contains(&way.as_str());
        for group in groups {
            let mut y: Vec<f64> = group.y.iter().map_while(Value::as_f64).collect();
            // The record begins in the third tick of a fall from 8 blocks up.
            if way == "a fall past ladders" && y[0] == 7.766 {
                y.splice(0..0, [8.0, 7.922]);
            }
            for kind in &group.mobs {
                let mut a = floor(801, Difficulty::Normal, GameMode::Creative);
                build(&mut a, way);
                let feet = DVec3::new(0.45, SURFACE + y[0], 0.5);
                let mob = a.like_bds(&format!("minecraft:{kind}"), feet);
                a.world()
                    .entity_mut(mob)
                    .remove::<(MobBrain, TeleportConfig)>();
                freeze(&mut a, mob);
                // Its birth moves nothing.
                a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
                a.world().get_mut::<Position>(mob).unwrap().0 = feet;
                let mut ours = vec![y[0]];
                for tick in 1..y.len() {
                    if pushed && tick <= 40 {
                        a.world().get_mut::<Velocity>(mob).unwrap().0.x += 0.1;
                    }
                    a.ticks(1);
                    let Some(at) = a.world().get::<Position>(mob) else {
                        break;
                    };
                    ours.push(at.0.y - SURFACE);
                }
                // BDS's own first tick may be one later or earlier than ours.
                let fits = |late: usize, early: usize| {
                    let (ours, bds) = (&ours[early.min(ours.len())..], &y[late..]);
                    ours.len().min(bds.len()) + 2 >= y.len()
                        && ours.iter().zip(bds).all(|(a, b)| (a - b).abs() < 6e-3)
                };
                if !(fits(0, 0) || fits(1, 0) || fits(0, 1)) {
                    let apart = ours
                        .iter()
                        .zip(&y)
                        .position(|(a, b)| (a - b).abs() >= 6e-3)
                        .unwrap_or(ours.len().min(y.len()) - 1);
                    let to = (apart + 4).min(ours.len()).min(y.len());
                    found.push(format!(
                        "{kind}: {way}: from tick {apart} {:.3?}, BDS {:?}",
                        &ours[apart.min(to)..to],
                        &y[apart.min(to)..to]
                    ));
                }
            }
        }
    }
    let new: Vec<_> = found
        .iter()
        .filter(|line| !OPEN.iter().any(|open| line.starts_with(open)))
        .collect();
    let mended: Vec<_> = OPEN
        .iter()
        .filter(|open| !found.iter().any(|line| line.starts_with(**open)))
        .collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
    assert!(mended.is_empty(), "no longer differ: {mended:#?}");
}

/// A hunter takes stairs to a villager five blocks up and never a ladder or
/// vines, though it can climb them (`technical/upstairs.json`): both runs of
/// BDS, a minute each.
#[test]
fn hunters_find_stairs_and_no_ladders_as_on_bds() {
    let table: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/technical/upstairs.json"
    )))
    .expect("the table reads");
    let stone = block("minecraft:stone");
    // The others of the table come up in one run and not in the other, or on walls.
    for kind in ["zombie", "husk", "zombie_villager_v2", "vindicator"] {
        for way in ["a ladder", "vines", "stairs"] {
            let bds = &table["cases"][format!("{kind}, {way}")]["rows"];
            let top = bds
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| row[1] == "top")
                .and_then(|row| row[2].as_f64())
                .expect("both runs agree");
            let mut a = floor(802, Difficulty::Normal, GameMode::Creative);
            fill(&mut a, IVec3::new(2, 0, -2), IVec3::new(6, 4, 2), stone);
            match way {
                "stairs" => {
                    for i in 0..4 {
                        let (low, high) = (IVec3::new(1 - i, 0, -2), IVec3::new(1 - i, 3 - i, 2));
                        fill(&mut a, low, high, stone);
                    }
                }
                _ => {
                    let plant = if way == "vines" {
                        state("minecraft:vine", "vine_direction_bits", 8)
                    } else {
                        state("minecraft:ladder", "facing_direction", 4)
                    };
                    fill(&mut a, IVec3::new(1, 0, -2), IVec3::new(1, 4, 2), plant);
                }
            }
            let prey = a.like_bds("minecraft:villager_v2", DVec3::new(2.5, SURFACE + 5.0, 0.5));
            a.world().entity_mut(prey).remove::<MobBrain>();
            let mob = a.like_bds(&format!("minecraft:{kind}"), DVec3::new(-3.5, SURFACE, 0.5));
            let mut highest = 0.0f64;
            for _ in 0..400 {
                a.ticks(1);
                highest = highest.max(a.feet(mob).y - SURFACE);
            }
            assert_eq!(
                highest >= 5.0,
                top >= 5.0,
                "{kind} by {way}: {highest}, BDS {top}"
            );
        }
    }
}
