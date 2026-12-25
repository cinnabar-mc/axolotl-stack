//! Growth beside what BDS 1.26.51 did in the garden sessions
//! (`unastar-data/data/measured/plants/`): how often a random tick changes a
//! plant at noon and at midnight, and how often one bone meal does, is used up,
//! and what it makes of the plant.

use std::collections::BTreeMap;

use glam::IVec3;
use serde_json::Value;

use super::{SPOT, feed, kind, put, registry, state};
use crate::entity::systems::BlockSource;
use crate::registry::block::StateValue;
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::random_ticks::random_tick;
use crate::server::game::random_ticks::tests::{Field, Mix};

const GROWTH: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../unastar-data/data/measured/plants/growth.json"
));
const BONE_MEAL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../unastar-data/data/measured/plants/bone_meal.json"
));

/// Plants whose random ticks differ: see `docs/research/differences-found.md`.
/// A row that agrees again has to leave the list.
const GROWTH_DIFFERS: &[&str] = &[
    "sweet_berry_bush, midnight",
    "twisting_vines, noon",
    "twisting_vines, midnight",
    "weeping_vines, noon",
    "weeping_vines, midnight",
    "kelp, noon",
    "kelp, midnight",
];

/// The same for bone meal.
const BONE_MEAL_DIFFERS: &[&str] = &[
    "short_grass",
    "fern",
    "short_dry_grass",
    "rose_bush",
    "sunflower",
    "bush",
    "firefly_bush",
    "dandelion",
    "closed_eyeblossom",
];

