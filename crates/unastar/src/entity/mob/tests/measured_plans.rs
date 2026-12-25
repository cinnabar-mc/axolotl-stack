//! Monsters with a plan against BDS 1.26.51: how pillagers shoot
//! (`unastar-data/data/measured/mobs/crossbows.json`) and what piglins do with
//! gold (`barter.json`), made by `tools/bds-sweep/census_tables.py`.

use std::collections::{BTreeMap, HashSet};

use bevy_ecs::prelude::*;
use glam::DVec3;
use serde::Deserialize;
use unastar_rules::ids::Enchantment;

use super::facets::{Arena, SURFACE, floor};
use super::raiders::{freeze, plain_weapon};
use crate::entity::components::{GameMode, Health};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::barter::roll;
use crate::entity::mob::components::{EnvironmentSensorConfig, RandomStrollGoal};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::projectile::ProjectileFlight;
use crate::entity::spawn_item_drop;
use crate::item::enchant::with_enchantments;
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

macro_rules! measured {
    ($file:literal) => {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/",
            $file
        )))
        .expect($file)
    };
}

fn at(x: f64) -> DVec3 {
    DVec3::new(x, SURFACE, 0.5)
}

const FAR: DVec3 = DVec3::new(-14.5, SURFACE, -14.5);

fn arrows(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<(Entity, &MobKind), With<ProjectileFlight>>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == "minecraft:arrow")
        .map(|(arrow, _)| arrow)
        .collect()
}

#[derive(Deserialize)]
struct Shooting {
    between: Vec<u64>,
    hits: BTreeMap<String, u32>,
}

/// The ticks a pillager that stands `far` blocks from an iron golem shoots at.
fn shots(far: f64, enchantment: Option<(Enchantment, u8)>) -> Vec<u64> {
    let mut a = floor(401, Difficulty::Normal, GameMode::Creative);
    a.move_player(FAR);
    let prey = a.adult("minecraft:iron_golem", at(0.5 + far));
    let mob = a.adult("minecraft:pillager", at(0.5));
    plain_weapon(&mut a, mob);
    let world = a.world();
    *world.get_mut::<Health>(prey).unwrap() = Health::new(10_000.0);
    let mut gear = world.get_mut::<MobEquipment>(mob).unwrap();
    let plain = gear.get(GearSlot::Mainhand).clone();
    gear.set(
        GearSlot::Mainhand,
        with_enchantments(&plain, enchantment),
        false,
    );
    freeze(&mut a, mob);
    freeze(&mut a, prey);
    let (mut seen, mut shots) = (HashSet::new(), Vec::new());
    for tick in 1..=400 {
        a.ticks(1);
        for arrow in arrows(&mut a) {
            if seen.insert(arrow) {
                shots.push(tick);
            }
        }
    }
    shots
}

#[test]
fn pillagers_shoot_as_often_and_as_far_as_on_bds() {
    let mut table: BTreeMap<String, BTreeMap<String, Shooting>> = measured!("crossbows.json");
    let mut checked = 0;
    let mut wrong = Vec::new();
    for (scene, bds) in table.remove("crossbows").unwrap() {
        let [kind, far, with] = scene.split(", ").collect::<Vec<_>>()[..] else {
            panic!("{scene}");
        };
        // An arrow over 3 blocks hits before a script sees it.
        if kind != "pillager" || far == "3 blocks" {
            continue;
        }
        let far: f64 = far.trim_end_matches(" blocks").parse().unwrap();
        let enchantment = match with {
            "plain" => None,
            "multishot" => Some((Enchantment::Multishot, 1)),
            "piercing 4" => Some((Enchantment::Piercing, 4)),
            quick => {
                let level = quick.trim_start_matches("quick charge ").parse().unwrap();
                Some((Enchantment::QuickCharge, level))
            }
        };
        let ours = shots(far, enchantment);
        let between: HashSet<u64> = ours.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let expected: HashSet<u64> = bds.between.iter().copied().collect();
        if ours.is_empty() != bds.hits.is_empty() || between != expected {
            wrong.push(format!("{scene}: {ours:?}, BDS every {:?}", bds.between));
        }
        checked += 1;
    }
    assert!(checked >= 9, "{checked}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[derive(Deserialize)]
struct Barter {
    /// `{ticks from the taking to the goods: trades}`.
    ticks: BTreeMap<u64, u32>,
    /// `{item: {how many: trades}}`.
    goods: BTreeMap<String, BTreeMap<u8, u32>>,
}

/// Every good comes as often as ours within four standard deviations, and in
/// stacks that ours gives too.
#[test]
fn piglins_give_what_they_give_on_bds() {
    let bds: Barter = measured!("barter.json");
    let trades: u32 = bds.ticks.values().sum();
    let mut a = floor(402, Difficulty::Normal, GameMode::Creative);
    let mut ours: BTreeMap<String, BTreeMap<u8, u32>> = BTreeMap::new();
    let rolls = 20 * trades;
    for _ in 0..rolls {
        for stack in roll(a.world(), "entities/piglin_barter") {
            let item = stack.item_id().trim_start_matches("minecraft:").to_owned();
            *ours
                .entry(item)
                .or_default()
                .entry(stack.count)
                .or_default() += 1;
        }
    }
    let items: HashSet<&String> = bds.goods.keys().chain(ours.keys()).collect();
    let mut wrong = Vec::new();
    for item in items {
        let (Some(theirs), Some(mine)) = (bds.goods.get(item), ours.get(item)) else {
            wrong.push(format!("{item} is given by one of the two only"));
            continue;
        };
        let share = f64::from(mine.values().sum::<u32>()) / f64::from(rolls);
        let expected = share * f64::from(trades);
        let seen = f64::from(theirs.values().sum::<u32>());
        if (seen - expected).abs() > 4.0 * (expected * (1.0 - share)).sqrt() + 1.0 {
            wrong.push(format!("{item}: {seen} of {trades}, ours {expected:.1}"));
        }
        for count in theirs.keys().filter(|count| !mine.contains_key(count)) {
            wrong.push(format!("{item}: never {count} of ours"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The goods lie there as many ticks after the ingot is gone as on BDS.
#[test]
fn a_piglin_looks_at_an_ingot_as_long_as_on_bds() {
    let bds: Barter = measured!("barter.json");
    let mut a = floor(403, Difficulty::Normal, GameMode::Creative);
    a.move_player(FAR);
    let piglin = a.adult("minecraft:piglin", at(0.5));
    let world = a.world();
    world
        .entity_mut(piglin)
        .remove::<(EnvironmentSensorConfig, RandomStrollGoal)>();
    let ingot = world_stack(world, "minecraft:gold_ingot", 1).unwrap();
    let gold = spawn_item_drop(world, at(0.5), ingot, None).unwrap();
    let taken = (1..100)
        .find(|_| {
            a.ticks(1);
            a.world().get_entity(gold).is_err()
        })
        .expect("it took the ingot");
    assert!(taken < 60, "{taken}");
    let given = (1..200)
        .find(|_| {
            a.ticks(1);
            !a.take_drops().is_empty()
        })
        .expect("it gave something");
    assert_eq!(bds.ticks.keys().copied().collect::<Vec<_>>(), [given]);
}
