//! A piston that pushes a mob or an item against a block, against BDS 1.26.51
//! (`unastar-data/data/measured/technical/piston_gap.json`, made by
//! `technical.py run piston_gap`): with one or two free cells before the head, in four
//! directions, with stone, slime or honey on the head.
//!
//! Compared is the place along the stroke in the tick it begins, in the next, and 16
//! ticks later, each to 0.03 blocks. How it falls and slides afterwards is the
//! physics', which other tests compare.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::Value;

use super::facets::{Arena, block, floor};
use crate::entity::components::{GameMode, Health, Position, Velocity};
use crate::entity::mob::ai::MobBrain;
use crate::entity::spawn_item_drop;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

/// The piston's cell.
const BASE: IVec3 = IVec3::new(8, 72, 8);
/// The ticks of the recording in which the head comes out, and one at rest.
const STROKE: [u64; 3] = [44, 45, 60];

struct Scene {
    way: IVec3,
    facing: i32,
    kinds: Vec<&'static str>,
    behind: &'static str,
    gap: i32,
    front: Option<&'static str>,
}

/// `east, cow and item, stone 1 behind, slime on the head`.
fn scene(name: &str) -> Scene {
    let parts: Vec<&str> = name.split(", ").collect();
    let (way, facing) = match parts[0] {
        "east" => (IVec3::X, 4),
        "north" => (IVec3::NEG_Z, 3),
        "up" => (IVec3::Y, 1),
        "down" => (IVec3::NEG_Y, 0),
        other => panic!("{other}"),
    };
    let kinds = match parts[1] {
        "cow" => vec!["cow"],
        "chicken" => vec!["chicken"],
        "villager" => vec!["villager_v2"],
        "item" => vec!["item"],
        "cow and item" => vec!["cow", "item"],
        other => panic!("{other}"),
    };
    let (behind, gap) = match parts[2] {
        "stone 1 behind" => ("minecraft:stone", 1),
        "stone 2 behind" => ("minecraft:stone", 2),
        "smooth_stone_slab 1 behind" => ("minecraft:smooth_stone_slab", 1),
        "oak_fence 1 behind" => ("minecraft:oak_fence", 1),
        "nothing 1 behind" => ("minecraft:air", 1),
        other => panic!("{other}"),
    };
    let front = parts.get(3).map(|part| match *part {
        "slime on the head" => "minecraft:slime",
        "honey_block on the head" => "minecraft:honey_block",
        "stone on the head" => "minecraft:stone",
        other => panic!("{other}"),
    });
    Scene {
        way,
        facing,
        kinds,
        behind,
        gap,
        front,
    }
}

/// The recorded place of the actor `name` along `axis` in or before `tick`.
fn recorded(rows: &[Value], name: &str, axis: usize, tick: u64) -> Option<f64> {
    rows.iter()
        .filter(|row| row[1] == *name && row[0].as_u64().unwrap() <= tick)
        .filter_map(|row| row[2][axis].as_f64())
        .next_back()
}

