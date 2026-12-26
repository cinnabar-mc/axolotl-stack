//! Which mobs are taken away far from every player, and when, against
//! BDS 1.26.51 (`unastar-data/data/measured/mobs/despawns.json`, made by
//! `tools/bds-sweep/census_tables.py despawns`).
//!
//! BDS had every kind with `minecraft:despawn` in glass pens around one still
//! player for 2,600 ticks: near, where chance decides, and beyond its reach,
//! at simulation distance 4 and 12.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::facets::{Arena, SURFACE, arena_of};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{EnvironmentSensorConfig, SpawnEntityConfig, TeleportConfig};
use crate::entity::mob::life::despawn::despawn_mobs;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::world::ecs::ChunkLoadConfig;
use crate::world::rules::Difficulty;

/// `{kind: {"from to": [tick it was gone, or null]}}`.
type Table = BTreeMap<String, BTreeMap<String, Vec<Option<u32>>>>;

const TICKS: u32 = 2600;

fn table() -> BTreeMap<String, Table> {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/despawns.json"
    )))
    .expect("the despawns read")
}

/// A mob of `kind` that only stands there, at `feet`.
fn still(a: &mut Arena, kind: &str, feet: DVec3) -> Option<Entity> {
    let world = a.world();
    let mob = spawn_mob(
        world,
        &format!("minecraft:{kind}"),
        feet,
        0.0,
        SpawnCause::Spawned,
    )
    .ok()?;
    apply_pending_definitions(world);
    if world.get::<Persistent>(mob).is_some() {
        world.despawn(mob);
        return None;
    }
    world.entity_mut(mob).remove::<(
        MobBrain,
        TeleportConfig,
        EnvironmentSensorConfig,
        SpawnEntityConfig,
    )>();
    Some(mob)
}

/// Every kind in one ring: always gone on BDS is gone here in the same tick
/// (within two), never gone there is never gone here, and where chance decides
/// nothing goes before its 30 seconds are over. How often chance strikes is
/// [`each_kind_goes_by_chance_as_often_as_on_bds`]'s.
fn despawns_in_ring(nth: usize) {
    const EACH: usize = 4;
    let mut wrong = Vec::new();
    let table = table();
    let rings: BTreeSet<(&String, &String)> = table
        .iter()
        .flat_map(|(name, kinds)| {
            let rings = kinds.values().flat_map(BTreeMap::keys);
            rings.map(move |ring| (name, ring))
        })
        .collect();
    assert_eq!(rings.len(), RINGS, "each ring has its test");
    let (name, ring) = rings.into_iter().nth(nth).expect("a ring");
    let kinds = &table[name];
    let distance: i32 = name
        .rsplit(' ')
        .next()
        .expect("a number")
        .parse()
        .expect("a number");
    // The mobs stay in the loaded chunks, on an arc around a player that
    // stands the middle of the ring away.
    let (from, to) = ring.split_once(" to ").expect("a ring");
    let far =
        (from.parse::<f64>().expect("a distance") + to.parse::<f64>().expect("a distance")) / 2.0;
    let mut a = arena_of(321, Difficulty::Normal, GameMode::Creative, 2, |_| None);
    a.world()
        .resource_mut::<ChunkLoadConfig>()
        .simulation_distance = distance;
    let player = DVec3::new(20.0 - far, SURFACE, 0.0);
    a.move_player(player);
    let mut here = Vec::new();
    let several = kinds
        .iter()
        .filter_map(|(kind, rings)| rings.get(ring).map(|bds| (kind, bds)))
        .flat_map(|kind| std::iter::repeat_n(kind, EACH));
    for (n, (kind, bds)) in (0i32..).zip(several) {
        let z = f64::from(n % 200 - 100) * 0.12;
        let feet = player + DVec3::new((far * far - z * z).sqrt(), 0.0, z);
        match still(&mut a, kind, feet) {
            Some(mob) => here.push((kind, bds, mob, feet, None::<u32>)),
            // One that spawns persistent stays, as these do on BDS.
            None => {
                assert!(PERSISTENT.contains(&kind.as_str()), "{kind} is persistent");
                assert!(bds.iter().all(Option::is_none), "{kind} goes on BDS");
            }
        }
    }
    assert!(here.len() >= 4, "{name}, {ring}: {} mobs", here.len());
    for tick in 1..=TICKS {
        a.ticks(1);
        let world = a.world();
        for (.., mob, feet, gone) in &mut here {
            if gone.is_some() {
                continue;
            }
            // BDS's stood under Resistance, on dry land like these.
            if let Some(mut health) = world.get_mut::<Health>(*mob) {
                health.current = health.max;
            }
            match world.get_mut::<Position>(*mob) {
                Some(mut place) => place.0 = *feet,
                None => *gone = Some(tick),
            }
        }
    }
    for (kind, bds, .., gone) in here {
        let at_once = bds.iter().all(|gone| gone.is_some_and(|tick| tick <= 5));
        let same = match gone {
            Some(tick) if at_once => tick <= 5,
            // By chance, and BDS's few of the kind may all have been spared
            // between 33 and 43 blocks; those of [`SPARED`] always are.
            Some(tick) => tick >= 600 && ring != "20 to 30.5" && !SPARED.contains(&kind.as_str()),
            None => !at_once,
        };
        if !same {
            wrong.push(format!("{name}: {kind} {ring}, {gone:?}, BDS {bds:?}"));
        }
    }
    assert!(wrong.is_empty(), "differ from BDS: {wrong:#?}");
}

