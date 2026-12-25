//! What a player's kills are worth, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/spoils.json`, made by
//! `tools/bds-sweep/census_tables.py spoils`): every kind killed 480 times for
//! what it leaves (`loot`, the gear it spawned with) and 24 times for the whole
//! of its experience (`experience_reward`).

use std::collections::{BTreeMap, BTreeSet};

use glam::DVec3;
use serde::Deserialize;

use super::facets::{Arena, SURFACE, floor};
use crate::entity::components::{GameMode, Health};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::world::rules::Difficulty;

/// `<mob>: <what>` of every difference that waits for its lane; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[];

#[derive(Deserialize)]
struct Spoils {
    drops: BTreeMap<String, Drops>,
    /// What each kill paid.
    experience: BTreeMap<String, Vec<u32>>,
}

#[derive(Deserialize)]
struct Drops {
    killed: u32,
    /// `{item: {how many lay there: after how many kills}}`.
    items: BTreeMap<String, BTreeMap<u32, u32>>,
}

/// The kinds whose kills are compared here.
pub(super) fn kinds() -> BTreeSet<String> {
    spoils().drops.into_keys().collect()
}

fn spoils() -> Spoils {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/spoils.json"
    )))
    .expect("the spoils read")
}

fn settle(found: Vec<String>, what: &str) {
    let found: BTreeSet<String> = found.into_iter().collect();
    let known: BTreeSet<String> = OPEN
        .iter()
        .filter(|line| line.contains(what))
        .map(ToString::to_string)
        .collect();
    assert!(
        found.is_subset(&known),
        "differ from BDS: {:#?}",
        found.difference(&known).collect::<Vec<_>>()
    );
}

/// How many deviations apart two results of equal servers may be: of the some
/// 500 comparisons here one in 750 runs of the whole goes farther.
const DEVIATIONS: f64 = 4.7;

