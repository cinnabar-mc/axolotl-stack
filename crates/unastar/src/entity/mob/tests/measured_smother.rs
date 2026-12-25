//! When a mob inside a block or under water is hurt first, tick by tick against BDS
//! 1.26.51 (`unastar-data/data/measured/mobs/smother.json`, made by
//! `tools/bds-sweep/backlog_tables.py smother`): mobs made at twelve ticks in a row,
//! blocks that come at twelve ticks, blocks that go and come back.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::facets::{Arena, SURFACE, block, floor};
use crate::entity::components::{GameMode, Health};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::state::LastHurt;
use crate::world::rules::Difficulty;

fn fill(a: &mut Arena, name: &str) {
    let state = block(&format!("minecraft:{name}"));
    for x in -1..=1 {
        for z in -1..=1 {
            for y in 64..=68 {
                a.set_state(IVec3::new(x, y, z), state);
            }
        }
    }
}

/// What the scene `name` does: the tick the mob is made in, what is there then, and
/// what comes in which tick.
fn scene(name: &str) -> (u32, &'static str, Vec<(u32, &'static str)>) {
    let last = |name: &str| name.rsplit(' ').next().unwrap().parse::<u32>().unwrap();
    if let Some((made, stone)) = name.split_once(", stone at ") {
        return (last(made), "air", vec![(last(stone), "stone")]);
    }
    if let Some(ticks) = name.strip_prefix("away for ") {
        let back = 60 + ticks.parse::<u32>().unwrap();
        return (2, "stone", vec![(60, "air"), (back, "stone")]);
    }
    let at = last(name);
    match name.rsplit_once(' ').unwrap().0 {
        "made" => (at, "stone", vec![]),
        "stone at" => (2, "air", vec![(at, "stone")]),
        "water, made" => (at, "water", vec![]),
        "water at" => (2, "air", vec![(at, "water")]),
        other => panic!("a new scene: {other}"),
    }
}

#[test]
fn mobs_are_smothered_and_drown_in_the_ticks_they_do_on_bds() {
    let table: BTreeMap<String, Vec<u32>> = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/smother.json"
    )))
    .expect("the table reads");
    assert!(table.len() > 100);
    let mut found = Vec::new();
    for (name, bds) in &table {
        assert!(bds.len() > 2, "{name}: {bds:?}");
        let (kind, name) = name.split_once(": ").unwrap();
        let (made, there, comes) = scene(name);
        let mut a = floor(1_401, Difficulty::Normal, GameMode::Creative);
        let glass = block("minecraft:glass");
        for x in -2i32..=2 {
            for z in -2i32..=2 {
                for y in 64..=69 {
                    if x.abs().max(z.abs()) == 2 || y == 69 {
                        a.set_state(IVec3::new(x, y, z), glass);
                    }
                }
            }
        }
        fill(&mut a, there);
        let mob = a.adult(&format!("minecraft:{kind}"), DVec3::new(0.5, SURFACE, 0.5));
        a.world().entity_mut(mob).remove::<MobBrain>();
        // The tick it is made in.
        a.ticks(1);
        let mut ours = Vec::new();
        for tick in made + 1..=*bds.last().unwrap() + 5 {
            for (_, what) in comes.iter().filter(|(at, _)| *at == tick - 1) {
                fill(&mut a, what);
            }
            let world = a.world();
            world.entity_mut(mob).remove::<LastHurt>();
            let mut health = world.get_mut::<Health>(mob).unwrap();
            health.current = health.max;
            a.ticks(1);
            let hurt: Option<&LastHurt> = a.world().get(mob);
            if hurt.is_some() {
                ours.push(tick);
            }
        }
        if ours != *bds {
            found.push(format!("{kind}: {name}: {ours:?}, BDS {bds:?}"));
        }
    }
    assert!(found.is_empty(), "differ from BDS: {found:#?}");
}
