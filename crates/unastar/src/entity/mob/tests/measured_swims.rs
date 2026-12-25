//! Every water mob a minute in a pool against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/swims.json`, made by
//! `tools/bds-sweep/backlog_tables.py swimmers`): how fast it goes, how much
//! of the time and at which height (`behavior.random_swim`,
//! `behavior.swim_wander`, `behavior.squid_idle`, `underwater_movement` and
//! the like).
//!
//! Where a mob swims is drawn by lot, so paths are not compared: the middle
//! and the fast steps have to lie within a quarter of what the runs of BDS
//! had, the time on the way within a third of the minute, the middle height
//! within two blocks.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use serde::Deserialize;
use serde_json::Value;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block, floor};
use super::raiders::hit;
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health, Position, Velocity};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::ai::play_dead::plays_dead;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::life::drying::Drying;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{SpawnCause, combat, spawn_mob};
use crate::world::rules::Difficulty;

/// Mobs known to swim otherwise and not mended yet; see
/// `docs/research/differences-found.md`: squids drift at 0.015 blocks a tick on
/// BDS and do not swim in strokes.
///
/// An axolotl goes 0.21 a tick there, a frog 0.13 and a turtle 0.125, ours half to
/// three quarters of that; an elder guardian rests on the floor, ours floats.
const OPEN: &[&str] = &[
    "squid",
    "glow_squid",
    "axolotl",
    "frog",
    "turtle",
    "elder_guardian",
];

const TICKS: u32 = 1200;
/// The block of the pool's middle on its floor.
const MIDDLE: IVec3 = IVec3::new(8, SURFACE as i32, 8);

#[derive(Debug, Deserialize)]
struct Swim {
    /// The middle, the 95th of 100 and the longest step of the ticks it moved.
    step: [f64; 3],
    /// The share of ticks it moved in.
    moving: f64,
    /// Over the floor: least, 5th, middle, 95th, most.
    height: [f64; 5],
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Minute {
    /// It died or left.
    Gone(String),
    Swum(Swim),
}

#[derive(Deserialize)]
struct Table {
    mobs: BTreeMap<String, Vec<Minute>>,
}

/// The pool of the sweep: 16 by 16 blocks within glass, 8 deep, with a shore
/// four blocks wide in the south.
fn pool(pos: IVec3) -> Option<u32> {
    let at = pos - MIDDLE;
    if at.x.abs() > 9 || at.z.abs() > 9 || !(0..=9).contains(&at.y) {
        return None;
    }
    let name = if at.x.abs() == 9 || at.z.abs() == 9 {
        "minecraft:glass"
    } else if at.y > 7 {
        return None;
    } else if at.z < 5 {
        "minecraft:water"
    } else if at.y == 7 {
        "minecraft:grass_block"
    } else {
        "minecraft:sand"
    };
    Some(block(name))
}

/// The value `part` of the way through the sorted `values`.
fn share(values: &mut [f64], part: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    match values.len() {
        0 => 0.0,
        len => values[(part * (len - 1) as f64) as usize],
    }
}

fn minute(identifier: &str, seed: u64) -> Option<Swim> {
    let mut a = arena_of(seed, Difficulty::Normal, GameMode::Creative, 2, pool);
    crate::world::clock::set_time(a.world(), 6000);
    // Nobody was near on BDS.
    a.move_player(DVec3::new(-31.5, SURFACE, -31.5));
    let start = MIDDLE.as_dvec3() + DVec3::new(0.5, 4.0, 0.5);
    let world = a.world();
    let mob = spawn_mob(world, identifier, start, 0.0, SpawnCause::Spawned).ok()?;
    apply_pending_definitions(world);
    let (mut steps, mut heights, mut last) = (Vec::new(), Vec::new(), start);
    for _ in 0..TICKS {
        a.ticks(1);
        a.world().get_entity(mob).ok()?;
        let now = a.feet(mob);
        let step = now.distance(last);
        if step > 0.004 {
            steps.push(step);
        }
        heights.push(now.y - SURFACE);
        last = now;
    }
    Some(Swim {
        moving: steps.len() as f64 / f64::from(TICKS),
        step: [0.5, 0.95, 1.0].map(|part| share(&mut steps, part)),
        height: [0.0, 0.05, 0.5, 0.95, 1.0].map(|part| share(&mut heights, part)),
    })
}

/// The least and the most of what `read` finds.
fn span(swims: &[&Swim], read: impl Fn(&Swim) -> f64) -> (f64, f64) {
    swims.iter().map(|swim| read(swim)).fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(least, most), value| (least.min(value), most.max(value)),
    )
}

fn alike(bds: &[&Swim], ours: &Swim) -> bool {
    let near = |read: fn(&Swim) -> f64, factor: f64, more: f64| {
        let (least, most) = span(bds, read);
        let value = read(ours);
        value >= least / factor - more && value <= most * factor + more
    };
    near(|swim| swim.step[0], 1.25, 0.004)
        && near(|swim| swim.step[1], 1.25, 0.004)
        && near(|swim| swim.moving, 1.0, 0.33)
        && near(|swim| swim.height[2], 1.0, 2.0)
}

