//! How every mob strolls when it is alone, against BDS
//! 1.26.51 (`unastar-data/data/measured/mobs/strolls.json`, made by
//! `tools/bds-sweep/backlog_tables.py strolls`).
//!
//! All of it is chance, so distributions are compared: [`PENS`] pens of ours
//! with the 16 of BDS, by the difference of their means over its standard
//! error. [`FAR`] errors apart fails. With the some 250 comparisons here a
//! right rule stays under that in more than 999 of 1,000 seeds, and the seed is
//! fixed; a stroll that comes half as often or half as far is 5 to 15 apart.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;

use super::facets::{Arena, SURFACE, arena_of, block};
use crate::entity::components::{GameMode, OnGround, Position};
use crate::world::rules::Difficulty;

/// `<mob>: <what>` of every difference that waits for its lane, told in
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // Walks of another length or number.
    "cave_spider: ticks a walk",
    "cave_spider: ticks walking",
    "dolphin: ticks walking",
    "dolphin: walks",
    "elder_guardian: speed",
    "frog: walks",
    "guardian: speed",
    "horse: speed",
    "magma_cube: speed",
    "rabbit: blocks a walk",
    "rabbit: ticks a walk",
    "slime: speed",
    "wandering_trader: blocks a walk",
    "wandering_trader: ticks walking",
    "wandering_trader: walks",
    "zoglin: ticks walking",
    "zoglin: walks",
    "zombie_horse: speed",
    "zombie_villager_v2: ticks walking",
    // Swimmers hop higher on land than on BDS, and what is wider than a block
    // does not leave its stone.
    "dolphin: jumps",
    "donkey: jumps",
    "elder_guardian: jumps",
    "guardian: jumps",
    "horse: jumps",
    "iron_golem: jumps",
    "mule: jumps",
    "polar_bear: jumps",
    "ravager: jumps",
    "skeleton_horse: jumps",
    "sniffer: jumps",
    "turtle: jumps",
    "zoglin: jumps",
    "zombie_horse: jumps",
];

const PENS: usize = 24;
const TICKS: usize = 1200;
const FAR: f64 = 5.5;

/// Mean, standard deviation and count.
type Spread = (f64, f64, f64);

#[derive(Deserialize)]
struct Mob {
    walks: Spread,
    #[serde(rename = "ticks walking")]
    walking: Spread,
    #[serde(rename = "ticks a walk")]
    walk_ticks: Spread,
    #[serde(rename = "blocks a walk")]
    walk_blocks: Spread,
    speed: f64,
    /// Rise in the first tick, in the second and in all of its commonest jump,
    /// how often it made that, and all its jumps.
    jump: Option<(f64, f64, f64, u32, u32)>,
}

fn spread(values: &[f64]) -> Spread {
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count.max(1.0);
    let square = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>();
    (mean, (square / (count - 1.0).max(1.0)).sqrt(), count)
}

fn table() -> BTreeMap<String, Mob> {
    #[derive(Deserialize)]
    struct Table {
        mobs: BTreeMap<String, Mob>,
    }
    let table: Table = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/strolls.json"
    )))
    .expect("the table reads");
    table.mobs
}

/// What differs and is not in [`OPEN`] fails.
fn assert_open(found: Vec<String>) {
    let new: Vec<_> = found
        .iter()
        .filter(|line| !OPEN.iter().any(|open| line.starts_with(open)))
        .collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
}

/// One mob's walks, told apart as the probe on BDS does.
#[derive(Default)]
struct Diary {
    was: Option<DVec3>,
    walk: Option<(usize, usize, DVec3, Vec<f64>)>,
    /// Ticks, straight blocks and the step most ticks have.
    walks: Vec<(f64, f64, f64)>,
}

impl Diary {
    fn note(&mut self, tick: usize, at: DVec3) {
        let Some(before) = self.was.replace(at) else {
            return;
        };
        let step = (at - before).with_y(0.0).length();
        if step > 0.002 {
            let walk = self
                .walk
                .get_or_insert_with(|| (tick, tick, before, Vec::new()));
            walk.1 = tick;
            walk.3.push(step);
        } else if self.walk.as_ref().is_some_and(|walk| tick - walk.1 > 3) {
            self.end();
        }
    }