fn build(a: &mut Arena, scene: &Scene) -> Vec<Entity> {
    let Scene { way, gap, .. } = *scene;
    let first = if scene.front.is_some() { 2 } else { 1 };
    let air = block("minecraft:air");
    for x in -5..=5 {
        for y in -5..=5 {
            for z in -5..=5 {
                a.set_state(BASE + IVec3::new(x, y, z), air);
            }
        }
    }
    // The shaft, one block round the row and one higher for a row that lies.
    let ends = [way * -2, way * (first + gap + 2)];
    let side = IVec3::ONE - way.abs();
    let mut high = ends[0].max(ends[1]) + side;
    if way.y == 0 {
        high.y += 1;
    }
    let low = ends[0].min(ends[1]) - side;
    let wall = block("minecraft:obsidian");
    for x in low.x..=high.x {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                a.set_state(BASE + IVec3::new(x, y, z), wall);
            }
        }
    }
    for n in 1..first + gap {
        a.set_state(BASE + way * n, air);
        if way.y == 0 {
            a.set_state(BASE + way * n + IVec3::Y, air);
        }
    }
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:piston")
        .unwrap();
    let piston = entry
        .with_state_value(
            entry.default_state_id,
            "facing_direction",
            StateValue::Int(scene.facing),
        )
        .unwrap();
    set_block(a.world(), BASE, piston, false);
    if let Some(front) = scene.front {
        a.set_state(BASE + way, block(front));
    }
    a.set_state(BASE + way * (first + gap), block(scene.behind));
    let cell = if way == IVec3::NEG_Y {
        way * (first + gap - 1)
    } else {
        way * first
    };
    let feet = (BASE + cell).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    scene
        .kinds
        .iter()
        .map(|kind| {
            if *kind == "item" {
                let world = a.world();
                let stack = world_stack(world, "minecraft:stone", 1).unwrap();
                let item = spawn_item_drop(world, feet, stack, None).unwrap();
                world.get_mut::<Velocity>(item).unwrap().0 = DVec3::ZERO;
                return item;
            }
            let mob = a.adult(&format!("minecraft:{kind}"), feet);
            a.world().entity_mut(mob).remove::<MobBrain>();
            mob
        })
        .collect()
}

#[test]
fn a_piston_pushes_against_a_block_as_on_bds() {
    let table: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/technical/piston_gap.json"
    )))
    .expect("the table reads");
    let (mut found, mut compared) = (Vec::new(), 0);
    for (name, case) in table["cases"].as_object().unwrap() {
        let scene = scene(name);
        let axis = [scene.way.x, scene.way.y, scene.way.z]
            .iter()
            .position(|part| *part != 0)
            .unwrap();
        let rows = case["rows"].as_array().unwrap();
        let mut a = floor(1_501, Difficulty::Normal, GameMode::Creative);
        let actors = build(&mut a, &scene);
        // Until it lies still; nobody smothers meanwhile.
        for _ in 0..10 {
            heal(&mut a, &actors);
            a.ticks(1);
        }
        let power = BASE - scene.way;
        set_block(a.world(), power, block("minecraft:redstone_block"), false);
        // In the 24 ticks from the power on.
        let mut ours: Vec<Vec<f64>> = vec![Vec::new(); actors.len()];
        for _ in 0..24 {
            heal(&mut a, &actors);
            for (n, actor) in actors.iter().enumerate() {
                let at = a.world().get::<Position>(*actor).expect("it lives");
                ours[n].push(at.0[axis] - f64::from(BASE[axis]));
            }
            a.ticks(1);
        }
        for (n, kind) in scene.kinds.iter().enumerate() {
            let who = format!("{kind} {n}");
            let Some(bds) = STROKE
                .iter()
                .map(|tick| recorded(rows, &who, axis, *tick))
                .collect::<Option<Vec<f64>>>()
            else {
                found.push(format!("{name}: {kind} is not in the recording"));
                continue;
            };
            compared += 1;
            // Ours may begin its stroke a tick earlier or later than BDS.
            let same = (3..=6).any(|start| {
                [start, start + 1, start + 16]
                    .iter()
                    .zip(&bds)
                    .all(|(tick, bds)| (ours[n][*tick] - bds).abs() < 0.03)
            });
            if !same {
                found.push(format!(
                    "{name}: {kind} {:.3?} and then {:.3}, BDS {bds:?}",
                    &ours[n][3..9],
                    ours[n][21]
                ));
            }
        }
    }
    assert_eq!(compared, 76, "every actor of the recording");
    assert!(
        found.is_empty(),
        "{} differ from BDS: {found:#?}",
        found.len()
    );
}

fn heal(a: &mut Arena, actors: &[Entity]) {
    for actor in actors {
        if let Some(mut health) = a.world().get_mut::<Health>(*actor) {
            health.current = health.max;
        }
    }
}