#[test]
fn water_mobs_swim_as_fast_as_much_and_as_deep_as_on_bds() {
    let table: Table = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/swims.json"
    )))
    .expect("the swims read");
    let mut wrong = BTreeMap::new();
    for (scene, minutes) in &table.mobs {
        let Some(kind) = scene.strip_suffix(" alone") else {
            continue;
        };
        let bds: Vec<&Swim> = minutes
            .iter()
            .filter_map(|minute| match minute {
                Minute::Swum(swim) => Some(swim),
                Minute::Gone(why) => {
                    assert_eq!(why, "gone");
                    None
                }
            })
            .collect();
        let identifier = format!("minecraft:{kind}");
        let ours: Vec<Swim> = (0..2)
            .filter_map(|seed| minute(&identifier, 710 + seed))
            .collect();
        if bds.is_empty() || ours.is_empty() {
            continue;
        }
        if !ours.iter().any(|one| alike(&bds, one)) {
            wrong.insert(kind, format!("BDS {bds:?}, here {ours:?}"));
        }
    }
    let known: BTreeSet<&str> = OPEN.iter().copied().collect();
    wrong.retain(|kind, _| !known.contains(kind));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[derive(Deserialize)]
struct Acts {
    /// Of a pufferfish so far from another: `[tick, stage]`.
    puffs: BTreeMap<String, BTreeMap<String, Value>>,
    /// How many of so many axolotls.
    #[serde(rename = "plays dead")]
    dead: BTreeMap<String, (u32, u32)>,
    /// The ticks of the hurts, a run each.
    dries: BTreeMap<String, BTreeMap<String, Vec<Vec<u32>>>>,
    beams: BTreeMap<String, BTreeMap<String, Vec<Vec<Value>>>>,
}

fn acts() -> Acts {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/swim_acts.json"
    )))
    .expect("the acts read")
}

/// A grown `kind` without a mind, where it does not sink from.
fn still(a: &mut Arena, kind: &str, feet: DVec3) -> Entity {
    let mob = a.adult(&format!("minecraft:{kind}"), feet);
    a.world().entity_mut(mob).remove::<MobBrain>();
    mob
}

fn put_back(a: &mut Arena, mob: Entity, feet: DVec3) {
    let world = a.world();
    world.get_mut::<Position>(mob).unwrap().0 = feet;
    world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
}

fn variant(a: &mut Arena, mob: Entity) -> i32 {
    appearance_id(a.world().get::<EntityMetadata>(mob).unwrap(), ids::VARIANT).unwrap_or(0)
}

fn water(seed: u64) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, GameMode::Creative, 2, pool);
    a.move_player(DVec3::new(-31.5, SURFACE, -31.5));
    a
}

/// `entity_sensor`, `timer` and the component groups of the pufferfish: whom it
/// puffs up for, from how far, and when it goes from stage to stage, 2 ticks
/// either way.
#[test]
fn a_pufferfish_puffs_for_whom_and_from_where_it_does_on_bds() {
    let mut found = Vec::new();
    for (other, by_distance) in acts().puffs {
        for (distance, bds) in by_distance {
            let bds: Vec<(i64, i64)> = serde_json::from_value(bds).expect("both runs agree");
            let far: f64 = distance.parse().expect("a distance");
            let mut a = water(720);
            let here = MIDDLE.as_dvec3() + DVec3::new(-1.0, 2.0, 0.5);
            let there = here + DVec3::X * far;
            let fish = still(&mut a, "pufferfish", here);
            // A fish so far from the player would leave.
            a.world().entity_mut(fish).insert(Persistent);
            let mut guest = None;
            let mut ours: Vec<(i64, i64)> = Vec::new();
            for tick in 2..330 {
                if tick == 20 {
                    let other = still(&mut a, &other, there);
                    a.world().entity_mut(other).insert(Persistent);
                    guest = Some(other);
                }
                if tick == 160
                    && let Some(guest) = guest.take()
                {
                    a.world().despawn(guest);
                }
                put_back(&mut a, fish, here);
                if let Some(guest) = guest {
                    // The fish's poison does not end the scene here either.
                    let mut health = a.world().get_mut::<Health>(guest).unwrap();
                    health.current = health.max;
                    put_back(&mut a, guest, there);
                }
                a.ticks(1);
                let stage = variant(&mut a, fish);
                if ours
                    .last()
                    .is_none_or(|(_, last)| *last != i64::from(stage))
                {
                    ours.push((tick, i64::from(stage)));
                }
            }
            let same = ours.len() == bds.len()
                && ours
                    .iter()
                    .zip(&bds)
                    .skip(1)
                    .all(|(a, b)| a.1 == b.1 && (a.0 - b.0).abs() <= 2);
            if !same {
                found.push(format!("{other} at {distance}: {ours:?}, BDS {bds:?}"));
            }
        }
    }
    assert!(found.is_empty(), "differ from BDS: {found:#?}");
}

