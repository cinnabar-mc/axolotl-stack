//! What every mob does to a survival player six blocks in front of it, against
//! BDS 1.26.51 (`unastar-data/data/measured/mobs/meetings.json`, made by
//! `tools/bds-sweep/backlog_tables.py meeting`): to one that stands there, to one that hit
//! it once, and to one that holds what it likes.
//!
//! Only what both runs of BDS show is asked of ours: whether it hurts the player
//! and by what, how hard and how often, how fast it goes on the level, whether it
//! comes to the food and how near, and whether it runs from a blow.

use std::collections::BTreeMap;

use glam::{DVec3, IVec3};
use serde::Deserialize;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block};
use super::raiders::hit;
use crate::entity::components::{GameMode, Health, OnGround, Position};
use crate::entity::mob::combat;
use crate::entity::mob::state::LastHurt;
use crate::world::rules::Difficulty;

/// `<mob>, <way>: <what>` of every difference that waits for its lane, told in
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // What each does otherwise is told there by group.
    "bee, food:",
    "cave_spider, hit: entityAttack",
    "cod, hit: runs",
    "dolphin, hit: hurts",
    "elder_guardian, hit: entityAttack",
    "evocation_illager, hit: runs",
    "ghast, hit: runs",
    "guardian, hit: entityAttack",
    "iron_golem, hit: entityAttack",
    "llama, hit: goes",
    "parrot, hit: runs",
    "pillager, hit: goes",
    "pufferfish, hit: runs",
    "strider, hit: runs",
    "trader_llama, hit: goes",
    "tropicalfish, hit: runs",
    "wolf, hit: entityAttack",
    "bogged, standing: goes",
    "cave_spider, standing: entityAttack",
    "elder_guardian, standing: entityAttack",
    "evocation_illager, standing: goes",
    "guardian, standing: entityAttack",
    "husk, standing: entityAttack",
    "parched, standing: goes",
    "phantom, standing: hurts",
    "ravager, standing: goes",
    "skeleton, standing: goes",
    "spider, standing: goes",
    "stray, standing: goes",
    "warden, standing: never",
];

/// One run of one mob.
#[derive(Deserialize)]
struct Meeting {
    holds: Option<String>,
    #[serde(rename = "far at 60, 120, 240")]
    far: [f64; 3],
    speed: f64,
    gone: Option<u32>,
    /// By `<cause> <attacker> <projectile>`.
    #[serde(default)]
    hurts: BTreeMap<String, Blows>,
}

#[derive(Deserialize)]
struct Blows {
    first: u32,
    times: u32,
    damage: Vec<f64>,
    every: Option<u32>,
}

/// What ours did: how far off it was each tick, the steps it made on the
/// level, and the player's hurts by the mob or what it threw.
struct Ours {
    far: Vec<f64>,
    steps: BTreeMap<i64, u32>,
    hurts: Vec<(u32, f64, ActorDamageCause)>,
}

fn meet(kind: &str, way: &str, holds: Option<&str>, seed: u64) -> Ours {
    let glass = block("minecraft:glass");
    let mut a: Arena = arena_of(
        seed,
        Difficulty::Normal,
        GameMode::Survival,
        1,
        move |pos: IVec3| {
            let (x, z) = (pos.x + 1, pos.z + 1);
            // A pen of eighteen by eighteen, as the scene's.
            let wall = x.abs().max(z.abs()) == 10;
            (wall && (64..=67).contains(&pos.y)).then_some(glass)
        },
    );
    a.move_player(DVec3::new(0.5, SURFACE, -2.5));
    let player = a.player;
    // It lives through everything.
    *a.world().get_mut::<Health>(player).unwrap() = Health::new(10_000.0);
    if let Some(item) = holds {
        a.hold(&format!("minecraft:{item}"), 1);
    }
    let mob = a.like_bds(&format!("minecraft:{kind}"), DVec3::new(0.5, SURFACE, 3.5));
    let mut ours = Ours {
        far: Vec::new(),
        steps: BTreeMap::new(),
        hurts: Vec::new(),
    };
    let ticks = if way == "standing" { 400 } else { 300 };
    let mut was: Option<DVec3> = None;
    for tick in 1..=ticks {
        if tick == 6 && way == "hit" {
            combat::hurt_mob(
                a.world(),
                mob,
                hit(1.0, ActorDamageCause::EntityAttack, Some(player)),
            );
        }
        a.world().entity_mut(player).remove::<LastHurt>();
        let before = a.world().get::<Health>(player).unwrap().current;
        a.ticks(1);
        let world = a.world();
        let lost = before - world.get::<Health>(player).unwrap().current;
        if lost > 0.0
            && let Some(hurt) = world.get::<LastHurt>(player)
        {
            ours.hurts.push((tick, f64::from(lost), hurt.cause));
        }
        world.get_mut::<Health>(player).unwrap().current = 10_000.0;
        let Some(at) = world.get::<Position>(mob).map(|at| at.0) else {
            break;
        };
        let feet = world.get::<Position>(player).unwrap().0;
        ours.far.push((at - feet).with_y(0.0).length());
        let ground = world.get::<OnGround>(mob).is_some_and(|on| on.0);
        if let Some(was) = was.replace(at)
            && ground
            && was.y == at.y
        {
            let step = (at - was).length();
            if step > 0.004 {
                *ours.steps.entry((step * 1e3).round() as i64).or_default() += 1;
            }
        }
    }
    ours
}