/// The state named as the captures name it: `cocoa[age=0,direction=1]`.
fn named(text: &str) -> u32 {
    let (block, properties) = text.split_once('[').map_or((text, ""), |(block, rest)| {
        (block, rest.trim_end_matches(']'))
    });
    let properties: Vec<(&'static str, StateValue)> = properties
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .map(|(property, value)| {
            let value = match value {
                "true" => StateValue::Byte(1),
                "false" => StateValue::Byte(0),
                number => StateValue::Int(number.parse().expect("a number")),
            };
            (&*Box::leak(property.to_owned().into_boxed_str()), value)
        })
        .collect();
    state(block, &properties)
}

/// Whether `ours` of `tries` fits a share of `share`, itself seen `seen` times:
/// within five deviations, and 5 % for the count of BDS's random ticks.
fn fits(ours: f64, tries: f64, share: f64, seen: f64) -> bool {
    let spread = (share.max(1.0 / seen) * (1.0 / tries + 1.0 / seen)).sqrt();
    (ours / tries - share).abs() <= 5.0 * spread + 0.05 * share
}

/// The rows that differ are those of `known`, each way.
fn check(wrong: &BTreeMap<String, String>, known: &[&str]) {
    let news: Vec<_> = wrong
        .iter()
        .filter(|(row, _)| !known.contains(&row.as_str()))
        .collect();
    assert!(news.is_empty(), "differ from BDS: {news:#?}");
    let mended: Vec<_> = known
        .iter()
        .filter(|&&row| !wrong.contains_key(row))
        .collect();
    assert!(mended.is_empty(), "agree now, take them off: {mended:?}");
}

/// Trees, crops on farmland and columns have fields of their own.
#[test]
fn random_ticks_change_plants_as_often_as_on_bds() {
    const PLANTS: [&str; 8] = [
        "nether_wart",
        "sweet_berry_bush",
        "cocoa",
        "bamboo_sapling",
        "twisting_vines",
        "weeping_vines",
        "kelp",
        "cave_vines",
    ];
    const TRIES: u32 = 1_000;
    // A hanging plant grows down, kelp into water.
    let spot = SPOT + IVec3::Y * 4;
    let growth: Value = serde_json::from_str(GROWTH).expect("growth.json");
    let mut wrong = BTreeMap::new();
    for plant in PLANTS {
        // By night the open sky gives 4.
        for (time, light) in [("noon", 15), ("midnight", 4)] {
            let (mut ticks, mut changes) = (0.0, 0.0);
            let (mut ours, mut tried) = (0.0, 0.0);
            for (before, row) in growth[plant][time].as_object().expect(plant) {
                let mut parts = before.split(" + ");
                let head = parts.next().expect("a head");
                let next = parts.next();
                // A bamboo shoot gets ready as it is planted.
                if head.contains("age_bit=false") {
                    continue;
                }
                // What has already grown into its next cell, or is as old as can be.
                if next.is_some_and(|next| next != "air" && !next.starts_with("water")) {
                    continue;
                }
                let seen = row[0].as_f64().expect("random ticks");
                if seen < 100.0 {
                    continue;
                }
                ticks += seen;
                changes += row[1]
                    .as_object()
                    .expect("changes")
                    .values()
                    .filter_map(Value::as_f64)
                    .sum::<f64>();
                let planted = named(head);
                let above = if plant == "kelp" { "water" } else { "air" };
                let mut rng = Mix(41);
                let mut field = Field::new();
                field.light = light;
                for _ in 0..TRIES {
                    put(&mut field, spot + IVec3::Y, above);
                    put(&mut field, spot - IVec3::Y, "air");
                    field.write(spot, planted);
                    let around = |field: &Field| {
                        [IVec3::ZERO, IVec3::Y, IVec3::NEG_Y].map(|at| field.block_at(spot + at))
                    };
                    let before = around(&field);
                    random_tick(&mut field, spot, planted, &mut rng);
                    ours += f64::from(u8::from(around(&field) != before));
                    tried += 1.0;
                }
            }
            if ticks == 0.0 {
                continue;
            }
            if !fits(ours, tried, changes / ticks, ticks) {
                wrong.insert(
                    format!("{plant}, {time}"),
                    format!("BDS {:.4}, ours {:.4}", changes / ticks, ours / tried),
                );
            }
        }
    }
    check(&wrong, GROWTH_DIFFERS);
}

/// The plants that stand alone on the field's grass and have room there.
#[test]
fn bone_meal_does_to_plants_what_it_does_on_bds() {
    const PLANTS: [(&str, &str); 24] = [
        ("torchflower_crop", "torchflower_crop[growth=0]"),
        ("pitcher_crop", "pitcher_crop[growth=0]"),
        ("oak_sapling, young", "oak_sapling"),
        ("spruce_sapling, young", "spruce_sapling"),
        ("birch_sapling, young", "birch_sapling"),
        ("jungle_sapling, young", "jungle_sapling"),
        ("acacia_sapling, young", "acacia_sapling"),
        ("cherry_sapling, young", "cherry_sapling"),
        ("nether_wart", "nether_wart"),
        ("sweet_berry_bush", "sweet_berry_bush"),
        ("cactus", "cactus"),
        ("bamboo_sapling", "bamboo_sapling"),
        ("sugar_cane", "reeds"),
        ("pink_petals", "pink_petals"),
        ("wildflowers", "wildflowers"),
        ("short_grass", "short_grass"),
        ("fern", "fern"),
        ("short_dry_grass", "short_dry_grass"),
        ("rose_bush", "rose_bush"),
        ("sunflower", "sunflower"),
        ("bush", "bush"),
        ("firefly_bush", "firefly_bush"),
        ("dandelion", "dandelion"),
        ("closed_eyeblossom", "closed_eyeblossom"),
    ];
    const TRIES: u32 = 1_000;
    let table: Value = serde_json::from_str(BONE_MEAL).expect("bone_meal.json");
    let mut wrong = BTreeMap::new();
    for (plant, block) in PLANTS {
        let row = &table[plant];
        let count = |key: &str| row[key].as_f64().expect(plant);
        // A click that did not arrive neither used the meal nor changed anything.
        let arrived = if count("used").max(count("changed")) == 0.0 {
            count("tries")
        } else {
            count("used").max(count("changed"))
        };
        let planted = named(block);
        let kind = registry().get_by_runtime_id(planted).and_then(kind);
        let mut rng = Mix(43);
        let (mut used, mut changed) = (0.0, 0.0);
        let mut became: BTreeMap<u32, f64> = BTreeMap::new();
        let mut field = Field::new();
        for _ in 0..TRIES {
            for up in 1..4 {
                put(&mut field, SPOT + IVec3::Y * up, "air");
            }
            field.write(SPOT, planted);
            // Crops and grass blocks are fed elsewhere; the rest is refused.
            let fed = kind.and_then(|kind| feed(&mut field, SPOT, planted, kind, &mut rng));
            used += f64::from(u8::from(fed == Some(true)));
            let now = field.block_at(SPOT).expect("a loaded cell");
            let grew = now != planted || field.block_at(SPOT + IVec3::Y) != Some(state("air", &[]));
            changed += f64::from(u8::from(grew));
            if now != planted {
                *became.entry(now).or_default() += 1.0;
            }
        }
        let tries = f64::from(TRIES);
        let mut faults = Vec::new();
        for (what, ours) in [("used", used), ("changed", changed)] {
            if !fits(ours, tries, count(what) / arrived, arrived) {
                faults.push(format!(
                    "{what}: BDS {:.3}, ours {:.3}",
                    count(what) / arrived,
                    ours / tries
                ));
            }
        }
        // What came of it, by the stage; the kinds of tall plants by their name alone.
        for (after, seen) in row["plant"].as_object().expect("what it became") {
            let share = seen.as_f64().expect("a count") / arrived;
            let block = after.split('[').next().expect("a name");
            let ours: f64 = became
                .iter()
                .filter(|&(&now, _)| {
                    let entry = registry().get_by_runtime_id(now).expect("a block");
                    let stage = after
                        .split(['[', ',', ']'])
                        .find_map(|pair| pair.strip_prefix("growth="))
                        .map(|stage| StateValue::Int(stage.parse().expect("a stage")));
                    entry.string_id.strip_prefix("minecraft:") == Some(block)
                        && (stage.is_none() || entry.state_value(now, "growth") == stage)
                })
                .map(|(_, count)| count)
                .sum();
            if !fits(ours, tries, share, arrived) {
                faults.push(format!("{after}: BDS {share:.3}, ours {:.3}", ours / tries));
            }
        }
        if !faults.is_empty() {
            wrong.insert(plant.to_owned(), faults.join("; "));
        }
    }
    check(&wrong, BONE_MEAL_DIFFERS);
}
