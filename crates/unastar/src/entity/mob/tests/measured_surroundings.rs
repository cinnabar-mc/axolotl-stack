//! Every mob in what drowns, burns, freezes or pricks it, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/surroundings.json`, made by
//! `tools/bds-sweep/backlog_tables.py surroundings`): what hurts it first, in
//! which tick, by how much, and how often after that.
//!
//! As in [`super::measured_census`] a difference that is known and not mended
//! stands in [`OPEN`].

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use serde_json::Value;

use super::facets::{Arena, SURFACE, block, floor};
use crate::entity::components::{GameMode, Health};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::TeleportConfig;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::world::rules::Difficulty;

/// `<mob> <place>: ` of every difference that waits for its lane, told in
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // Without `minecraft:breathable` ours never suffocate.
    "blaze in stone",
    "blaze in slime",
    "copper_golem in stone",
    "copper_golem in slime",
    "creaking in stone",
    "creaking in slime",
    "strider in stone",
    "strider in slime",
];

/// Known to differ, each kind for a reason that is told in
/// `docs/research/differences-found.md`; what they do is printed, not asserted, and
/// none of their rows rests on this test.
const MAY_DIFFER: &[&str] = &[
    // A wither rose hurts every 10 ticks on BDS, ours with the effect's 40.
    " in wither_rose: ",
    // Wider than 1.3 blocks; dead of the first hurt; armour that takes a little off
    // fire; and those that flop and hover over the magma.
    "camel in stone: ",
    "camel in slime: ",
    "camel_husk in stone: ",
    "camel_husk in slime: ",
    "donkey in stone: ",
    "donkey in slime: ",
    "elder_guardian in stone: ",
    "elder_guardian in slime: ",
    "hoglin in stone: ",
    "hoglin in slime: ",
    "horse in stone: ",
    "horse in slime: ",
    "mule in stone: ",
    "mule in slime: ",
    "panda in stone: ",
    "panda in slime: ",
    "polar_bear in stone: ",
    "polar_bear in slime: ",
    "ravager in stone: ",
    "ravager in slime: ",
    "skeleton_horse in stone: ",
    "skeleton_horse in slime: ",
    "zoglin in stone: ",
    "zoglin in slime: ",
    "zombie_horse in stone: ",
    "zombie_horse in slime: ",
    "shulker in slime: ",
    "shulker in powder_snow: ",
    "magma_cube in powder_snow: ",
    "cod in lava: ",
    "pufferfish in lava: ",
    "rabbit in lava: ",
    "salmon in lava: ",
    "tropicalfish in lava: ",
    "creaking in lava: ",
    "enderman in lava: ",
    "tadpole in lava: ",
    "creaking on a campfire: ",
    "creaking on a soul campfire: ",
    "creaking in soul fire: ",
    "tadpole on a campfire: ",
    "tadpole on a soul campfire: ",
    "tadpole in soul fire: ",
    "drowned on a soul campfire: ",
    "evocation_illager on a soul campfire: ",
    "zombie on a soul campfire: ",
    "zombie_villager_v2 on a soul campfire: ",
    "husk on a soul campfire: ",
    "drowned in soul fire: ",
    "evocation_illager in soul fire: ",
    "husk in soul fire: ",
    "zombie in soul fire: ",
    "zombie_villager_v2 in soul fire: ",
    "cod on magma: ",
    "pufferfish on magma: ",
    "salmon on magma: ",
    "tropicalfish on magma: ",
    "elder_guardian on magma: ",
    "guardian on magma: ",
    "bat on magma: ",
    "dolphin on magma: ",
    "phantom on magma: ",
    "tadpole on magma: ",
];

/// BDS hurts a mob inside a block first in the eighth tick of its life, ours in the
/// second (told there too).
const LATE_SUFFOCATION: u32 = 6;

/// Rows of the table that are about something else: a slime, a magma cube and a
/// sniffer came out of the blocks at once, a witch drinks against the water.
const ELSEWHERE: [(&str, &str); 7] = [
    ("slime", "in stone"),
    ("magma_cube", "in stone"),
    ("sniffer", "in stone"),
    ("slime", "in slime"),
    ("magma_cube", "in slime"),
    ("sniffer", "in slime"),
    ("witch", "under water"),
];