    fn end(&mut self) {
        let Some((first, last, from, steps)) = self.walk.take() else {
            return;
        };
        let mut counts: BTreeMap<i64, u32> = BTreeMap::new();
        for step in &steps {
            *counts.entry((step * 1e3).round() as i64).or_default() += 1;
        }
        let most = counts
            .iter()
            .max_by_key(|(_, count)| **count)
            .map_or(0, |(step, _)| *step);
        let at = self.was.expect("it walked");
        self.walks.push((
            (last - first + 1) as f64,
            (at - from).with_y(0.0).length(),
            most as f64 / 1e3,
        ));
    }
}

/// `pens` of `kind`, each alone in a pen of 14 by 14; with `stones` a block high
/// about, three by three with ways of one between them.
fn pens(kind: &str, pens: usize, stones: bool) -> (Arena, Vec<Entity>) {
    let glass = block("minecraft:glass");
    let stone = block("minecraft:stone");
    let floor = if stones { SURFACE + 1.0 } else { SURFACE };
    // Seven by seven chunks, a pen in each of the first ones.
    let mut a: Arena = arena_of(
        701,
        Difficulty::Normal,
        GameMode::Creative,
        3,
        move |pos: IVec3| {
            let (x, z) = (pos.x.rem_euclid(16), pos.z.rem_euclid(16));
            let wall = x == 0 || z == 0 || x == 15 || z == 15;
            let on_stone = |at: i32| (2..=12).contains(&at) && at % 4 != 1;
            if wall && (64..=67).contains(&pos.y) {
                Some(glass)
            } else if stones && pos.y == 64 && on_stone(x) && on_stone(z) {
                Some(stone)
            } else {
                None
            }
        },
    );
    // Nobody is near, and nobody is so far that they leave.
    a.move_player(DVec3::new(8.0, 160.0, 8.0));
    let mobs: Vec<Entity> = (0..pens as i32)
        .map(|n| {
            let (cx, cz) = (n % 7 - 3, n / 7 - 3);
            let feet = DVec3::new(f64::from(cx * 16 + 8), floor, f64::from(cz * 16 + 8));
            a.like_bds(&format!("minecraft:{kind}"), feet)
        })
        .collect();
    (a, mobs)
}

/// [`PENS`] mobs' walks on the level in [`TICKS`].
fn diaries(kind: &str) -> Vec<Diary> {
    let (mut a, mobs) = pens(kind, PENS, false);
    let mut diaries: Vec<Diary> = mobs.iter().map(|_| Diary::default()).collect();
    a.ticks(20);
    for tick in 0..TICKS {
        a.ticks(1);
        let world = a.world();
        for (mob, diary) in mobs.iter().zip(&mut diaries) {
            let Ok(mob) = world.get_entity(*mob) else {
                continue;
            };
            diary.note(tick, mob.get::<Position>().unwrap().0);
        }
    }
    for diary in &mut diaries {
        diary.end();
    }
    diaries
}

