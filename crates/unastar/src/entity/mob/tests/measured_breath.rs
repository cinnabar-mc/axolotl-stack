//! Where every mob breathes and in which blocks it does not, against BDS
//! 1.26.51 (`unastar-data/data/measured/mobs/breath.json`, made by
//! `tools/bds-sweep/backlog_tables.py breath`).

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use unastar_data::actor_components::body::ActorDamageCause;

use super::environment::set_layers;
use super::facets::{Arena, SURFACE, block, floor};
use crate::entity::components::{AirSupply, GameMode, Health, Position, Velocity};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::components::{EnvironmentSensorConfig, TeleportConfig};
use crate::entity::mob::environment::breath::Buried;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::world::rules::Difficulty;

#[derive(Deserialize)]
struct Table {
    mobs: BTreeMap<String, Mob>,
    blocks: Vec<Blocks>,
}

#[derive(Deserialize)]
struct Mob {
    #[serde(rename = "box")]
    size: Option<[f64; 2]>,
    /// How far over its feet the point is that must be over a block's top.
    #[serde(rename = "in water")]
    water: Option<f64>,
    #[serde(rename = "in stone")]
    stone: Option<f64>,
}

/// The mobs that are hurt with their head in the same blocks.
#[derive(Deserialize)]
struct Blocks {
    mobs: Vec<String>,
    #[serde(default)]
    drowning: Vec<String>,
    #[serde(default)]
    suffocation: Vec<String>,
}

/// Known to differ, each kind for a reason that is told in
/// `docs/research/differences-found.md`; what they do is printed, not asserted, and
/// none of their rows rests on this test.
const MAY_DIFFER: &[&str] = &[
    // They rise in the water in the tick that is looked at.
    "bee ",
    "donkey at the top of water",
    "horse at the top of water",
    "mule at the top of water",
    "salmon at the top of water",
    "silverfish in ",
    "sulfur_cube in lava",
    "nautilus in ",
];

/// Fails for what differs and is not in [`MAY_DIFFER`].
fn settle(found: Vec<String>) {
    let (known, new): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|line| MAY_DIFFER.iter().any(|kind| line.starts_with(kind)));
    println!("known to differ: {known:#?}");
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
}

fn table() -> Table {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/breath.json"
    )))
    .expect("the table reads")
}

/// A grown `kind` that has nothing on its mind.
fn still(a: &mut Arena, kind: &str) -> Entity {
    let mob = a.like_bds(&format!("minecraft:{kind}"), DVec3::new(0.5, SURFACE, 0.5));
    a.world()
        .entity_mut(mob)
        .remove::<(MobBrain, TeleportConfig, EnvironmentSensorConfig)>();
    // The tick of its `AddActor` is no breath.
    a.ticks(1);
    mob
}

/// What hurts `mob` in one tick at `feet` without any air left: the damage and
/// the cause.
fn breath(a: &mut Arena, mob: Entity, feet: DVec3) -> Option<(f32, ActorDamageCause)> {
    let world = a.world();
    world.get_mut::<Position>(mob).unwrap().0 = feet;
    world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
    world.get_mut::<AirSupply>(mob)?.current_ticks = 0;
    let mut one = world.entity_mut(mob);
    one.remove::<(HurtTimer, LastHurt)>();
    // A block hurts only who has been in it for a while.
    one.insert(Buried::for_long());
    let mut health = one.get_mut::<Health>()?;
    health.current = health.max;
    let full = health.max;
    a.ticks(1);
    let world = a.world();
    let lost = full - world.get::<Health>(mob)?.current;
    let cause = world.get::<LastHurt>(mob)?.cause;
    [ActorDamageCause::Drowning, ActorDamageCause::Suffocation]
        .contains(&cause)
        .then_some((lost, cause))
}

