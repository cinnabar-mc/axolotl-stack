//! Horses, llamas and happy ghasts against what BDS 1.26.71 did many times over
//! (`testdata/bds-1.26.71-mounts.json`, docs/research/mounts-bds-1.26.71.md).
//! How they are driven is in `player_life::tests::riding::measured`.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, floor};
use crate::entity::components::{Age, GameMode, Health, MainInventory, PhysicsBody, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::components::MovementConfig;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::{self, Hit};
use crate::entity::mob::components::{KnockbackPower, RandomStrollGoal};
use crate::entity::mob::events::fire_event;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::life::happy_ghast::HappyGhast;
use crate::entity::mob::life::pets;
use crate::entity::mob::mounts::stats::{self, JumpStrength};
use crate::entity::mob::mounts::storage::{self, BODY_SLOT};
use crate::entity::mob::mounts::temper::Temper;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::{InLove, MateRequest, Persistent};
use crate::entity::mob::*;
use crate::entity::riding::{Boarding, mount, mount_of, riders_of};
use crate::item::enchant::enchantment_list;
use crate::world::rules::{Difficulty, GameRules};

const HERE: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// The temper it had, and whether the first ride tamed it.
type FirstRide = (i32, u8);

#[derive(Deserialize)]
struct Tempers {
    starts: Vec<i32>,
    first_ride: Vec<FirstRide>,
    throw_adds: Vec<i32>,
}

/// Food, the most health, health and temper before and after, how many were
/// eaten, riders.
type Meal = (String, f32, f32, f32, i32, i32, u8, usize);

/// Health, speed, jump, coat, marks, strength, the most health.
type Stats = (f32, f32, Option<f32>, i32, i32, i32, f32);

/// The armour, the damage and its cause, the health lost.
type Blow = (Option<String>, f32, String, f32);

#[derive(Deserialize)]
struct Trap {
    skeletons: u32,
    thrown: Vec<f64>,
    bows: BTreeMap<String, u32>,
    helmets: BTreeMap<String, u32>,
    sprung: Vec<(f64, bool)>,
}

#[derive(Deserialize)]
struct Lost {
    fastest: f64,
    came_back: bool,
}

#[derive(Deserialize)]
struct Measured {
    temper: BTreeMap<String, Tempers>,
    fed: Vec<Meal>,
    young: BTreeMap<String, Vec<(Stats, Stats, Stats)>>,
    eggs: BTreeMap<String, Vec<(Stats, Stats)>>,
    trap: Trap,
    armour: BTreeMap<String, Vec<Blow>>,
    heals: BTreeMap<String, Vec<(f64, Vec<u64>)>>,
    lost: BTreeMap<String, Lost>,
}

fn measured() -> Measured {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-mounts.json"))
        .expect("the table reads")
}

fn field(seed: u64) -> Arena {
    let mut a = floor(seed, Difficulty::Normal, GameMode::Survival);
    let player = a.player;
    let uuid = crate::entity::components::PlayerUuid(uuid::Uuid::from_u128(0xb13));
    a.world().entity_mut(player).insert(uuid);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a.move_player(HERE + DVec3::X * 2.0);
    a
}

fn spawn(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let parsed: ActorReference = reference.parse().unwrap();
    let mob = spawn_mob_as(world, &parsed, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{reference}: {error}"));
    apply_pending_definitions(world);
    world.entity_mut(mob).remove::<RandomStrollGoal>();
    mob
}

/// The mean and the standard deviation of `values`.
fn spread(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let square = values.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
    (mean, square.sqrt())
}

// ----- taming -----

/// `tamemount`, `behavior.run_around_like_crazy`: a wild mount starts with any
/// temper of its range, carries a player for 60 ticks, then a roll below its
/// temper tames it, and any other adds 5 to it.
///
/// BDS's 252 first rides are judged by our rule: each tames with temper / most.
/// A rule with half or twice the chance is off by more than ten deviations.
#[test]
fn wild_mounts_are_tamed_as_on_bds() {
    let measured = measured();
    assert_eq!(measured.temper.len(), 6);
    let (mut expected, mut variance, mut tamed, mut twice) = (0.0, 0.0, 0.0, 0.0);
    for (kind, bds) in &measured.temper {
        assert_eq!(bds.throw_adds, [5], "{kind}");
        let identifier = format!("minecraft:{kind}");
        let mut a = field(40);
        let wild = spawn(
            &mut a,
            &format!("{identifier}<minecraft:spawn_adult>"),
            HERE,
        );
        let config = a
            .world()
            .get::<components::TamemountConfig>(wild)
            .unwrap_or_else(|| panic!("{kind} is wild"))
            .clone();
        a.world().despawn(wild);
        let most = f64::from(config.max_temper);
        // A draw of the range: neither end is passed, and the middle is its.
        assert!(
            bds.starts
                .iter()
                .all(|at| (0..=config.max_temper).contains(at))
        );
        let starts: Vec<f64> = bds.starts.iter().map(|at| f64::from(*at) / most).collect();
        let (mean, _) = spread(&starts);
        let error = 0.289 / (starts.len() as f64).sqrt();
        assert!((mean - 0.5).abs() < 4.0 * error, "{kind}: {mean}");
        for (temper, first) in &bds.first_ride {
            let chance = f64::from(*temper) / most;
            expected += chance;
            variance += chance * (1.0 - chance);
            twice += (2.0 * chance).min(1.0);
            tamed += f64::from(*first);
        }

        // Ours: a mount without temper throws its rider on the 60th tick.
        let player = a.player;
        let mob = spawn(
            &mut a,
            &format!("{identifier}<minecraft:spawn_adult>"),
            HERE,
        );
        for (temper, tames) in [(0, false), (config.max_temper, true)] {
            a.world().entity_mut(mob).insert(Temper(temper));
            let feet = a.feet(mob);
            a.move_player(feet + DVec3::X * 1.5);
            mount(a.world(), player, mob, Boarding::Asked).unwrap();
            let mut ticks = 0;
            while mount_of(a.world(), player).is_some() && !pets::is_tamed(a.world(), mob) {
                a.ticks(1);
                ticks += 1;
                assert!(ticks < 70, "{kind} never makes up its mind");
            }
            assert!((60..=61).contains(&ticks), "{kind}: {ticks} ticks");
            assert_eq!(pets::is_tamed(a.world(), mob), tames, "{kind}");
            if !tames {
                assert_eq!(a.world().get::<Temper>(mob), Some(&Temper(5)), "{kind}");
            }
            a.ticks(3);
        }
    }
    let deviation = f64::sqrt(variance);
    assert!(
        (tamed - expected).abs() < 3.5 * deviation,
        "{tamed} of {expected}"
    );
    assert!(
        (twice - tamed) > 7.0 * deviation,
        "the sample tells twice as many"
    );
}

/// `tamemount` `feed_items`, `healable`: food heals a hurt mount and leaves its
/// temper alone; one that is well gets calmer with each bite, also beyond its
/// highest temper; what does neither is not eaten.
#[test]
fn wild_mounts_eat_as_on_bds() {
    let meals = measured().fed;
    assert_eq!(meals.len(), 54);
    let mut healed = 0;
    for (what, most, before, after, temper, then, used, riders) in meals {
        let (kind, food) = match what.split_once(' ') {
            Some((kind, "hay")) => (kind, "minecraft:hay_block".to_owned()),
            Some((kind, food)) => (kind, format!("minecraft:{food}")),
            None => (what.as_str(), "minecraft:red_mushroom".to_owned()),
        };
        let mut a = field(41);
        let mob = spawn(
            &mut a,
            &format!("minecraft:{kind}<minecraft:spawn_adult>"),
            HERE,
        );
        let world = a.world();
        world.entity_mut(mob).insert((
            Temper(temper),
            Health {
                current: before,
                max: most,
            },
        ));
        a.hold(&food, 10);
        a.interact(mob);
        let world = a.world();
        let health = world.get::<Health>(mob).unwrap().current;
        let theirs = world.get::<Temper>(mob).unwrap().0;
        let sat = riders_of(world, mob).len();
        let player = a.player;
        let left = a
            .world()
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .item(0)
            .unwrap()
            .count;
        assert_eq!(
            (health, theirs, 10 - left, sat),
            (after, then, used, riders),
            "{what} at {before} of {most}, temper {temper}"
        );
        healed += u32::from(after > before);
    }
    assert!(healed >= 12, "{healed} hurt ones");

    let mut a = field(42);
    let horse = spawn(&mut a, "minecraft:horse<minecraft:spawn_adult>", HERE);
    a.world().entity_mut(horse).insert(Temper(99));
    a.hold("minecraft:wheat", 5);
    for _ in 0..3 {
        a.interact(horse);
        a.ticks(1);
    }
    assert_eq!(a.world().get::<Temper>(horse), Some(&Temper(108)));
}

// ----- young -----

const RANGES: [(&str, f32, f32); 3] = [
    ("health", 15.0, 30.0),
    ("speed", 0.1125, 0.3375),
    ("jump", 0.4, 1.0),
];

fn stat(stats: &Stats, which: usize) -> f32 {
    [stats.0, stats.1, stats.2.unwrap_or(0.0)][which]
}

/// How far off its parents' mean a young one is, in shares of what the rule
/// lets it be off by (0.5 at most).
fn off(a: f32, b: f32, young: f32, (low, high): (f32, f32)) -> f64 {
    f64::from((young - (a + b) / 2.0) / ((a - b).abs() + 0.3 * (high - low)))
}

/// `offspring`: 196 foals of horses, 56 mules, 56 donkeys and 168 crias. Each
/// stat of `parent_centric_attribute_blending` lies around the parents' mean as
/// three rolls spread it; a mule has the mean of its parents' and its own speed
/// and jump, or its own, by which parent asked.
#[test]
fn the_young_take_after_their_parents_as_on_bds() {
    let measured = measured();
    let mut rng = StdRng::seed_from_u64(43);
    for (pair, stats) in [
        ("horse horse", vec![0, 1, 2]),
        ("horse donkey", vec![0]),
        ("donkey donkey", vec![0]),
        ("llama llama", vec![0]),
    ] {
        let young = &measured.young[pair];
        assert!(young.len() >= 56, "{pair}: {}", young.len());
        for which in stats {
            let (name, low, high) = RANGES[which];
            let mut bds = Vec::new();
            let mut ours = Vec::new();
            for (a, b, child) in young {
                let (a, b) = (stat(a, which), stat(b, which));
                bds.push(off(a, b, stat(child, which), (low, high)));
                for _ in 0..50 {
                    let child = stats::blend([a, b], (low, high), &mut rng);
                    ours.push(off(a, b, child, (low, high)));
                }
            }
            assert!(bds.iter().all(|off| off.abs() <= 0.5), "{pair} {name}");
            let ((bds_mean, bds_sd), (mean, sd)) = (spread(&bds), spread(&ours));
            let n = bds.len() as f64;
            assert!(
                (bds_mean - mean).abs() < 4.0 * sd / n.sqrt(),
                "{pair} {name}: mean {mean}, BDS {bds_mean}"
            );
            // One roll instead of three would spread them 1.7 times as far.
            assert!(
                (bds_sd - sd).abs() < 4.0 * sd / (2.0 * n).sqrt(),
                "{pair} {name}: spread {sd}, BDS {bds_sd}"
            );
        }
    }

    let (mut mean, mut own) = (0, 0);
    for (a, b, mule) in &measured.young["horse donkey"] {
        for (which, fixed) in [(1, 0.175), (2, 0.5)] {
            let third = (stat(a, which) + stat(b, which) + fixed) / 3.0;
            let has = stat(mule, which);
            if (has - fixed).abs() < 2.0e-5 {
                own += 1;
            } else {
                assert!((has - third).abs() < 2.0e-5, "{has}, not {third}");
                mean += 1;
            }
        }
    }
    assert_eq!(mean + own, 112);
    assert!((30..=82).contains(&own), "either parent asks: {own}");
}

fn love(a: &mut Arena, first: Entity, second: Entity) -> Entity {
    let world = a.world();
    for parent in [first, second] {
        world.entity_mut(parent).insert(InLove {
            until_tick: u64::MAX,
            player: None,
        });
    }
    world
        .resource_mut::<Messages<MateRequest>>()
        .write(MateRequest {
            a: first,
            b: second,
        });
    a.ticks(1);
    let world = a.world();
    let mut all = world.query_filtered::<Entity, With<MobKind>>();
    let born: Vec<Entity> = all
        .iter(world)
        .filter(|mob| ![first, second].contains(mob))
        .collect();
    assert_eq!(born.len(), 1);
    born[0]
}

/// The same through our birth: a mule by its horse and by its donkey, and a
/// foal that is born with its parents' mixed health under a most of its own.
#[test]
fn a_mule_and_a_foal_are_born_as_on_bds() {
    let mut a = field(44);
    let [horse, donkey] = ["horse", "donkey"].map(|kind| {
        let reference = format!("minecraft:{kind}<minecraft:spawn_tame_adult>");
        let mob = spawn(&mut a, &reference, HERE);
        a.world().entity_mut(mob).remove::<MobBrain>();
        mob
    });
    let mut entity = a.world().entity_mut(horse);
    entity.insert(MovementConfig { value: 0.3 });
    stats::set_jump_strength(&mut entity, 0.8);
    let of = |a: &mut Arena, mob| {
        let world = a.world();
        let speed = world.get::<MovementConfig>(mob).unwrap().value;
        (speed, world.get::<JumpStrength>(mob).unwrap().0)
    };
    let mule = love(&mut a, horse, donkey);
    assert_eq!(of(&mut a, mule), (0.175, 0.5), "by the horse's rule");
    a.world().despawn(mule);
    let mule = love(&mut a, donkey, horse);
    let (speed, jump) = of(&mut a, mule);
    assert!(
        (speed - (0.3 + 0.175 + 0.175) / 3.0).abs() < 1.0e-6,
        "{speed}"
    );
    assert!((jump - (0.8 + 0.5 + 0.5) / 3.0).abs() < 1.0e-6, "{jump}");
    // It keeps them over a restart, though its definition has other ones.
    let world = a.world();
    let record = encode_for_tests(world, mule);
    world.despawn(mule);
    let mule = restore_mob(world, &record).unwrap();
    assert_eq!(of(&mut a, mule), (speed, jump));
    a.world().despawn(mule);

    // On BDS too the most is a whole number and what the foal has is not.
    let foals = &measured().young["horse horse"];
    let whole = |health: f32| health.fract() == 0.0;
    assert!(foals.iter().all(|(_, _, foal)| whole(foal.6)));
    assert!(foals.iter().filter(|(_, _, foal)| whole(foal.0)).count() < 3);
    let mut hurt = 0;
    for _ in 0..40 {
        let mare = spawn(&mut a, "minecraft:horse<minecraft:spawn_tame_adult>", HERE);
        a.world().entity_mut(mare).remove::<MobBrain>();
        a.world().despawn(donkey);
        let foal = love(&mut a, mare, horse);
        let health = a.world().get::<Health>(foal).unwrap().clone();
        assert!(whole(health.max) && (15.0..=30.0).contains(&health.max));
        assert!(health.current <= health.max && health.current >= 15.0);
        hurt += u32::from(health.current < health.max);
        a.world().despawn(foal);
        a.world().despawn(mare);
    }
    assert!((8..=34).contains(&hurt), "{hurt} of 40 are born hurt");
}

/// `minecraft:strength`, `offspring`: a cria is as strong as one of its
/// parents, and now and then one stronger (9 of BDS's 288).
#[test]
fn a_cria_is_as_strong_as_a_parent_as_on_bds() {
    use jolyne::valentine::actor_data_i_ds as ids;

    use crate::entity::definition::metadata::EntityMetadata;

    let measured = measured();
    let (mut stronger, mut all, mut weaker, mut uneven) = (0, 0, 0, 0);
    let pairs = measured.young["llama llama"]
        .iter()
        .map(|(a, b, c)| (a.5, b.5, c.5));
    let eggs = measured.eggs["llama"].iter().map(|(a, c)| (a.5, a.5, c.5));
    for (a, b, cria) in pairs.chain(eggs) {
        assert!([a, b, a + 1, b + 1].contains(&cria), "{a} and {b}: {cria}");
        all += 1;
        if a != b && (a - b).abs() > 1 {
            uneven += 1;
            weaker += u32::from(cria == a.min(b));
        }
        stronger += u32::from(cria > a.max(b));
    }
    assert_eq!(all, 288);
    // 0.03 of them: 8.6, give or take 2.9.
    assert!((1..=18).contains(&stronger), "{stronger}");
    assert!(
        uneven >= 20 && weaker * 4 > uneven && weaker * 4 < 3 * uneven,
        "{weaker} of {uneven}"
    );

    let mut a = field(45);
    let [weak, strong] = [1, 4].map(|strength| {
        let llama = spawn(&mut a, "minecraft:llama<minecraft:spawn_adult>", HERE);
        let mut entity = a.world().entity_mut(llama);
        entity.remove::<MobBrain>();
        let mut metadata = entity.get_mut::<EntityMetadata>().unwrap();
        metadata.set_int(ids::STRENGTH, strength);
        llama
    });
    let mut tally = BTreeMap::new();
    for _ in 0..300 {
        let cria = love(&mut a, weak, strong);
        let world = a.world();
        let metadata = world.get::<EntityMetadata>(cria).unwrap();
        let strength = components::variant::appearance_id(metadata, ids::STRENGTH).unwrap();
        *tally.entry(strength).or_insert(0) += 1;
        world.despawn(cria);
    }
    let count = |strength| tally.get(&strength).copied().unwrap_or(0);
    assert_eq!(count(3), 0, "{tally:?}");
    assert!(
        (110..=180).contains(&count(1)) && (110..=180).contains(&count(4)),
        "{tally:?}"
    );
    assert!((1..=24).contains(&(count(2) + count(5))), "{tally:?}");
}

// ----- the trap -----

/// `behavior.skeleton_horse_trap`: a player whose eyes are within ten blocks
/// springs it, the trap makes room for four horsemen thrown apart from one
/// spot, and their bows and the iron helmets they are given are enchanted.
///
/// The enchantments are compared as shares of all skeletons, by the levels that
/// tell how much is spent on them.
#[test]
fn a_trap_springs_as_on_bds() {
    let bds = measured().trap;
    for (distance, springs) in &bds.sprung {
        let mut a = field(46);
        spawn(&mut a, "minecraft:skeleton_horse<minecraft:set_trap>", HERE);
        a.move_player(HERE + DVec3::X * *distance);
        a.ticks(3);
        let world = a.world();
        let mut skeletons = world.query::<&MobEquipment>();
        let count = skeletons.iter(world).count();
        assert_eq!(
            count,
            if *springs { 4 } else { 0 },
            "{distance} blocks away"
        );
    }
    assert_eq!(bds.sprung.len(), 9);

    let (_, thrown) = spread(&bds.thrown);
    assert!(
        (thrown - 0.5).abs() < 4.0 * 0.5 / (2.0 * bds.thrown.len() as f64).sqrt(),
        "{thrown}"
    );

    let mut bows: BTreeMap<String, u32> = BTreeMap::new();
    let mut helmets: BTreeMap<String, u32> = BTreeMap::new();
    let traps = 100;
    for seed in 0..traps {
        let mut a = field(1000 + seed);
        let trap = spawn(&mut a, "minecraft:skeleton_horse<minecraft:set_trap>", HERE);
        a.ticks(1);
        let world = a.world();
        assert!(world.get_entity(trap).is_err(), "the trap itself is gone");
        let mut skeletons = world.query::<&MobEquipment>();
        for gear in skeletons.iter(world) {
            let bow = enchantment_list(gear.get(GearSlot::Mainhand));
            let head = gear.get(GearSlot::Head);
            assert!(!bow.is_empty() && !head.is_empty());
            *bows.entry(format!("{} on one", bow.len())).or_default() += 1;
            for one in &bow {
                *bows
                    .entry(format!("{} {}", one.enchantment.id(), one.level))
                    .or_default() += 1;
            }
            if head.item_id() == "minecraft:iron_helmet" && gear.get(GearSlot::Chest).is_empty() {
                let list = enchantment_list(head);
                *helmets.entry(format!("{} on one", list.len())).or_default() += 1;
            }
        }
    }
    let ours = 4.0 * traps as f64;
    let theirs = f64::from(bds.skeletons);
    // Unbreaking, power and punch, by level: a level spent that is off by three
    // moves power II or punch by more than this.
    for key in [
        "17 1", "17 2", "17 3", "19 1", "19 2", "19 3", "20 1", "1 on one",
    ] {
        let share = f64::from(bows.get(key).copied().unwrap_or(0)) / ours;
        let bds_share = f64::from(bds.bows.get(key).copied().unwrap_or(0)) / theirs;
        let error = (share.max(0.01) * (1.0 - share) * (1.0 / ours + 1.0 / theirs)).sqrt();
        assert!(
            (share - bds_share).abs() < 3.5 * error,
            "bows {key}: {share}, BDS {bds_share}"
        );
    }
    assert!(!bds.helmets.contains_key("0 on one") && !helmets.contains_key("0 on one"));
}

// ----- armour -----

/// `equippable`: what each horse armour leaves of two blows and of a fall.
#[test]
fn horse_armour_takes_what_it_does_on_bds() {
    let mut worn = 0;
    for (kind, blows) in measured().armour {
        for (armour, damage, cause, lost) in blows {
            let mut a = field(47);
            let horse = spawn(
                &mut a,
                &format!("minecraft:{kind}<minecraft:spawn_tame_adult>"),
                HERE,
            );
            let world = a.world();
            world.entity_mut(horse).insert(Health::new(30.0));
            if let Some(armour) = &armour {
                let armour = format!("minecraft:{armour}");
                let stack = crate::server::game::world_stack(world, &armour, 1).unwrap();
                assert!(storage::equip(world, horse, BODY_SLOT, stack));
                worn += 1;
            }
            let blow = Hit {
                damage,
                cause: if cause == "fall" {
                    ActorDamageCause::Fall
                } else {
                    ActorDamageCause::EntityAttack
                },
                attacker: None,
                by_player: false,
                knockback_from: None,
                knockback_power: KnockbackPower::DEFAULT,
            };
            let ours = combat::hurt_mob(world, horse, blow);
            assert!(
                (ours - lost).abs() < 2.0e-3,
                "{kind} in {armour:?}, {damage} by {cause}: {ours}, BDS {lost}"
            );
        }
    }
    assert_eq!(worn, 36);
}

// ----- the happy ghast -----

/// A hurt happy ghast held at a height heals when BDS's did: by its own age,
/// every 600 ticks, and every 20 among the clouds, under a roof too.
#[test]
fn hurt_happy_ghasts_heal_as_on_bds() {
    let mut heights = 0;
    for (scene, held) in measured().heals {
        // Rain is `life::happy_ghast`'s own question to the sky.
        if scene.contains("rain") {
            continue;
        }
        let event = if scene.contains("baby") {
            "spawn_baby"
        } else {
            "spawn_adult"
        };
        for (height, heals) in held {
            let mut a = field(48);
            a.ticks(7);
            let feet = HERE.with_y(height);
            let ghast = spawn(
                &mut a,
                &format!("minecraft:happy_ghast<minecraft:{event}>"),
                feet,
            );
            a.set_block(IVec3::new(0, height as i32 + 8, 0), "minecraft:stone");
            let world = a.world();
            world
                .entity_mut(ghast)
                .remove::<MobBrain>()
                .insert(Persistent);
            assert!(world.get::<HappyGhast>(ghast).is_some());
            assert_eq!(world.get::<Age>(ghast).unwrap().0, 0);
            world.get_mut::<Health>(ghast).unwrap().current = 8.0;
            let mut ours = Vec::new();
            for tick in 1..=600u64 {
                let world = a.world();
                world.get_mut::<Position>(ghast).unwrap().0 = feet;
                let before = world.get::<Health>(ghast).unwrap().current;
                a.ticks(1);
                if a.world().get::<Health>(ghast).unwrap().current > before {
                    ours.push(tick);
                }
                if ours.len() == heals.len() {
                    break;
                }
            }
            let near = ours
                .iter()
                .zip(&heals)
                .all(|(ours, bds)| ours.abs_diff(*bds) <= 1);
            assert!(
                near && ours.len() == heals.len(),
                "{scene} at {height}: {ours:?}, BDS {heals:?}"
            );
            heights += 1;
        }
    }
    assert_eq!(heights, 13);
    let top = |a: &mut Arena, mob| a.world().get::<PhysicsBody>(mob).unwrap().height;
    let mut a = field(49);
    let ghast = spawn(&mut a, "minecraft:happy_ghast<minecraft:spawn_adult>", HERE);
    assert_eq!(
        top(&mut a, ghast),
        4.0,
        "so its top is among the clouds from 188 on"
    );
}

// ----- caravans -----

/// `behavior.follow_caravan`: a follower far behind its llama comes after it,
/// from more than 26 blocks three times a fifth faster.
#[test]
fn a_llama_catches_up_with_its_caravan_as_on_bds() {
    use crate::entity::mob::leash::attach;

    let mut compared = 0;
    let mut steady = Vec::new();
    for (behind, bds) in measured().lost {
        let behind: f64 = behind.parse().unwrap();
        // From 45 blocks BDS's does not come: it finds no way that long.
        if !(20.0..=30.0).contains(&behind) {
            continue;
        }
        let mut a =
            super::facets::arena_of(50, Difficulty::Normal, GameMode::Creative, 2, |_| None);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let ahead = HERE + DVec3::X * 14.0;
        a.move_player(ahead);
        let [first, second] = [ahead, ahead - DVec3::X * 4.0]
            .map(|feet| spawn(&mut a, "minecraft:llama<minecraft:spawn_adult>", feet));
        let player = a.player;
        a.world().entity_mut(first).remove::<MobBrain>();
        assert!(attach(a.world(), first, player));
        a.ticks(60);
        assert!(a.world().get::<ai::caravan::CaravanHead>(second).is_some());
        a.world().get_mut::<Position>(second).unwrap().0 = ahead - DVec3::X * behind;
        let mut fastest = 0.0f64;
        for _ in 0..120 {
            let before = a.feet(second);
            a.ticks(1);
            fastest = fastest.max(a.feet(second).x - before.x);
        }
        assert!(
            bds.came_back && a.feet(second).distance(ahead) < 4.0,
            "{behind}"
        );
        steady.push((behind, fastest, bds.fastest));
        assert!(
            (fastest - bds.fastest).abs() < 0.06 * bds.fastest,
            "{behind}: {fastest}, BDS {}",
            bds.fastest
        );
        compared += 1;
    }
    assert_eq!(compared, 3, "{steady:?}");
}

/// A row fires no event of its own, and a llama that left one is angered by a
/// hit again (3 of 3 on BDS).
#[test]
fn a_llama_that_left_a_caravan_spits_again() {
    use crate::entity::mob::components::RangedAttackGoal;
    use crate::entity::mob::leash::{attach, release};

    let mut a = field(51);
    let [first, second] = [HERE, HERE - DVec3::X * 3.0]
        .map(|feet| spawn(&mut a, "minecraft:llama<minecraft:spawn_adult>", feet));
    let player = a.player;
    assert!(attach(a.world(), first, player));
    a.ticks(60);
    assert!(a.world().get::<ai::caravan::InCaravan>(second).is_some());
    release(a.world(), first, Some(player));
    a.ticks(5);
    assert!(a.world().get::<ai::caravan::InCaravan>(second).is_none());
    let blow = Hit {
        damage: 1.0,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(player),
        by_player: true,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), second, blow);
    a.ticks(3);
    assert!(a.world().get::<RangedAttackGoal>(second).is_some(), "angry");
    // Nothing else depends on the events the packs name.
    let kind = a.world().get::<MobKind>(second).unwrap().0.clone();
    let join = kind.events.event("minecraft:join_caravan");
    assert!(join.is_some_and(|join| fire_event(a.world(), second, &join, None).is_ok()));
}