#[test]
fn every_mob_strolls_as_often_and_far_as_on_bds() {
    let mut found = Vec::new();
    for (kind, bds) in table() {
        let ours = diaries(&kind);
        let mut walks = Vec::new();
        let (mut walks_a_pen, mut walking) = (Vec::new(), Vec::new());
        for diary in &ours {
            let long: Vec<_> = diary.walks.iter().filter(|walk| walk.0 > 4.0).collect();
            walks_a_pen.push(long.len() as f64);
            walking.push(long.iter().map(|walk| walk.0).sum());
            walks.extend(long.into_iter().copied());
        }
        let column = |of: fn(&(f64, f64, f64)) -> f64| walks.iter().map(of).collect::<Vec<_>>();
        for (what, ours, bds) in [
            ("walks", spread(&walks_a_pen), bds.walks),
            ("ticks walking", spread(&walking), bds.walking),
            (
                "ticks a walk",
                spread(&column(|walk| walk.0)),
                bds.walk_ticks,
            ),
            (
                "blocks a walk",
                spread(&column(|walk| walk.1)),
                bds.walk_blocks,
            ),
        ] {
            // What hardly ever happened has no spread to go by.
            if ours.2 < 8.0 || bds.2 < 8.0 {
                continue;
            }
            let error = (ours.1.powi(2) / ours.2 + bds.1.powi(2) / bds.2).sqrt();
            // A tenth of a tick or of a block is no difference to see.
            if (ours.0 - bds.0).abs() > FAR * error + 0.1 {
                found.push(format!(
                    "{kind}: {what}: {:.2} ({:.2}, {}), BDS {:.2} ({:.2}, {})",
                    ours.0, ours.1, ours.2, bds.0, bds.1, bds.2
                ));
            }
        }
        // The step on the level is no chance.
        let mut steps: BTreeMap<i64, u32> = BTreeMap::new();
        for walk in &walks {
            *steps.entry((walk.2 * 1e3).round() as i64).or_default() += 1;
        }
        let step = steps
            .iter()
            .max_by_key(|(_, count)| **count)
            .map_or(0.0, |(step, _)| *step as f64 / 1e3);
        if walks.len() >= 8 && bds.walk_ticks.2 >= 8.0 && (step - bds.speed).abs() > 1.5e-3 {
            found.push(format!("{kind}: speed: {step}, BDS {}", bds.speed));
        }
    }
    assert_open(found);
}

/// A jump under way: the height before it, its first two rises, its top and
/// its ticks.
type Jump = (f64, f64, f64, f64, u32);

/// `jump.static`: the jump a mob makes onto a stone is the same each time: how
/// high in its first tick, in its second, and in all.
#[test]
fn every_mob_jumps_as_high_as_on_bds() {
    let mut found = Vec::new();
    for (kind, bds) in table() {
        let Some((first, second, whole, often, all)) = bds.jump else {
            continue;
        };
        // A frog's leaps and a spider's climbs are of all heights.
        if often * 3 < all * 2 {
            continue;
        }
        let (mut a, mobs) = pens(&kind, 6, true);
        a.ticks(20);
        let mut jumps: BTreeMap<(i64, i64, i64), u32> = BTreeMap::new();
        let mut under_way: Vec<Option<Jump>> = vec![None; mobs.len()];
        let mut was: Vec<Option<(f64, bool)>> = vec![None; mobs.len()];
        for _ in 0..TICKS {
            a.ticks(1);
            let world = a.world();
            for (n, mob) in mobs.iter().enumerate() {
                let (Some(at), Some(ground)) =
                    (world.get::<Position>(*mob), world.get::<OnGround>(*mob))
                else {
                    continue;
                };
                let (y, ground) = (at.0.y, ground.0);
                let Some((before, stood)) = was[n].replace((y, ground)) else {
                    continue;
                };
                if let Some((from, one, two, top, ticks)) = &mut under_way[n] {
                    if *ticks == 1 {
                        *two = y - before;
                    }
                    *ticks += 1;
                    *top = top.max(y);
                    if ground || *ticks > 30 {
                        let round = |value: f64| (value * 1e3).round() as i64;
                        *jumps
                            .entry((round(*one), round(*two), round(*top - *from)))
                            .or_default() += 1;
                        under_way[n] = None;
                    }
                } else if stood && !ground && y - before > 0.05 {
                    under_way[n] = Some((before, y - before, 0.0, y, 1));
                }
            }
        }
        let ours = jumps.iter().max_by_key(|(_, times)| **times);
        let same = ours.is_some_and(|((one, two, top), _)| {
            [(*one, first), (*two, second), (*top, whole)]
                .iter()
                .all(|(ours, bds)| (*ours as f64 / 1e3 - bds).abs() < 2.5e-3)
        });
        if !same {
            found.push(format!(
                "{kind}: jumps {ours:?}, BDS {:?}",
                (first, second, whole)
            ));
        }
    }
    assert_open(found);
}