const RINGS: usize = 7;

#[test]
fn every_kind_despawns_as_on_bds_ring_1_of_7() {
    despawns_in_ring(0);
}

#[test]
fn every_kind_despawns_as_on_bds_ring_2_of_7() {
    despawns_in_ring(1);
}

#[test]
fn every_kind_despawns_as_on_bds_ring_3_of_7() {
    despawns_in_ring(2);
}

#[test]
fn every_kind_despawns_as_on_bds_ring_4_of_7() {
    despawns_in_ring(3);
}

#[test]
fn every_kind_despawns_as_on_bds_ring_5_of_7() {
    despawns_in_ring(4);
}

#[test]
fn every_kind_despawns_as_on_bds_ring_6_of_7() {
    despawns_in_ring(5);
}

#[test]
fn every_kind_despawns_as_on_bds_ring_7_of_7() {
    despawns_in_ring(6);
}

/// Who spawns persistent here.
const PERSISTENT: [&str; 2] = ["evocation_illager", "vindicator"];

/// Those that chance never takes on BDS: illagers outside a raid have no rule,
/// and what suffocates on land is hurt, which starts its idle time anew.
const SPARED: [&str; 5] = [
    "evocation_illager",
    "glow_squid",
    "squid",
    "tadpole",
    "vindicator",
];

/// How fast chance takes each kind between 56 and 100 blocks from the player,
/// kind by kind: 90 of each on BDS and 300 here for 2,600 ticks, of which the
/// first 600 are idle. The rates of the two are within 4.2 deviations of each
/// other, so a kind that goes twice or half as often, or never, is found; of
/// the 60-odd kinds a right server fails one in 500 runs.
///
/// Only the despawning runs: the mobs just stand there.
#[test]
fn each_kind_goes_by_chance_as_often_as_on_bds() {
    const EACH: usize = 300;
    const IDLE: u32 = 600;
    let mut table: BTreeMap<String, BTreeMap<String, Vec<Option<u32>>>> =
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/despawn_rates.json"
        )))
        .expect("the rates read");
    let table = table.remove("gone").expect("gone");
    let spared: Vec<&String> = table
        .iter()
        .filter(|(_, gone)| gone.iter().all(Option::is_none))
        .map(|(kind, _)| kind)
        .collect();
    assert_eq!(spared, SPARED);
    let mut a = arena_of(322, Difficulty::Normal, GameMode::Creative, 0, |_| None);
    a.world()
        .resource_mut::<ChunkLoadConfig>()
        .simulation_distance = 12;
    let place = DVec3::new(0.5, SURFACE, 0.5);
    a.move_player(place - DVec3::X * 78.0);
    let mut schedule = Schedule::default();
    schedule.add_systems(despawn_mobs);
    let mut wrong = Vec::new();
    let mut compared = 0;
    for (kind, bds) in &table {
        // Some magma cubes were gone before their 30 seconds were over, which
        // chance cannot do: the recording tells nothing of their rate.
        if kind == "magma_cube" {
            assert!(bds.iter().flatten().any(|tick| *tick < IDLE));
            continue;
        }
        // The fish go at once from 40 blocks on.
        if SPARED.contains(&kind.as_str()) || bds.iter().all(|gone| *gone == Some(1)) {
            continue;
        }
        let mobs: Vec<Entity> = (0..EACH)
            .map(|_| still(&mut a, kind, place).unwrap_or_else(|| panic!("{kind} is persistent")))
            .collect();
        let mut ours: Vec<Option<u32>> = vec![None; EACH];
        for tick in 1..=TICKS {
            let world = a.world();
            world.resource_mut::<TickCounter>().current += 1;
            schedule.run(world);
            for (mob, gone) in mobs.iter().zip(&mut ours) {
                if gone.is_none() && world.get_entity(*mob).is_err() {
                    *gone = Some(tick);
                }
            }
        }
        for mob in mobs {
            a.world().despawn(mob);
        }
        // Gone per tick that chance had.
        let rate = |of: &[Option<u32>]| {
            let gone = of.iter().flatten().count() as f64;
            let time: u32 = of
                .iter()
                .map(|gone| gone.unwrap_or(TICKS).saturating_sub(IDLE))
                .sum();
            (gone, gone / f64::from(time))
        };
        let ((mine, our_rate), (theirs, bds_rate)) = (rate(&ours), rate(bds));
        let deviation = (1.0 / mine.max(1.0) + 1.0 / theirs.max(1.0)).sqrt();
        if mine == 0.0 || (our_rate / bds_rate).ln().abs() > 4.2 * deviation {
            wrong.push(format!(
                "{kind}: {mine} of {EACH} gone, one in {:.0} ticks, BDS {theirs} of {}, one in {:.0}",
                1.0 / our_rate,
                bds.len(),
                1.0 / bds_rate
            ));
        }
        compared += 1;
    }
    assert!(compared >= 55, "{compared} kinds");
    assert!(wrong.is_empty(), "differ from BDS: {wrong:#?}");
}