/// A place of the table and what fills its three by three cell: from and to
/// which height over the floor's top, and the block.
type Place = (&'static str, &'static [(i32, i32, &'static str)]);

const PLACES: &[Place] = &[
    ("under water", &[(0, 4, "water"), (5, 5, "glass")]),
    ("in stone", &[(0, 4, "stone")]),
    ("in ice", &[(0, 4, "ice")]),
    ("in glass", &[(0, 4, "glass")]),
    ("in slime", &[(0, 4, "slime")]),
    ("in honey_block", &[(0, 4, "honey_block")]),
    ("in fire", &[(-1, -1, "netherrack"), (0, 0, "fire")]),
    (
        "in soul fire",
        &[(-1, -1, "soul_soil"), (0, 0, "soul_fire")],
    ),
    ("in lava", &[(0, 0, "lava")]),
    ("on magma", &[(-1, -1, "magma")]),
    ("on a campfire", &[(0, 0, "campfire")]),
    ("on a soul campfire", &[(0, 0, "soul_campfire")]),
    ("in powder_snow", &[(0, 4, "powder_snow")]),
    ("in wither_rose", &[(-1, -1, "dirt"), (0, 4, "wither_rose")]),
    ("dry land", &[]),
];

/// What one cause did to a mob: `every` is the usual gap between two hurts.
#[derive(Debug, Deserialize)]
struct Harm {
    first: u32,
    times: u32,
    damage: Vec<f64>,
    every: Option<u32>,
}

/// The harm of one run by its cause. `null` and two runs in a list are chance.
fn harms(row: &Value) -> Option<BTreeMap<String, Harm>> {
    let row = row.as_object()?;
    Some(
        row.iter()
            .filter(|(what, _)| !["end", "state", "top"].contains(&what.as_str()))
            .map(|(cause, harm)| {
                let harm = serde_json::from_value(harm.clone()).expect("a harm");
                (cause.clone(), harm)
            })
            .collect(),
    )
}

/// The cause as the script API names it: `FireTick` is `fireTick`.
fn cause_name(hurt: &LastHurt) -> String {
    let name = format!("{:?}", hurt.cause);
    name[..1].to_ascii_lowercase() + &name[1..]
}

/// The hurts a mob takes in `ticks`: the tick since it came, cause and damage.
fn hurts(a: &mut Arena, mob: Entity, ticks: u32) -> Vec<(u32, String, f64)> {
    let mut out = Vec::new();
    for tick in 1..=ticks {
        a.world().entity_mut(mob).remove::<LastHurt>();
        let before = a.world().get::<Health>(mob).map_or(0.0, |it| it.current);
        a.ticks(1);
        let world = a.world();
        let Ok(one) = world.get_entity(mob) else {
            break;
        };
        if let Some(hurt) = one.get::<LastHurt>() {
            let left = one.get::<Health>().map_or(0.0, |it| it.current);
            out.push((tick, cause_name(hurt), f64::from(before - left)));
        }
        if one.contains::<Dead>() {
            break;
        }
    }
    out
}

fn table() -> BTreeMap<String, BTreeMap<String, Value>> {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/surroundings.json"
    )))
    .expect("the table reads")
}