/// The mob's own blow in `runs`, if it struck in both.
fn blow<'a>(runs: &'a [Meeting], kind: &str) -> Option<(&'a str, Vec<&'a Blows>)> {
    let (first, _) = runs[0]
        .hurts
        .iter()
        .filter(|(by, _)| {
            // What burns or poisons it afterwards, and the thorns it was hit for, is not its blow.
            by.contains(kind) && !by.starts_with("thorns") && !by.starts_with("magic")
        })
        .max_by_key(|(_, blows)| blows.times)?;
    let blows: Option<Vec<&Blows>> = runs.iter().map(|run| run.hurts.get(first)).collect();
    Some((first, blows?))
}

#[test]
fn every_mob_meets_a_player_as_on_bds() {
    let table: BTreeMap<String, BTreeMap<String, Vec<Meeting>>> =
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/meetings.json"
        )))
        .expect("the table reads");
    let mut found = Vec::new();
    for (way, mobs) in &table {
        for (kind, runs) in mobs {
            // Turned into another, dead of its own explosion or left for the air.
            if runs
                .iter()
                .any(|run| run.gone.is_some_and(|tick| tick < 150))
            {
                continue;
            }
            let ours: Vec<Ours> = (0..3)
                .map(|seed| meet(kind, way, runs[0].holds.as_deref(), 1_001 + seed))
                .collect();
            let mut say = |what: String| found.push(format!("{kind}, {way}: {what}"));
            match blow(runs, kind) {
                Some((by, blows)) => {
                    let cause = by.split(' ').next().unwrap();
                    let cause = cause[..1].to_ascii_uppercase() + &cause[1..];
                    let struck: Vec<_> = ours
                        .iter()
                        .flat_map(|run| &run.hurts)
                        .filter(|(.., of)| format!("{of:?}") == cause)
                        .collect();
                    if struck.is_empty() {
                        say(format!(
                            "never hurts, BDS {by} from tick {}",
                            blows[0].first
                        ));
                        continue;
                    }
                    let all = || blows.iter().flat_map(|blows| &blows.damage).copied();
                    let (least, most) = (all().fold(f64::MAX, f64::min), all().fold(0.0, f64::max));
                    // Arrows and a zoglin draw their damage: a tenth and one more either way.
                    let wide = if most > least || by.starts_with("projectile") {
                        1.1 + most * 0.1
                    } else {
                        0.05
                    };
                    if let Some((tick, lost, _)) = struck
                        .iter()
                        .find(|(_, lost, _)| *lost < least - wide || *lost > most + wide)
                    {
                        say(format!(
                            "{by} for {lost} in tick {tick}, BDS {least} to {most}"
                        ));
                    }
                    // A melee goes on at its own pace once both stand still.
                    let pace: Vec<_> = blows.iter().filter_map(|blows| blows.every).collect();
                    if blows.iter().all(|blows| blows.times >= 6)
                        && pace.len() == blows.len()
                        && pace.windows(2).all(|two| two[0] == two[1])
                        && by.starts_with("entityAttack")
                    {
                        let mut gaps: Vec<u32> = ours
                            .iter()
                            .flat_map(|run| run.hurts.windows(2))
                            .map(|two| two[1].0 - two[0].0)
                            .collect();
                        gaps.sort_unstable();
                        let usual = gaps.get(gaps.len() / 2).copied().unwrap_or(0);
                        if usual.abs_diff(pace[0]) > 1 {
                            say(format!("{by} every {usual} ticks, BDS {}", pace[0]));
                        }
                    }
                }
                None if runs.iter().all(|run| run.hurts.is_empty()) => {
                    if let Some(hurt) = ours.iter().flat_map(|run| &run.hurts).next() {
                        say(format!("hurts the player: {hurt:?}, BDS never"));
                    }
                }
                // In one run only: chance.
                None => {}
            }
            let speed = runs[0].speed;
            if speed > 0.02 && runs.iter().all(|run| run.speed == speed) && runs.len() > 1 {
                let mut steps: BTreeMap<i64, u32> = BTreeMap::new();
                for (step, times) in ours.iter().flat_map(|run| &run.steps) {
                    *steps.entry(*step).or_default() += times;
                }
                // Its usual pace is among those ours goes at, for a while.
                let goes = steps.iter().any(|(step, times)| {
                    *times >= 20 && (*step as f64 / 1e3 - speed).abs() <= 2.1e-3
                });
                if !goes {
                    let most = steps.iter().max_by_key(|(_, times)| **times);
                    say(format!("goes {most:?} a tick, BDS {speed}"));
                }
            }
            let last = |run: &Ours| run.far.get(239).copied();
            if way == "food" && runs.iter().all(|run| run.far[2] < 3.2) {
                let near = runs[0].far[2];
                for run in &ours {
                    if last(run).is_none_or(|far| (far - near).abs() > 0.6) {
                        say(format!("{:?} from its food, BDS {near}", last(run)));
                        break;
                    }
                }
            }
            if way == "hit" && runs.iter().all(|run| run.far[0] > 9.0) {
                let flees = ours
                    .iter()
                    .filter(|run| run.far.get(59).is_some_and(|far| *far > 7.5))
                    .count();
                if flees < 2 {
                    say(format!("runs in {flees} of 3, BDS to {}", runs[0].far[0]));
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
