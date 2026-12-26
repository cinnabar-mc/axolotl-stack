//! Which mob hits which, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/pairs.json`, made by
//! `tools/bds-sweep/backlog_tables.py pairs`): one of every kind in a pen with
//! one of each of 20 others for 300 ticks
//! (`behavior.nearest_attackable_target`, `behavior.hurt_by_target`, the attacks).
//!
//! A pair that fought in both runs of BDS fights in ours within three tries,
//! and one that did in neither does not in any. What came to blows in one run
//! only is chance and not asked.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use serde_json::Value;

use super::facets::{Arena, SURFACE, arena, block};
use crate::entity::components::{GameMode, Health};
use crate::entity::mob::state::LastHurt;
use crate::world::rules::Difficulty;

/// `<mob> and <mob>: <what>` of every difference that waits for its lane, told
/// in `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // Whom ours strike and BDS's do not, or the other way round.
    "cod and fox: strikes back false",
    "drowned and snow_golem: strikes false",
    "drowned and wandering_trader: strikes true",
    "fox and cod: strikes false",
    "guardian and iron_golem: strikes true",
    "guardian and snow_golem: strikes back false",
    "husk and wandering_trader: strikes true",
    "piglin_brute and iron_golem: strikes false",
    "piglin_brute and iron_golem: strikes back false",
    "piglin_brute and wither_skeleton: strikes false",
    "piglin_brute and wither_skeleton: strikes back false",
    "pufferfish and llama: strikes false",
    "rabbit and cat: strikes back true",
    "slime and snow_golem: strikes back false",
    "tropicalfish and fox: strikes back false",
    "wandering_trader and zombie: strikes back true",
    "witch and snow_golem: strikes false",
    "wither_skeleton and piglin: strikes back true",
    "wolf and skeleton: strikes back true",
    "zoglin and armadillo: strikes false",
    "zoglin and cat: strikes false",
    "zoglin and chicken: strikes false",
    "zoglin and cod: strikes false",
    "zoglin and cow: strikes false",
    "zoglin and fox: strikes false",
    "zoglin and iron_golem: strikes false",
    "zoglin and iron_golem: strikes back false",
    "zoglin and llama: strikes false",
    "zoglin and piglin: strikes false",
    "zoglin and rabbit: strikes false",
    "zoglin and sheep: strikes false",
    "zoglin and skeleton: strikes false",
    "zoglin and snow_golem: strikes false",
    "zoglin and snow_golem: strikes back false",
    "zoglin and turtle: strikes false",
    "zoglin and villager_v2: strikes false",
    "zoglin and wandering_trader: strikes false",
    "zoglin and wither_skeleton: strikes false",
    "zoglin and wither_skeleton: strikes back false",
    "zoglin and wolf: strikes false",
    "zoglin and wolf: strikes back false",
    "zoglin and zombie: strikes false",
    "zoglin and zombie: strikes back false",
    "zombie and wandering_trader: strikes true",
    "zombie_nautilus and iron_golem: strikes back false",
];

#[derive(Deserialize)]
struct Pair {
    /// `{first, times, damage, cause}`, or that it came to blows in one run.
    hits: Option<Value>,
    #[serde(rename = "hits back")]
    back: Option<Value>,
}

/// Whether the first struck the second and the second the first.
fn fight(kind: &str, other: &str, seed: u64) -> [bool; 2] {
    let glass = block("minecraft:glass");
    let mut a: Arena = arena(
        seed,
        Difficulty::Normal,
        GameMode::Creative,
        move |pos: IVec3| {
            let wide = pos.x.abs().max(pos.z.abs());
            ((wide == 5 && (64..=68).contains(&pos.y)) || (wide < 5 && pos.y == 68))
                .then_some(glass)
        },
    );
    // Out of everybody's sight, and near enough that nobody leaves.
    a.move_player(DVec3::new(0.5, SURFACE + 60.0, 0.5));
    let pair: [Entity; 2] = [(kind, -2.5), (other, 3.5)]
        .map(|(kind, x)| a.like_bds(&format!("minecraft:{kind}"), DVec3::new(x, SURFACE, 0.5)));
    let mut struck = [false; 2];
    for _ in 0..300 {
        a.ticks(1);
        let world = a.world();
        for (n, victim) in [(0, pair[1]), (1, pair[0])] {
            let Some(hurt) = world.get::<LastHurt>(victim) else {
                continue;
            };
            struck[n] |= hurt.attacker == Some(pair[n]);
        }
        if struck == [true; 2]
            || pair
                .iter()
                .any(|mob| world.get::<Health>(*mob).is_none_or(Health::is_dead))
        {
            break;
        }
    }
    struck
}

#[test]
fn mobs_fight_whom_they_fight_on_bds() {
    let table: BTreeMap<String, BTreeMap<String, Pair>> =
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/pairs.json"
        )))
        .expect("the table reads");
    let mut found = Vec::new();
    for (kind, others) in &table {
        for (other, bds) in others {
            // `None` is in neither run, an object in both.
            let asked = [&bds.hits, &bds.back].map(|hits| match hits {
                None => Some(false),
                Some(Value::Object(_)) => Some(true),
                Some(_) => None,
            });
            let mut ours = [false; 2];
            for seed in 0..3 {
                let struck = fight(kind, other, 1_101 + seed);
                ours = [ours[0] || struck[0], ours[1] || struck[1]];
                // Nobody is asked to fight that has not yet, or enough is seen.
                if (0..2).all(|n| asked[n] != Some(true) || ours[n]) {
                    break;
                }
            }
            for (n, who) in [(0, "strikes"), (1, "strikes back")] {
                if asked[n].is_some_and(|asked| asked != ours[n]) {
                    found.push(format!("{kind} and {other}: {who} {}", ours[n]));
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
