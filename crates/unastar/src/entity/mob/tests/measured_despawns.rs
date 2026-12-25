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
use crate::entity::components::{GameMode, Health, Position};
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
        let mut there = Vec::new();
        let rings: BTreeSet<&String> = kinds.values().flat_map(BTreeMap::keys).collect();
        for ring in rings {
            // The mobs stay in the loaded chunks, on an arc around a player that
            // stands the middle of the ring away.
            let (from, to) = ring.split_once(" to ").expect("a ring");
            let far = (from.parse::<f64>().expect("a distance")
                + to.parse::<f64>().expect("a distance"))
                / 2.0;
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
                if let Some(mob) = still(&mut a, kind, feet) {
                    here.push((kind, ring, bds, mob, feet, None::<u32>));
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
            there.extend(
                here.into_iter()
                    .map(|(kind, ring, bds, _, _, gone)| (kind, ring, bds, gone)),
            );
        }
        assert!(there.len() > 400, "{} mobs", there.len());
        // At once: beyond a kind's reach, which is 40 blocks for fish and 54
        // for the two with a filter of their own.
        let at_once =
            |bds: &[Option<u32>]| bds.iter().all(|gone| gone.is_some_and(|tick| tick <= 5));
        // An illager outside a raid has no rule and stays everywhere.
        let ruled = |kind: &str| kinds[kind].values().flatten().any(Option::is_some);
        let chance = |kind: &str, ring: &str, bds: &[Option<u32>]| {
            ring != "20 to 30.5" && ruled(kind) && !at_once(bds)
        };
        let (mut by_chance, mut of_ours, mut on_bds, mut of_bds) = (0u32, 0u32, 0u32, 0u32);
        for (kind, ring, bds, gone) in there {
            if chance(kind, ring, bds) {
                by_chance += u32::from(gone.is_some());
                of_ours += 1;
                if let Some(tick) = gone.filter(|tick| *tick < 600) {
                    wrong.push(format!("{name}: {kind} {ring}, by chance at {tick}"));
                }
                continue;
            }
            let same = match gone {
                Some(tick) => at_once(bds) && tick <= 5,
                None => bds.iter().all(Option::is_none),
            };
            if !same {
                wrong.push(format!("{name}: {kind} {ring}, {gone:?}, BDS {bds:?}"));
            }
        }
        for (kind, rings) in &kinds {
            for bds in rings
                .iter()
                .filter(|(ring, bds)| chance(kind, ring, bds))
                .map(|(_, bds)| bds)
            {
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