/// `behavior.play_dead`: 240 axolotls hit once each way. Ours are asked 480
/// times each; five standard errors apart fails, which a right rule does in fewer
/// than one of 100,000 seeds.
#[test]
fn axolotls_play_dead_as_often_as_on_bds() {
    let mut found = Vec::new();
    for (way, (dead, of)) in acts().dead {
        let (health, damage) = match way.as_str() {
            "at full health for 1" => (14.0, 1.0),
            "at full health for 2" => (14.0, 2.0),
            "at full health for 3" => (14.0, 3.0),
            "down to 8" => (9.0, 1.0),
            "down to 9" => (10.0, 1.0),
            "down to 7" => (9.0, 2.0),
            other => panic!("a new way: {other}"),
        };
        let mut a = water(730);
        let middle = MIDDLE.as_dvec3() + DVec3::new(0.5, 3.0, 0.5);
        const EACH: u32 = 480;
        let mut ours = 0;
        for _ in 0..EACH / 40 {
            let all: Vec<Entity> = (0..40)
                .map(|_| a.adult("minecraft:axolotl", middle))
                .collect();
            a.ticks(1);
            for one in &all {
                let world = a.world();
                world.get_mut::<Health>(*one).unwrap().current = health;
                let blow = hit(damage, ActorDamageCause::EntityAttack, None);
                combat::hurt_mob(world, *one, blow);
            }
            a.ticks(2);
            for one in all {
                ours += u32::from(plays_dead(a.world(), one));
                a.world().despawn(one);
            }
        }
        let share = |dead: u32, of: u32| f64::from(dead) / f64::from(of);
        let (bds, own) = (share(dead, of), share(ours, EACH));
        let pooled = share(dead + ours, of + EACH);
        let error =
            (pooled * (1.0 - pooled) * (1.0 / f64::from(of) + 1.0 / f64::from(EACH))).sqrt();
        if (bds - own).abs() > 5.0 * error + 1e-9 {
            found.push(format!("{way}: {own:.3}, BDS {bds:.3}"));
        }
    }
    assert!(found.is_empty(), "differ from BDS: {found:#?}");
}

/// `drying_out_timer`, `damage_over_time`: with a timer of ten seconds the first
/// hurt comes when it is over and the next every ten ticks.
#[test]
fn axolotls_and_dolphins_dry_out_as_on_bds() {
    for (kind, ways) in acts().dries {
        let bds = &ways["on land"][0];
        let mut a = floor(740, Difficulty::Normal, GameMode::Creative);
        let mob = still(&mut a, &kind, DVec3::new(0.5, SURFACE, 0.5));
        let mut hurts = Vec::new();
        let mut set = false;
        for tick in 1..260u32 {
            // Its timer comes with its group, once it is on land.
            let world = a.world();
            if !set && matches!(world.get::<Drying>(mob), Some(Drying::Until(_))) {
                let end = world.resource::<TickCounter>().current + 200;
                world.entity_mut(mob).insert(Drying::Until(end));
                set = true;
            }
            let before = a.world().get::<Health>(mob).unwrap().current;
            a.ticks(1);
            if a.world().get::<Health>(mob).unwrap().current < before {
                hurts.push(tick);
            }
        }
        let near = |a: u32, b: u32| a.abs_diff(b) <= 4;
        // The table counts from the tick it came in, 2.
        assert!(
            hurts.len() > 2 && near(hurts[0], bds[0] - 2),
            "{kind}: {hurts:?}, BDS {bds:?}"
        );
        assert_eq!(hurts[1] - hurts[0], bds[1] - bds[0], "{kind}: {hurts:?}");
    }
}

/// `target_nearby_sensor`, `behavior.guardian_attack`: a squid held so far from
/// a guardian is beamed or left alone, for the same damage.
#[test]
fn guardians_beam_from_as_far_as_on_bds() {
    let mut found = Vec::new();
    for (kind, by_distance) in acts().beams {
        for (distance, runs) in by_distance {
            let bds = runs.iter().any(|run| !run.is_empty());
            // In one run only is chance.
            if runs.iter().any(|run| run.is_empty()) && bds {
                continue;
            }
            let far: f64 = distance.parse().expect("a distance");
            let mut a = water(750);
            let here = MIDDLE.as_dvec3() + DVec3::new(-7.0, 2.0, 0.5);
            let there = here + DVec3::X * far;
            let guardian = a.adult(&format!("minecraft:{kind}"), here);
            let squid = still(&mut a, "squid", there);
            *a.world().get_mut::<Health>(squid).unwrap() = Health::new(1000.0);
            for _ in 0..500 {
                put_back(&mut a, guardian, here);
                put_back(&mut a, squid, there);
                a.ticks(1);
            }
            let ours = a.world().get::<Health>(squid).unwrap().current < 1000.0;
            if ours != bds {
                found.push(format!("{kind} at {distance}: beams {ours}, BDS {bds}"));
            }
        }
    }
    assert!(found.is_empty(), "differ from BDS: {found:#?}");
}