/// A mob of `kind` that just stands there, as `/summon` makes it.
fn summoned(a: &mut Arena, kind: &str, feet: DVec3) -> bevy_ecs::entity::Entity {
    // `/summon` turns the old names into these.
    let kind = match kind {
        "villager" => "villager_v2",
        "zombie_villager" => "zombie_villager_v2",
        kind => kind,
    };
    let world = a.world();
    let mob = spawn_mob(
        world,
        &format!("minecraft:{kind}"),
        feet,
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap_or_else(|error| panic!("{kind}: {error}"));
    apply_pending_definitions(world);
    world.entity_mut(mob).remove::<MobBrain>();
    mob
}

/// The player's killing blow; an armor stand breaks at the second.
fn kill(a: &mut Arena, mob: bevy_ecs::entity::Entity) {
    let player = a.player;
    if let Some(mut health) = a.world().get_mut::<Health>(player) {
        health.current = health.max;
    }
    assert!(
        a.last_blow_by_player(mob) || a.last_blow_by_player(mob),
        "it survives the last blow"
    );
}

fn clear(a: &mut Arena) {
    let world = a.world();
    let mobs: Vec<_> = world
        .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::prelude::With<MobKind>>()
        .iter(world)
        .collect();
    for mob in mobs {
        world.despawn(mob);
    }
}

/// `loot`: the kinds of one part of the table, each killed 480 times. How often
/// a thing lies there and how many of it lie there on average are the same.
/// That tells a doubled or halved share where BDS's is 1 in 10 or more, and a
/// thing that one of the two never leaves from 1 in 20 on; what is rarer (a
/// piece of worn gear, 1 in 40) can come twice as often without a word.
fn drops_of_part(part: usize) {
    const KILLS: u32 = 480;
    const PARTS: usize = 4;
    let mut found = Vec::new();
    let mut a = floor(311, Difficulty::Normal, GameMode::Survival);
    let table = spoils().drops;
    assert!(table.len() >= 80, "{} kinds", table.len());
    for (kind, bds) in table.into_iter().skip(part).step_by(PARTS) {
        let mut ours: BTreeMap<String, BTreeMap<u32, u32>> = BTreeMap::new();
        for _ in 0..KILLS {
            let mob = summoned(&mut a, &kind, DVec3::new(0.5, SURFACE, 0.5));
            if kind == "wandering_trader" {
                // Its llamas, whose leads it leaves, come after it.
                a.ticks(3);
            }
            kill(&mut a, mob);
            let mut left: BTreeMap<String, u32> = BTreeMap::new();
            for (item, count) in a.take_drops() {
                let item = item.trim_start_matches("minecraft:").to_owned();
                *left.entry(item).or_default() += count;
            }
            for (item, count) in left {
                *ours.entry(item).or_default().entry(count).or_default() += 1;
            }
            clear(&mut a);
        }
        let none = BTreeMap::new();
        let items: BTreeSet<&String> = ours.keys().chain(bds.items.keys()).collect();
        for item in items {
            let (mine, theirs) = (
                ours.get(item).unwrap_or(&none),
                bds.items.get(item).unwrap_or(&none),
            );
            let (n, m) = (f64::from(KILLS), f64::from(bds.killed));
            let kills = |counts: &BTreeMap<u32, u32>| f64::from(counts.values().sum::<u32>());
            let whole = (kills(mine) + kills(theirs)) / (n + m);
            let deviation = (whole * (1.0 - whole) * (1.0 / n + 1.0 / m)).sqrt();
            if (kills(mine) / n - kills(theirs) / m).abs() > DEVIATIONS * deviation + 1e-9 {
                found.push(format!(
                    "{kind}: leaves {item} in {} of {n} kills, BDS in {} of {m}",
                    kills(mine),
                    kills(theirs)
                ));
                continue;
            }
            // How many, where there are any.
            let numbers = |counts: &BTreeMap<u32, u32>| -> Vec<f64> {
                counts
                    .iter()
                    .flat_map(|(many, times)| {
                        std::iter::repeat_n(f64::from(*many), *times as usize)
                    })
                    .collect()
            };
            if let Some((ours, bds)) = apart(&numbers(mine), &numbers(theirs)) {
                found.push(format!(
                    "{kind}: leaves {ours:.2} {item} where it leaves any, BDS {bds:.2}"
                ));
            }
        }
    }
    settle(found, "leaves");
}

/// The means of two samples, if they are farther apart than chance has them.
fn apart(ours: &[f64], bds: &[f64]) -> Option<(f64, f64)> {
    // Five draws say nothing of a mean.
    if ours.len() < 5 || bds.len() < 5 {
        return None;
    }
    let mean = |of: &[f64]| of.iter().sum::<f64>() / of.len() as f64;
    let (mine, theirs) = (mean(ours), mean(bds));
    let all: Vec<f64> = ours
        .iter()
        .map(|one| one - mine)
        .chain(bds.iter().map(|one| one - theirs))
        .collect();
    let spread = (all.iter().map(|one| one * one).sum::<f64>() / all.len() as f64).sqrt();
    let deviation = spread * (1.0 / ours.len() as f64 + 1.0 / bds.len() as f64).sqrt();
    ((mine - theirs).abs() > DEVIATIONS * deviation + 1e-9).then_some((mine, theirs))
}

#[test]
fn kills_leave_what_they_leave_on_bds_1_of_4() {
    drops_of_part(0);
}

#[test]
fn kills_leave_what_they_leave_on_bds_2_of_4() {
    drops_of_part(1);
}

#[test]
fn kills_leave_what_they_leave_on_bds_3_of_4() {
    drops_of_part(2);
}

#[test]
fn kills_leave_what_they_leave_on_bds_4_of_4() {
    drops_of_part(3);
}

/// `experience_reward`: 24 kills of every kind, all of whose orbs are counted.
/// They pay as much on average (a doubled or halved reward is found for every
/// kind, one more or less in 5 is not always), a fixed reward exactly as much,
/// and nothing about as often (from 1 in 25 to 16 in 25 is found).
fn pay_of_part(part: usize) {
    const KILLS: usize = 24;
    const PARTS: usize = 6;
    let mut found = Vec::new();
    let mut a = floor(312, Difficulty::Normal, GameMode::Survival);
    let table = spoils().experience;
    assert!(table.len() >= 80, "{} kinds", table.len());
    for (kind, bds) in table.into_iter().skip(part).step_by(PARTS) {
        let mut ours = Vec::new();
        for _ in 0..KILLS {
            let mob = summoned(&mut a, &kind, DVec3::new(0.5, SURFACE, 0.5));
            kill(&mut a, mob);
            // Out of the way of the orbs, which would fly to it.
            a.move_player(DVec3::new(-10.5, SURFACE, -10.5));
            a.ticks(22);
            a.take_drops();
            ours.push(f64::from(a.take_orbs().into_iter().sum::<u32>()));
            clear(&mut a);
        }
        let bds: Vec<f64> = bds.into_iter().map(f64::from).collect();
        if let Some((ours, bds)) = apart(&ours, &bds) {
            found.push(format!("{kind}: pays {ours:.2}, BDS {bds:.2}"));
        }
        // How many pay nothing, the young for one. One of 24 cows paid BDS's
        // player nothing too, which no draw of 1 to 3 gives: an orb got lost.
        let nothing = |of: &[f64]| of.iter().filter(|pay| **pay == 0.0).count() as f64;
        let (n, m) = (ours.len() as f64, bds.len() as f64);
        let whole = (nothing(&ours) + nothing(&bds)) / (n + m);
        let deviation = (whole * (1.0 - whole) * (1.0 / n + 1.0 / m)).sqrt();
        if (nothing(&ours) / n - nothing(&bds) / m).abs() > DEVIATIONS * deviation + 1e-9 {
            found.push(format!(
                "{kind}: pays nothing {} of {n} times, BDS {} of {m}",
                nothing(&ours),
                nothing(&bds)
            ));
        }
    }
    settle(found, "pays");
}

#[test]
fn kills_pay_what_they_pay_on_bds_1_of_6() {
    pay_of_part(0);
}

#[test]
fn kills_pay_what_they_pay_on_bds_2_of_6() {
    pay_of_part(1);
}

#[test]
fn kills_pay_what_they_pay_on_bds_3_of_6() {
    pay_of_part(2);
}

#[test]
fn kills_pay_what_they_pay_on_bds_4_of_6() {
    pay_of_part(3);
}

#[test]
fn kills_pay_what_they_pay_on_bds_5_of_6() {
    pay_of_part(4);
}

#[test]
fn kills_pay_what_they_pay_on_bds_6_of_6() {
    pay_of_part(5);
}