/// `breathable`: a hundredth of its height decides whether each mob breathes
/// over the top of water and of stone.
#[test]
fn every_mob_breathes_where_it_does_on_bds() {
    let mut found = Vec::new();
    for (kind, bds) in table().mobs {
        let Some([_, height]) = bds.size else {
            continue;
        };
        for (what, point) in [("water", bds.water), ("stone", bds.stone)] {
            let Some(point) = point else { continue };
            let mut a = floor(501, Difficulty::Normal, GameMode::Creative);
            // The wither's birth would keep it from harm.
            if kind == "wither" {
                continue;
            }
            let mob = still(&mut a, &kind);
            for x in -2..=2 {
                for z in -2..=2 {
                    for y in 66..=69 {
                        a.set_block(IVec3::new(x, y, z), &format!("minecraft:{what}"));
                    }
                }
            }
            let top = 70.0;
            // A hundredth of a low mob's height is less than the surface is exact to.
            let near = height * 0.02 + 0.01;
            let [over, under] =
                [near, -near].map(|by| breath(&mut a, mob, DVec3::new(0.5, top - point + by, 0.5)));
            // A fish breathes under the top, every other over it.
            let cause = if what == "stone" {
                ActorDamageCause::Suffocation
            } else {
                ActorDamageCause::Drowning
            };
            let right = (over, under) == (None, Some((2.0, cause)))
                || what == "water"
                    && (over, under) == (Some((2.0, ActorDamageCause::Suffocation)), None);
            if !right {
                found.push(format!(
                    "{kind} at the top of {what}: over {over:?}, under {under:?}"
                ));
            }
        }
    }
    settle(found);
}

/// Every block BDS put around the heads: who suffocates, who drowns and who
/// breathes there.
#[test]
fn every_mob_breathes_in_the_blocks_it_does_on_bds() {
    let table = table();
    let asked: Vec<&String> = {
        let mut all: Vec<&String> = table
            .blocks
            .iter()
            .flat_map(|row| row.drowning.iter().chain(&row.suffocation))
            .collect();
        all.sort();
        all.dedup();
        all
    };
    let water = block("minecraft:water");
    let mut found = Vec::new();
    for row in &table.blocks {
        for kind in &row.mobs {
            // A shulker only stands where its shell does, and the wither is born.
            if ["shulker", "wither"].contains(&kind.as_str()) {
                continue;
            }
            let mob_row = &table.mobs[kind];
            let Some([_, height]) = mob_row.size else {
                continue;
            };
            let mut a = floor(502, Difficulty::Normal, GameMode::Creative);
            let mut mob = still(&mut a, kind);
            let cell = IVec3::new(0, 70, 0);
            for name in &asked {
                // The last block killed it.
                let dead = a.world().get::<Dead>(mob).is_some();
                if dead || a.world().get::<Position>(mob).is_none() {
                    a = floor(502, Difficulty::Normal, GameMode::Creative);
                    mob = still(&mut a, kind);
                }
                let wet = |id: &str| (block(id), water);
                let (state, kept) = match name.as_str() {
                    "wet slab" => wet("minecraft:smooth_stone_slab"),
                    "wet fence" => wet("minecraft:oak_fence"),
                    "fence" => (block("minecraft:oak_fence"), block("minecraft:air")),
                    "kelp" | "seagrass" => wet(&format!("minecraft:{name}")),
                    // A column belongs to the block under it.
                    "bubble_column" => continue,
                    _ => (block(&format!("minecraft:{name}")), block("minecraft:air")),
                };
                set_layers(&mut a, cell, state, kept);
                // As the scene held each.
                let at = 70.5 - 0.85 * height;
                let ours = breath(&mut a, mob, DVec3::new(0.5, at, 0.5)).map(|(_, cause)| cause);
                let bds = if row.drowning.contains(name) {
                    Some(ActorDamageCause::Drowning)
                } else if row.suffocation.contains(name) {
                    Some(ActorDamageCause::Suffocation)
                } else {
                    None
                };
                if ours != bds {
                    found.push(format!("{kind} in {name}: {ours:?}, BDS {bds:?}"));
                }
            }
        }
    }
    settle(found);
}