/// By the first harm of each mob in each place of [`PLACES`].
#[test]
fn every_mob_is_hurt_where_it_is_on_bds() {
    let table = table();
    let glass = block("minecraft:glass");
    let mut found = Vec::new();
    for (place, fill) in PLACES {
        for (kind, row) in &table[*place] {
            let Some(bds) = harms(row) else { continue };
            if ELSEWHERE.contains(&(kind.as_str(), *place)) {
                continue;
            }
            // The first cause and when it comes again. A fall is the mob's own.
            let own = |cause: &str| ["fall", "fireTick"].contains(&cause);
            let first = bds
                .iter()
                .filter(|(cause, _)| !own(cause))
                .min_by_key(|(cause, harm)| (harm.first, *cause != "lava"));
            let mut a = floor(601, Difficulty::Normal, GameMode::Creative);
            for x in -2i32..=2 {
                for z in -2i32..=2 {
                    if x.abs().max(z.abs()) == 2 {
                        for y in 64..=69 {
                            a.set_state(IVec3::new(x, y, z), glass);
                        }
                        continue;
                    }
                    for (low, high, name) in *fill {
                        for y in *low..=*high {
                            a.set_block(IVec3::new(x, 64 + y, z), &format!("minecraft:{name}"));
                        }
                    }
                }
            }
            let mob = a.like_bds(
                &format!("minecraft:{kind}"),
                DVec3::new(0.5, SURFACE + 0.05, 0.5),
            );
            a.world()
                .entity_mut(mob)
                .remove::<(MobBrain, TeleportConfig)>();
            let long = first.map_or(330, |(_, harm)| harm.first + harm.every.unwrap_or(0) + 5);
            let ours = hurts(&mut a, mob, long);
            let ours = ours
                .iter()
                .filter(|(_, cause, _)| !own(cause))
                .collect::<Vec<_>>();
            let same = match (first, ours.first()) {
                (None, None) => true,
                (Some((cause, bds)), Some((tick, ours_cause, damage))) => {
                    let again = ours.iter().find(|(at, by, _)| by == cause && at > tick);
                    // The tick a script sees a mob come is its first or second.
                    let near = |a: u32, b: u32| a.abs_diff(b) <= 2;
                    let late = if cause == "suffocation" && bds.first == 8 {
                        LATE_SUFFOCATION
                    } else {
                        0
                    };
                    cause == ours_cause
                        && near(*tick + late, bds.first)
                        // Lava burns for 1 and then hurts for the 3 it has more.
                        && bds.damage.iter().any(|bds| {
                            let whole = if cause == "lava" { bds + 1.0 } else { *bds };
                            (whole - damage).abs() < 0.07
                        })
                        && (bds.times < 3
                            || match (again, bds.every) {
                                (Some((at, ..)), Some(every)) => near(at - tick, every),
                                // It died of the first.
                                (None, _) => a.world().get::<Dead>(mob).is_some(),
                                (_, None) => true,
                            })
                }
                _ => false,
            };
            if !same {
                found.push(format!("{kind} {place}: {ours:?}, BDS {first:?}"));
            }
        }
    }
    let (known, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|line| {
        let mut listed = MAY_DIFFER.iter();
        listed.any(|open| line.starts_with(open) || open.starts_with(' ') && line.contains(open))
    });
    println!("known to differ: {known:#?}");
    let new: Vec<_> = found
        .iter()
        .filter(|line| !OPEN.iter().any(|open| line.starts_with(open)))
        .collect();
    let mended: Vec<_> = OPEN
        .iter()
        .filter(|open| !found.iter().any(|line| line.starts_with(**open)))
        .collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
    assert!(mended.is_empty(), "no longer differ: {mended:#?}");
}

/// `burns_in_daylight`: under the open sky at noon the same mobs burn, and the
/// rest do not (a magma cube has the component and is immune).
#[test]
fn the_mobs_that_burn_on_bds_burn_at_noon() {
    let table = table();
    let mut found = Vec::new();
    for (kind, row) in &table["under the sky at noon"] {
        let Some(bds) = harms(row) else { continue };
        let mut a = floor(602, Difficulty::Normal, GameMode::Creative);
        crate::world::clock::set_time(a.world(), 6_000);
        let mob = a.like_bds(&format!("minecraft:{kind}"), DVec3::new(0.5, SURFACE, 0.5));
        a.world()
            .entity_mut(mob)
            .remove::<(MobBrain, TeleportConfig)>();
        let ours = hurts(&mut a, mob, 60)
            .iter()
            .any(|(_, cause, _)| cause == "fireTick");
        if ours != bds.contains_key("fireTick") {
            found.push(format!("{kind} at noon: burns {ours}"));
        }
    }
    assert!(found.is_empty(), "differ from BDS: {found:#?}");
}
