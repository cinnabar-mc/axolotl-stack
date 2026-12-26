//! A piston that loses its head or its base, cell by cell as BDS 1.26.51 was recorded
//! (`unastar-data/data/measured/technical/piston_heads.json`): a piston that looks east
//! with a stone before it, power behind it, and something that breaks a part of it.

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::Value;

use super::Redstone;
use super::parts_tests::{broken_by_player, server};
use crate::command::{CommandSource, execute};
use crate::entity::components::{DroppedItem, GameMode, ItemEntityStack};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::capture_replay::Replay;
use crate::server::game::command_container_slots;
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::respawn_anchor::anchor_blast;

/// The piston's cell, some way from the player, who would pick up what falls.
const BASE: IVec3 = IVec3::new(2, -60, -3);
const PARTS: [&str; 3] = ["base", "head", "front"];

/// What happens to a cell and when.
struct Scene<'a> {
    piston: &'a str,
    acts: Vec<(i64, Act<'a>)>,
    /// When the power goes and when it comes again.
    power: [i64; 2],
}

#[derive(Clone, Copy)]
enum Act<'a> {
    Break { part: usize, how: &'a str },
    Put(&'a str),
}

impl<'a> Scene<'a> {
    /// The scene of the cell `name`; a player's blow falls at `dug`.
    fn read(name: &'a str, dug: i64) -> Self {
        let (piston, what) = name.split_once(", ").unwrap();
        let mut power = [50, 80];
        let gone = |at| {
            let how = "setblock air";
            (at, Act::Break { part: 1, how })
        };
        let acts = if let Some(put) = what.strip_prefix("the head gone by setblock air, then ") {
            vec![gone(30), (34, Act::Put(put.trim_end_matches(" there")))]
        } else if let Some(put) = what.strip_prefix("the head gone as it came out, then ") {
            vec![gone(14), (24, Act::Put(put))]
        } else {
            let (part, how) = what.split_once(" broken by ").unwrap();
            let part = part.strip_prefix("the ").unwrap();
            let part = PARTS.iter().position(|it| *it == part).unwrap();
            let (how, at) = match how.split_once(" ticks after the power ") {
                Some((how, turn)) => {
                    let (how, ticks) = how.rsplit_once(' ').unwrap();
                    let ticks: i64 = ticks.parse().unwrap();
                    if turn == "went" {
                        power[0] = 30;
                        (how, 30 + ticks)
                    } else {
                        (how, 10 + ticks)
                    }
                }
                None if how.starts_with("a player") => {
                    power = [70, 110];
                    (how, dug)
                }
                None => (how, 30),
            };
            vec![(at, Act::Break { part, how })]
        };
        Self {
            piston,
            acts,
            power,
        }
    }
}

fn run(h: &mut Replay, command: &str) {
    // Air over air is refused: nothing changes, as on BDS.
    execute(h.world(), CommandSource::server(), command);
}

fn set(h: &mut Replay, at: IVec3, block: &str) {
    run(h, &format!("/setblock {} {} {} {block}", at.x, at.y, at.z));
}

fn act(h: &mut Replay, act: Act<'_>) {
    let head = BASE + IVec3::X;
    match act {
        Act::Break { part, how } => {
            let at = BASE + IVec3::X * part as i32;
            match how {
                "setblock air" => set(h, at, "air"),
                "setblock air destroy" => set(h, at, "air destroy"),
                "an explosion" => {
                    let aside = if part == 0 { 0.2 } else { 0.8 };
                    let centre = at.as_dvec3() + DVec3::new(aside, 1.15, 0.5);
                    let blast = Blast {
                        centre,
                        damage_centre: centre,
                        power: 1.0,
                        causes_fire: false,
                        drop_chance: 1.0,
                        ..anchor_blast(at)
                    };
                    explode(h.world(), &blast);
                }
                _ => {
                    let mode = match how.strip_prefix("a player in ").unwrap() {
                        "creative" => GameMode::Creative,
                        _ => GameMode::Survival,
                    };
                    let player = h.player;
                    *h.world().get_mut::<GameMode>(player).unwrap() = mode;
                    broken_by_player(h, at);
                }
            }
        }
        Act::Put(what) => match what {
            "a torch" => set(h, head, r#"torch ["torch_facing_direction"="top"]"#),
            "a frame on the floor" => set(h, head, r#"frame ["facing_direction"=1]"#),
            "a stone" => set(h, head, "stone"),
            "water" => set(h, head, "water"),
            "a stone beside the base" => set(h, BASE + IVec3::Z, "stone"),
            "a stone beside the head" => set(h, head + IVec3::Z, "stone"),
            "a chest with emeralds" => {
                set(h, head, "chest");
                let [x, y, z] = head.to_array();
                run(
                    h,
                    &format!("/replaceitem block {x} {y} {z} slot.container 0 emerald 7"),
                );
            }
            _ => panic!("no such thing: {what}"),
        },
    }
}

fn name_at(h: &mut Replay, at: IVec3) -> String {
    let state = h.world().block_at(at).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    entry
        .string_id
        .trim_start_matches("minecraft:")
        .trim_start_matches("flowing_")
        .to_owned()
}

fn items(h: &mut Replay) -> Vec<(Entity, String)> {
    let world = h.world();
    let mut items = world.query_filtered::<(Entity, &ItemEntityStack), With<DroppedItem>>();
    let named = items.iter(world).map(|(entity, stack)| {
        let name = stack.0.item_id().trim_start_matches("minecraft:");
        (entity, format!("{name}*{}", stack.0.count))
    });
    named.collect()
}

/// What each part was from which tick on, and what fell when.
type Seen = [Vec<(i64, String)>; 4];

/// Play `scene` up to the tick `end`, the power coming in a tick of the circuit's as on
/// BDS: `even` says which.
fn play(h: &mut Replay, scene: &Scene<'_>, end: i64, even: bool) -> Seen {
    for x in -1..=4 {
        for z in 0..=1 {
            set(h, BASE + IVec3::new(x, 0, z), "air");
        }
    }
    for (item, _) in items(h) {
        h.world().despawn(item);
    }
    for _ in 0..4 {
        h.tick();
    }
    if h.world().resource::<Redstone>().ticks().is_multiple_of(2) != even {
        h.tick();
    }
    set(
        h,
        BASE,
        &format!(r#"{} ["facing_direction"=4]"#, scene.piston),
    );
    set(h, BASE + IVec3::X, "stone");
    let mut seen = Seen::default();
    let mut known = HashSet::new();
    let source = BASE - IVec3::X;
    for tick in 0..=end {
        if tick == 10 || tick == scene.power[1] {
            set(h, source, "redstone_block");
        } else if tick == scene.power[0] {
            set(h, source, "air");
        }
        for (at, what) in &scene.acts {
            if *at == tick {
                act(h, *what);
            }
        }
        for (part, seen) in seen[..3].iter_mut().enumerate() {
            let name = name_at(h, BASE + IVec3::X * part as i32);
            // How water runs on is not what this is about.
            let name = if part == 0 && name == "water" {
                "air".to_owned()
            } else {
                name
            };
            if seen.last().is_none_or(|(_, last)| *last != name) {
                seen.push((tick, name));
            }
        }
        for (item, name) in items(h) {
            if known.insert(item) {
                seen[3].push((tick, name));
            }
        }
        h.tick();
    }
    seen
}

/// A recorded cell in the form of [`play`].
fn recorded(cell: &Value) -> Seen {
    let list = |what: &str| -> Vec<(i64, String)> {
        let rows = cell[what].as_array().unwrap().iter();
        rows.map(|row| {
            (
                row[0].as_i64().unwrap(),
                row[1].as_str().unwrap().to_owned(),
            )
        })
        .filter(|(_, name)| what != "base" || name != "water")
        .collect()
    };
    ["base", "head", "front", "drops"].map(list)
}

/// BDS loses the block a sticky piston is pulling when its place is broken; ours lets it
/// fall. The tick it does so in.
fn lost_on_bds(name: &str) -> Option<i64> {
    let name = name.strip_prefix("sticky_piston, the head broken by setblock air")?;
    let name = name.strip_prefix(" destroy").unwrap_or(name);
    match name {
        " 4 ticks after the power went" => Some(34),
        " 5 ticks after the power went" => Some(35),
        _ => None,
    }
}

fn replay(kind: &str, part: &str) {
    let table: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/technical/piston_heads.json"
    )))
    .unwrap();
    let mut h = server();
    // Which ticks of ours are those in which BDS moved the piston at 14.
    let probe = format!("{kind}, no blow");
    let probe = Scene {
        piston: probe.split_once(',').unwrap().0,
        acts: Vec::new(),
        power: [50, 80],
    };
    let even = [false, true]
        .into_iter()
        .find(|even| play(&mut h, &probe, 16, *even)[1][1].0 == 14)
        .expect("the head comes out four ticks after the power");
    let prefix = format!("{kind}, the {part} ");
    let mut wrong = Vec::new();
    let mut played = 0;
    for (name, cell) in table["pistons"].as_object().unwrap() {
        if !name.starts_with(&prefix) {
            continue;
        }
        played += 1;
        let sessions: Vec<Seen> = match cell.as_array() {
            Some(sessions) => sessions.iter().map(recorded).collect(),
            None => vec![recorded(cell)],
        };
        let dug = sessions[0][usize::from(part == "head")].last().unwrap().0;
        let last = sessions[0].iter().flatten().map(|(tick, _)| *tick).max();
        let scene = Scene::read(name, dug);
        let mut ours = play(&mut h, &scene, last.unwrap() + 6, even);
        if let Some(tick) = lost_on_bds(name) {
            let fallen = (tick, "cobblestone*1".to_owned());
            assert!(!sessions[0][3].contains(&fallen), "{name}: BDS loses it");
            let at = ours[3].iter().position(|it| *it == fallen);
            match at {
                Some(at) => drop(ours[3].remove(at)),
                None => wrong.push(format!("{name}: the pulled stone is lost")),
            }
        }
        if !sessions.contains(&ours) {
            wrong.push(format!("{name}:\n  ours {ours:?}\n  BDS  {sessions:?}"));
        }
        if name.contains("a chest") {
            let slots = command_container_slots(h.world(), BASE + IVec3::X).unwrap();
            let held: i32 = slots.iter().map(|slot| i32::from(slot.count)).sum();
            assert_eq!(held, 7, "{name}: the chest keeps its emeralds");
        }
    }
    assert_eq!(played, if part == "head" { 45 } else { 33 }, "cells");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_piston_that_loses_its_head_does_as_on_bds() {
    replay("piston", "head");
}

#[test]
fn a_piston_that_loses_its_base_does_as_on_bds() {
    replay("piston", "base");
}

#[test]
fn a_sticky_piston_that_loses_its_head_does_as_on_bds() {
    replay("sticky_piston", "head");
}

#[test]
fn a_sticky_piston_that_loses_its_base_does_as_on_bds() {
    replay("sticky_piston", "base");
}

/// The circuit hears of a block that a player broke, as of any other change.
#[test]
fn an_observer_sees_a_player_break_a_block() {
    let mut h = server();
    let block = BASE + IVec3::X;
    set(&mut h, block, "stone");
    let east = r#"observer ["minecraft:facing_direction"="east"]"#;
    set(&mut h, BASE, east);
    for _ in 0..12 {
        h.tick();
    }
    let lit = |h: &mut Replay| {
        let state = h.world().block_at(BASE).unwrap();
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        entry.state_value(state, "powered_bit") == Some(crate::registry::block::StateValue::Byte(1))
    };
    assert!(!lit(&mut h));
    broken_by_player(&mut h, block);
    assert_eq!(name_at(&mut h, block), "air");
    let pulse = (0..8).any(|_| {
        h.tick();
        lit(&mut h)
    });
    assert!(pulse, "the observer saw it");
}
