//! Which mobs are taken away far from every player, and when, against
//! BDS 1.26.51 (`unastar-data/data/measured/mobs/despawns.json`, made by
//! `tools/bds-sweep/census_tables.py despawns`).
//!
//! BDS had every kind with `minecraft:despawn` in glass pens around one still
//! player for 2,600 ticks: near, where chance decides, and beyond its reach,
//! at simulation distance 4 and 12.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::facets::{Arena, SURFACE, arena_of};
use crate::entity::components::GameMode;
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{EnvironmentSensorConfig, SpawnEntityConfig, TeleportConfig};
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

/// A mob of `kind` that only stands there, `far` blocks from the player.
fn still(a: &mut Arena, kind: &str, far: f64) -> Option<Entity> {
    let world = a.world();
    let feet = DVec3::new(0.5 + far, SURFACE, 0.5);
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

/// Every kind in every ring: always gone on BDS is gone here in the same tick
/// (within two), never gone there is never gone here, and where chance decides
/// nothing goes before its 30 seconds are over and as large a share is gone at
/// the end (all kinds together, within 5.5 deviations).
#[test]
fn every_kind_despawns_where_and_when_it_does_on_bds() {
    const EACH: usize = 4;
    let mut wrong = Vec::new();
    for (name, kinds) in table() {
        let distance: i32 = name
            .rsplit(' ')
            .next()
            .expect("a number")
            .parse()
            .expect("a number");
        let mut a = arena_of(321, Difficulty::Normal, GameMode::Creative, 2, |_| None);
        a.world()
            .resource_mut::<ChunkLoadConfig>()
            .simulation_distance = distance;
        a.move_player(DVec3::new(0.5, SURFACE, 0.5));
        let mut there = Vec::new();
        for (kind, rings) in &kinds {
            for (ring, bds) in rings {
                let (from, to) = ring.split_once(" to ").expect("a ring");
                let middle = (from.parse::<f64>().expect("a distance")
                    + to.parse::<f64>().expect("a distance"))
                    / 2.0;
                for _ in 0..EACH {
                    if let Some(mob) = still(&mut a, kind, middle) {
                        there.push((kind, ring, bds, mob, None::<u32>));
                    }
                }
            }
        }
        assert!(there.len() > 400, "{} mobs", there.len());
        for tick in 1..=TICKS {
            a.ticks(1);
            let world = a.world();
            for (.., mob, gone) in &mut there {
                if gone.is_none() && world.get_entity(*mob).is_err() {
                    *gone = Some(tick);
                }
            }
        }
        let (mut by_chance, mut of_ours, mut on_bds, mut of_bds) = (0u32, 0u32, 0u32, 0u32);
        for (kind, ring, bds, _, gone) in there {
            let all = bds.iter().all(Option::is_some);
            let first = bds.iter().flatten().min().copied();
            match (first, gone) {
                // None went on BDS.
                (None, None) => {}
                (None, Some(tick)) => wrong.push(format!("{name}: {kind} {ring}, gone at {tick}")),
                // All went at once.
                (Some(first), _) if all && first < 20 => {
                    if gone.is_none_or(|tick| tick.abs_diff(first) > 2) {
                        wrong.push(format!("{name}: {kind} {ring}, {gone:?}, BDS at {first}"));
                    }
                }
                (Some(_), _) => {
                    by_chance += u32::from(gone.is_some());
                    of_ours += 1;
                    if let Some(tick) = gone.filter(|tick| *tick < 600) {
                        wrong.push(format!("{name}: {kind} {ring}, by chance at {tick}"));
                    }
                }
            }
        }
        for bds in kinds.values().flat_map(BTreeMap::values) {
            let all = bds.iter().all(Option::is_some);
            let first = bds.iter().flatten().min().copied();
            if first.is_some_and(|first| !(all && first < 20)) {
                on_bds += bds.iter().flatten().count() as u32;
                of_bds += bds.len() as u32;
            }
        }
        let (ours, theirs) = (
            f64::from(by_chance) / f64::from(of_ours),
            f64::from(on_bds) / f64::from(of_bds),
        );
        let whole = f64::from(by_chance + on_bds) / f64::from(of_ours + of_bds);
        let deviation =
            (whole * (1.0 - whole) * (1.0 / f64::from(of_ours) + 1.0 / f64::from(of_bds))).sqrt();
        if (ours - theirs).abs() > 5.5 * deviation {
            wrong.push(format!("{name}: {ours:.3} gone by chance, BDS {theirs:.3}"));
        }
    }
    assert!(wrong.is_empty(), "differ from BDS: {wrong:#?}");
}
