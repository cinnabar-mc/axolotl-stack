//! Monsters with a plan against BDS 1.26.51: how pillagers shoot
//! (`unastar-data/data/measured/mobs/crossbows.json`), what piglins do with
//! gold (`barter.json`) how long zombies stomp eggs (`clutches.json`) and
//! which blocks hoglins and piglins keep away from (`shuns.json`), made by `tools/bds-sweep/census_tables.py`.

use std::collections::{BTreeMap, HashSet};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use unastar_rules::ids::Enchantment;

use super::eggs::{clutch, nest};
use super::facets::{Arena, SURFACE, floor};
use super::nether::settled;
use super::raiders::{freeze, plain_weapon};
use crate::entity::components::{GameMode, Health, Velocity};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::barter::roll;
use crate::entity::mob::combat::melee::melee_attack;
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

type Stomped = (Option<i64>, Vec<String>);

#[derive(Deserialize)]
struct Clutches {
    /// `{mob: [[ticks from its coming within 1.2 blocks to the end of the
    /// eggs, how many there were before]]}`.
    eggs: BTreeMap<String, Vec<Stomped>>,
    blows: BTreeMap<String, Blow>,
}

#[derive(Deserialize)]
struct Blow {
    hits: u32,
    /// How high its villager is on the tick of the blow and the next five.
    up: Vec<f64>,
}

/// A zombie on its way over the eggs may tread on some; what is left goes at
/// once when it has stomped for long enough.
#[test]
fn eggs_are_stomped_as_long_as_on_bds() {
    let bds: Clutches = measured!("clutches.json");
    let mut wrong = Vec::new();
    for (kind, rounds) in bds.eggs {
        let mut ticks: Vec<i64> = rounds.iter().filter_map(|(ticks, _)| *ticks).collect();
        ticks.sort_unstable();
        let Some(&usual) = ticks.get(ticks.len() / 2) else {
            continue;
        };
        let mut a = nest("minecraft:sand", "four_egg", 18_000);
        let mob = a.adult(&format!("minecraft:{kind}"), at(6.5));
        a.world().entity_mut(mob).remove::<RandomStrollGoal>();
        let (mut near, mut gone) = (None, None);
        for tick in 0..1500 {
            a.ticks(1);
            let way = (a.feet(mob) - at(0.5)).with_y(0.0).length();
            // BDS's distances were told in fifths of a block.
            if near.is_none() && way < 1.3 {
                near = Some(tick);
            }
            if clutch(&mut a).is_none() {
                gone = Some(tick);
                break;
            }
        }
        let ours = gone.zip(near).map(|(gone, near)| gone - near);
        if ours.is_none_or(|ours| (ours - usual).abs() > 3) {
            wrong.push(format!("{kind}: {ours:?}, BDS {usual}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// One that shuns a block was near it for at most a fifth of the time on BDS,
/// any other for most of it: here every one that shuns it is soon 8 blocks
/// off, and the others, which do not stroll, stay.
#[test]
fn hoglins_and_piglins_shun_the_blocks_they_shun_on_bds() {
    type Near = BTreeMap<String, BTreeMap<String, Vec<f64>>>;
    let mut table: BTreeMap<String, Near> = measured!("shuns.json");
    let mut wrong = Vec::new();
    let mut shunned = 0;
    for (kind, blocks) in table.remove("near").unwrap() {
        for (block, near) in blocks {
            let shuns = near.iter().all(|share| *share < 0.2);
            shunned += usize::from(shuns);
            let mut a = floor(404, Difficulty::Normal, GameMode::Creative);
            a.move_player(FAR);
            let mob = settled(&mut a, &format!("minecraft:{kind}"), at(2.5));
            let name = block.trim_start_matches("an empty ").replace(' ', "_");
            a.set_block(IVec3::new(0, 64, 0), &format!("minecraft:{name}"));
            let fled = (0..200).any(|_| {
                a.ticks(1);
                a.feet(mob).distance(at(0.5)) >= 8.0
            });
            if fled != shuns {
                wrong.push(format!("{kind}, {block}: fled {fled}, BDS near {near:?}"));
            }
        }
    }
    assert_eq!(shunned, 7);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A husk's, a hoglin's and a zoglin's blow lift a villager alike.
#[test]
fn blows_throw_as_high_as_on_bds() {
    let bds: Clutches = measured!("clutches.json");
    assert_eq!(bds.blows.len(), 3);
    for (kind, blow) in bds.blows {
        assert!(blow.hits >= 40, "{kind}");
        let mut a = floor(405, Difficulty::Normal, GameMode::Creative);
        a.move_player(FAR);
        let prey = a.adult("minecraft:villager_v2", at(2.5));
        let mob = settled(&mut a, &format!("minecraft:{kind}"), at(0.5));
        freeze(&mut a, prey);
        let world = a.world();
        *world.get_mut::<Health>(prey).unwrap() = Health::new(10_000.0);
        world.get_mut::<Velocity>(prey).unwrap().0 = DVec3::ZERO;
        melee_attack(world, mob, prey);
        world.despawn(mob);
        for (tick, up) in blow.up.iter().enumerate() {
            let ours = a.feet(prey).y - SURFACE;
            assert!(
                (ours - up).abs() < 0.002,
                "{kind}, {tick}: {ours}, BDS {up}"
            );
            a.ticks(1);
        }
    }
}
