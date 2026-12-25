//! Where every mob's head points, with a creative player four blocks off and
//! with a spectator there, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/looks.json`, made by
//! `tools/bds-sweep/backlog_tables.py looks`).
//!
//! It is chance, so means are compared, as in [`super::measured_strolls`]:
//! [`FAR`] standard errors apart fails, which a right rule does in fewer than one
//! of 1,000 seeds with the some 350 comparisons here. A mob that looks at the
//! player half as long, or turns about half as often, is found for most mobs; one
//! that never does, or does without the goal, for all.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;

use super::facets::{SURFACE, arena, block};
use crate::entity::components::{GameMode, Position, Rotation};
use crate::entity::mob::components::TeleportConfig;
use crate::world::rules::Difficulty;

/// `<mob>: <what>` of every difference that waits for its lane, told in
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // They fly and flop about where ours rest.
    "bee: turns",
    "dolphin: turns",
    "dolphin: aside",
    // It rests longer; a trader looks aside of its wares.
    "parrot: turns",
    "wandering_trader: aside",
];

/// Eight mobs each.
const ARENAS: u64 = 3;
const TICKS: usize = 600;
/// BDS tells a head every four or five ticks.
const SAMPLE: usize = 4;
const FAR: f64 = 5.5;
/// The player's cell in the middle of eight others.
const MIDDLE: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const RING: [(i32, i32); 8] = [
    (-4, -4),
    (0, -4),
    (4, -4),
    (-4, 0),
    (4, 0),
    (-4, 4),
    (0, 4),
    (4, 4),
];

type Spread = (f64, f64, f64);

#[derive(Deserialize)]
struct Phase {
    #[serde(rename = "share at it")]
    share: Spread,
    #[serde(rename = "turns to it")]
    turns: Spread,
    #[serde(rename = "looks aside")]
    aside: Spread,
}

/// What one head did, told apart as the reader of BDS's packets does.
#[derive(Default)]
struct Diary {
    /// Place, body and head, the last two as bytes on the wire.
    was: Option<(DVec3, i8, i8)>,
    at: bool,
    last: usize,
    ticks_at: usize,
    turns: u32,
    aside: u32,
}

fn byte(degrees: f32) -> i8 {
    (degrees * 256.0 / 360.0).round() as i32 as i8
}

impl Diary {
    fn note(&mut self, tick: usize, place: DVec3, facing: &Rotation) {
        if self.at {
            self.ticks_at += SAMPLE;
        }
        let now = (place, byte(facing.yaw), byte(facing.head_yaw));
        let Some(was) = self.was.replace(now) else {
            return;
        };
        let moved = (was.0 - place).with_y(0.0).length() > 1e-3 || was.1 != now.1;
        if !moved && was.2 == now.2 {
            return;
        }
        let way = MIDDLE - place;
        let there = (-way.x).atan2(way.z).to_degrees();
        let head = f64::from(now.2) * 360.0 / 256.0;
        let off = ((head - there + 540.0).rem_euclid(360.0) - 180.0).abs();
        let at = off < 5.0;
        if at && !self.at {
            self.turns += 1;
        }
        if !at && !moved && tick - self.last > 10 {
            self.aside += 1;
        }
        (self.at, self.last) = (at, tick);
    }
}

/// The diaries of 24 of `kind` for the player in `mode`.
fn diaries(kind: &str, mode: GameMode) -> Vec<Diary> {
    let glass = block("minecraft:glass");
    let mut all = Vec::new();
    for seed in 0..ARENAS {
        let mut a = arena(
            901 + seed,
            Difficulty::Normal,
            GameMode::Creative,
            |pos: IVec3| {
                let cell = |at: i32| (at + 6).rem_euclid(4) != 0 || at.abs() > 6;
                let inside = pos.x.abs().max(pos.z.abs()) <= 6;
                let open = cell(pos.x) && cell(pos.z) && pos.y < 68;
                (inside && (64..=68).contains(&pos.y) && !open).then_some(glass)
            },
        );
        a.move_player(MIDDLE);
        let player = a.player;
        a.world().entity_mut(player).insert(mode);
        let mobs: Vec<Entity> = RING
            .iter()
            .map(|(x, z)| {
                let feet = MIDDLE + DVec3::new(f64::from(*x), 0.0, f64::from(*z));
                let mob = a.like_bds(&format!("minecraft:{kind}"), feet);
                a.world().entity_mut(mob).remove::<TeleportConfig>();
                mob
            })
            .collect();
        a.ticks(20);
        let mut here: Vec<Diary> = mobs.iter().map(|_| Diary::default()).collect();
        for tick in (0..TICKS).step_by(SAMPLE) {
            a.ticks(SAMPLE as u64);
            let world = a.world();
            for (mob, diary) in mobs.iter().zip(&mut here) {
                if let (Some(place), Some(facing)) =
                    (world.get::<Position>(*mob), world.get::<Rotation>(*mob))
                {
                    diary.note(tick, place.0, facing);
                }
            }
        }
        all.extend(here);
    }
    all
}

fn spread(values: impl Iterator<Item = f64>) -> Spread {
    let values: Vec<f64> = values.collect();
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count.max(1.0);
    let square = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>();
    (mean, (square / (count - 1.0).max(1.0)).sqrt(), count)
}

/// `behavior.look_at_player` and `behavior.random_look_around`.
#[test]
fn every_mob_looks_where_it_looks_on_bds() {
    #[derive(Deserialize)]
    struct Table {
        mobs: BTreeMap<String, BTreeMap<String, Phase>>,
    }
    let table: Table = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/looks.json"
    )))
    .expect("the table reads");
    let mut found = Vec::new();
    for (kind, phases) in table.mobs {
        // On BDS the undead in the next pens scared the one and were shot at by the other.
        if ["armadillo", "snow_golem"].contains(&kind.as_str()) {
            continue;
        }
        for (phase, bds) in phases {
            let mode = if phase == "seen" {
                GameMode::Creative
            } else {
                GameMode::Spectator
            };
            let ours = diaries(&kind, mode);
            let share = ours.iter().map(|it| it.ticks_at as f64 / TICKS as f64);
            for (what, ours, bds, least) in [
                ("share", spread(share), bds.share, 0.05),
                (
                    "turns",
                    spread(ours.iter().map(|it| f64::from(it.turns))),
                    bds.turns,
                    0.7,
                ),
                (
                    "aside",
                    spread(ours.iter().map(|it| f64::from(it.aside))),
                    bds.aside,
                    0.7,
                ),
            ] {
                if bds.2 < 8.0 {
                    continue;
                }
                let error = (ours.1.powi(2) / ours.2 + bds.1.powi(2) / bds.2).sqrt();
                if (ours.0 - bds.0).abs() > FAR * error + least {
                    found.push(format!(
                        "{kind}: {what} {phase}: {:.2} ({:.2}), BDS {:.2} ({:.2}, {})",
                        ours.0, ours.1, bds.0, bds.1, bds.2
                    ));
                }
            }
        }
    }
    let new: Vec<_> = found
        .iter()
        .filter(|line| !OPEN.iter().any(|open| line.starts_with(open)))
        .collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
}
