//! Driven mounts against BDS 1.26.71, tick by tick
//! (`mob/testdata/bds-1.26.71-mounts.json`, docs/research/mounts-bds-1.26.71.md).

use serde_json::Value;

use super::ghasts;
use super::horses::{field, keys, saddle};
use super::*;
use crate::entity::components::{ActiveEffect, EffectType, Rotation, Velocity};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::effects::give;
use crate::entity::mob::derive_entity;
use crate::entity::mob::mounts::stats;

fn table(name: &str) -> Vec<(String, Value)> {
    let text = include_str!("../../../mob/testdata/bds-1.26.71-mounts.json");
    let table: Value = serde_json::from_str(text).expect("the table reads");
    let rows = table[name].as_object().expect("a table by names");
    rows.iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn numbers(value: &Value) -> Vec<f64> {
    let list = value.as_array().expect("a list");
    list.iter().map(|one| one.as_f64().unwrap()).collect()
}

/// The block `name` as it is placed by itself.
fn state(name: &str) -> u32 {
    let id = BlockRegistry::vanilla().default_state_id_by_name(name);
    id.unwrap_or_else(|| panic!("no block {name}"))
}

/// A saddled grown mount of `kind` with the driver on it and this speed.
fn driven(h: &mut Harness, kind: &str, speed: Option<f64>) -> Entity {
    let event = match kind {
        "skeleton_horse" => "minecraft:spring_trap",
        "camel" => "minecraft:spawn_adult",
        "camel_husk" => "minecraft:entity_spawned",
        _ => "minecraft:spawn_tame_adult",
    };
    let reference = format!("minecraft:{kind}<{event}>").parse().unwrap();
    let world = h.world();
    let mount = spawn_mob_as(world, &reference, PIG, 0.0, SpawnCause::Spawned).unwrap();
    let mut entity = world.entity_mut(mount);
    entity.remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    if let Some(speed) = speed {
        entity.insert(MovementConfig {
            value: speed as f32,
        });
        derive_entity(world, mount);
    }
    h.ticks(2);
    if kind != "skeleton_horse" {
        saddle(h, mount);
    }
    mounted(h, mount);
    h.route(keys((0.0, 0.0), &[]));
    h.tick();
    mount
}

fn vector(key: &str) -> (f32, f32) {
    match key {
        "F" => (0.0, 1.0),
        "B" => (0.0, -1.0),
        "L" => (1.0, 0.0),
        "FL" => (1.0, 1.0),
        "BR" => (-1.0, -1.0),
        other => panic!("no key {other}"),
    }
}

/// How far the mount moves in each of `ticks`, the key held for the first
/// `held`.
fn pushes(h: &mut Harness, mount: Entity, key: &str, held: usize, ticks: usize) -> Vec<DVec3> {
    (0..ticks)
        .map(|tick| {
            let before = feet_of(h, mount);
            let keys_now = if tick < held { vector(key) } else { (0.0, 0.0) };
            h.route(keys(keys_now, &[]));
            h.tick();
            feet_of(h, mount) - before
        })
        .collect()
}

/// `input_ground_controlled`, `behavior.player_ride_tamed`: every key and two
/// pairs, held for 14 ticks and let go for 12, on seven kinds of mounts, the
/// horse at three speeds. A share or a speed two percent off fails.
#[test]
fn the_keys_move_every_mount_as_on_bds() {
    let mut kinds = 0;
    for (name, run) in table("drive") {
        let kind = name.split(' ').next().unwrap();
        kinds += 1;
        for key in ["F", "B", "L", "FL", "BR"] {
            let mut h = field();
            let mount = driven(&mut h, kind, run["speed"].as_f64());
            let rows: Vec<Vec<f64>> = run["keys"][key]
                .as_array()
                .unwrap()
                .iter()
                .map(numbers)
                .collect();
            let ours = pushes(&mut h, mount, key, 14, rows.len() - 1);
            for (tick, (pair, ours)) in rows.windows(2).zip(ours).enumerate() {
                let bds = DVec3::new(
                    pair[1][0] - pair[0][0],
                    pair[1][1] - pair[0][1],
                    pair[1][2] - pair[0][2],
                );
                assert!(
                    ours.distance(bds) < 1.0e-3,
                    "{name} {key}, tick {tick}: {ours}, BDS {bds}"
                );
            }
        }
    }
    assert_eq!(kinds, 9, "seven kinds, the horse at three speeds");
}

/// The same on ice, on soul sand, in one block of water and in lava: 30 ticks
/// held, 14 let go. In a liquid only the way across is compared.
#[test]
fn floors_and_water_carry_a_mount_as_on_bds() {
    let mut floors = 0;
    for (name, keys_held) in table("floors") {
        let (floor, kind) = name.split_once(' ').unwrap();
        // Three blocks of water differ from one only in how the mount bobs.
        let (at, block, base) = match floor {
            "ice" => (-1, "minecraft:packed_ice", None),
            "soul_sand" => (-1, "minecraft:soul_sand", None),
            "water1" => (0, "minecraft:water", Some("minecraft:stone")),
            "lava3" => (0, "minecraft:lava", Some("minecraft:stone")),
            _ => continue,
        };
        // A camel in water that reaches its knees now stands and now swims, by
        // where it bobs.
        if floor == "water1" && kind == "camel" {
            continue;
        }
        floors += 1;
        for key in ["F", "B", "L"] {
            let mut h = field();
            let ground = PIG.floor().as_ivec3();
            let (block, base) = (state(block), base.map(state));
            for x in -4..=12 {
                for z in -6..=18 {
                    let here = ground + IVec3::new(x, 0, z);
                    // Lava is three blocks deep, as it was there.
                    for depth in 0..if floor == "lava3" { 3 } else { 1 } {
                        h.set_block(here + IVec3::Y * (at + depth), block);
                    }
                    if let Some(base) = base {
                        h.set_block(here - IVec3::Y, base);
                    }
                }
            }
            let mount = driven(&mut h, kind, None);
            // As there: neither burns, or it would run about.
            let player = h.player;
            for who in [player, mount] {
                let effect = ActiveEffect::new(0, 6_000);
                give(h.world(), who, EffectType::FIRE_RESISTANCE, effect);
            }
            if floor == "lava3" {
                h.world().get_mut::<Velocity>(mount).unwrap().0 = DVec3::ZERO;
            }
            let bds = numbers(&keys_held[key]);
            let ours = pushes(&mut h, mount, key, 30, bds.len());
            for (tick, (bds, ours)) in bds.into_iter().zip(ours).enumerate() {
                let ours = if key == "L" { ours.x } else { ours.z };
                assert!(
                    (ours - bds).abs() < 1.0e-3,
                    "{name} {key}, tick {tick}: {ours}, BDS {bds}"
                );
            }
        }
    }
    assert_eq!(floors, 11);
}

/// A mount turns to where its driver looks little by little, all kinds alike,
/// and nods by half the driver's pitch less ten degrees.
#[test]
fn mounts_turn_and_nod_as_on_bds() {
    let facing = |h: &mut Harness, mount: Entity| {
        let rotation = h.world().get::<Rotation>(mount).unwrap();
        (rotation.yaw, rotation.pitch)
    };
    let mut h = field();
    let mount = driven(&mut h, "donkey", None);
    for (name, yaws) in table("turn") {
        h.world().get_mut::<Rotation>(mount).unwrap().yaw = 0.0;
        for (tick, bds) in numbers(&yaws).into_iter().enumerate() {
            h.route(input(HOME, 90.0, &[]));
            h.tick();
            let (yaw, _) = facing(&mut h, mount);
            assert!(
                (f64::from(yaw) - bds).abs() < 0.02,
                "{name}, tick {tick}: {yaw}, BDS {bds}"
            );
        }
    }
    let mut angles = 0;
    for (name, nods) in table("nods") {
        for nod in nods.as_array().unwrap() {
            let [view, bds] = numbers(nod)[..] else {
                panic!("{nod}");
            };
            let mut packet = input(HOME, 90.0, &[]);
            packet.player_rotation.x = view as f32;
            h.route(packet);
            h.tick();
            let (_, pitch) = facing(&mut h, mount);
            assert!(
                (f64::from(pitch) - bds).abs() < 1.0e-3,
                "{name} {view}: {pitch}, BDS {bds}"
            );
            angles += 1;
        }
    }
    assert_eq!(angles, 24);
}

/// A driven mount walks up what it did on BDS: a horse a block, a camel one
/// and a half, neither two.
#[test]
fn driven_mounts_step_up_as_on_bds() {
    for (kind, steps) in table("steps") {
        for (step, height) in steps.as_object().unwrap() {
            let blocks: &[&str] = match step.as_str() {
                "slab" => &["minecraft:smooth_stone_slab"],
                "one" => &["minecraft:stone"],
                "one and a half" => &["minecraft:stone", "minecraft:smooth_stone_slab"],
                "two" => &["minecraft:stone", "minecraft:stone"],
                _ => continue,
            };
            let mut h = field();
            let ground = PIG.floor().as_ivec3();
            for (y, block) in blocks.iter().enumerate() {
                let block = state(block);
                for x in -3..=3 {
                    for z in 4..44 {
                        h.set_block(ground + IVec3::new(x, y as i32, z), block);
                    }
                }
            }
            let mount = driven(&mut h, &kind, None);
            pushes(&mut h, mount, "F", 45, 45);
            let up = feet_of(&mut h, mount).y - GROUND;
            let bds = height.as_f64().unwrap();
            assert!((up - bds).abs() < 1.0e-6, "{kind}, {step}: {up}, BDS {bds}");
        }
    }
}

/// `horse.jump_strength`, `can_power_jump`: the key held 1 to 20 ticks, on the
/// spot and with the forward key. The first tick off the ground tells the
/// strength and the push ahead; what follows BDS shows disturbed, for it takes
/// its rider's word for where the mount is.
#[test]
fn a_held_key_makes_the_same_jump_as_on_bds() {
    let mut jumps = 0;
    for (scene, recorded) in table("jumps") {
        if !scene.ends_with("donkey") {
            continue;
        }
        for (name, rows) in recorded.as_object().unwrap() {
            let (going, held) = name.rsplit_once(' ').unwrap();
            let held: usize = held.parse().unwrap();
            let rows: Vec<Vec<f64>> = rows.as_array().unwrap().iter().map(numbers).collect();
            let Some(off) = rows.windows(2).position(|pair| pair[1][1] > 0.1) else {
                panic!("{scene} {name}: no jump");
            };
            let up = rows[off + 1][1] - rows[off][1];
            // Two ticks in one reading: the next one is no such step on.
            let next = rows[off + 2][1] - rows[off + 1][1];
            let on = (up - 0.08) * 0.98;
            if off < held || rows[off][1] != 0.0 || up > 0.5001 || (next - on).abs() > 0.03 {
                continue;
            }
            let ahead = rows[off + 1][2] - rows[off][2];
            let backwards = scene.contains("sideways");
            let along = if backwards {
                -1.0
            } else {
                f32::from(u8::from(going.starts_with("going")))
            };
            let mut h = field();
            let mount = driven(&mut h, "donkey", None);
            for _ in 0..20 {
                h.route(keys((0.0, along), &[]));
                h.tick();
            }
            for _ in 0..held {
                h.route(keys((0.0, along), &[Flag::JumpDown, Flag::Jumping]));
                h.tick();
            }
            let before = feet_of(&mut h, mount);
            assert!((before.y - GROUND).abs() < 1.0e-6, "{name}: still charging");
            h.route(keys((0.0, along), &[]));
            h.tick();
            let moved = feet_of(&mut h, mount) - before;
            assert!(
                (moved.y - up).abs() < 2.0e-3,
                "{scene} {name}: {moved}, BDS {up} up"
            );
            if !backwards {
                assert!(
                    (moved.z - ahead).abs() < 2.0e-3,
                    "{scene} {name}: {moved}, BDS {ahead} ahead"
                );
            }
            jumps += 1;
        }
    }
    // The others came with two ticks in the reading that shows the jump.
    assert_eq!(jumps, 17);
}

/// A driver that falls silent stops its mount, on the ground and in the air,
/// and the next input finds it at its old speed. BDS stops it with the first
/// input that is missing, ours three ticks later.
#[test]
fn a_silent_drivers_mount_waits_for_it() {
    let recorded = table("silence");
    let (_, donkey) = recorded
        .iter()
        .find(|(name, _)| name == "donkey")
        .expect("the donkey's silence");
    let rows: Vec<Vec<f64>> = donkey["silent 25"]
        .as_array()
        .unwrap()
        .iter()
        .map(numbers)
        .collect();
    let bds: Vec<f64> = rows
        .windows(2)
        .map(|pair| pair[1][2] - pair[0][2])
        .collect();
    let stop = bds.iter().rposition(|step| *step == 0.0).unwrap();
    let last = bds[..stop].iter().rposition(|step| *step > 0.1).unwrap();
    assert!(stop - last >= 25, "it stood still as long as nothing came");
    assert!(bds[stop + 1] > bds[last], "it goes on where it was");

    let mut h = field();
    let mount = driven(&mut h, "donkey", None);
    let before = pushes(&mut h, mount, "F", 7, 7)[6].z;
    let mut still = 0;
    for tick in 0..25 {
        let from = feet_of(&mut h, mount);
        h.tick();
        let moved = feet_of(&mut h, mount).distance(from);
        if tick < 3 {
            assert!(moved > before, "tick {tick}: {moved}");
        } else {
            assert_eq!(moved, 0.0, "tick {tick}");
            still += 1;
        }
    }
    assert_eq!(still, 22);
    let on = pushes(&mut h, mount, "F", 1, 1)[0].z;
    assert!(on > before && on < 0.386, "{on}");

    // In the air it hangs, and falls on.
    let world = h.world();
    world.get_mut::<Position>(mount).unwrap().0.y += 8.0;
    pushes(&mut h, mount, "F", 3, 3);
    h.ticks(3);
    let from = feet_of(&mut h, mount);
    h.ticks(20);
    assert_eq!(feet_of(&mut h, mount), from);
    pushes(&mut h, mount, "F", 3, 3);
    assert!(feet_of(&mut h, mount).y < from.y - 0.5);
}

/// `can_power_jump`: a jump key let go in the air is lost, one held until after
/// the landing charged in the air too.
#[test]
fn a_jump_key_let_go_in_the_air_is_lost() {
    let falls = table("jumps");
    let (_, falls) = falls.iter().find(|(scene, _)| scene == "falls").unwrap();
    for (name, rows) in falls.as_object().unwrap() {
        // `air jump HELD from HEIGHT`: down after two ticks.
        let words: Vec<&str> = name.split(' ').collect();
        let (held, height) = (
            words[2].parse::<usize>().unwrap(),
            words[4].parse::<f64>().unwrap(),
        );
        let rows: Vec<f64> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| numbers(row)[1])
            .collect();
        let landed = rows.iter().skip(2).position(|y| *y == 0.0).unwrap() + 2;
        let bds = rows[landed..].iter().find(|y| **y > 0.0).copied();

        let mut h = field();
        let mount = driven(&mut h, "donkey", None);
        h.world().get_mut::<Position>(mount).unwrap().0.y += height;
        let mut ours = None;
        let mut fell = false;
        for tick in 0..50 {
            let down = [Flag::JumpDown, Flag::Jumping];
            let flags: &[Flag] = if (1..=held).contains(&tick) {
                &down
            } else {
                &[]
            };
            h.route(keys((0.0, 0.0), flags));
            h.tick();
            let y = feet_of(&mut h, mount).y - GROUND;
            fell |= y.abs() < 1.0e-9;
            if fell && y > 1.0e-3 {
                ours.get_or_insert(y);
            }
        }
        match (ours, bds) {
            (None, None) => {}
            (Some(ours), Some(bds)) => {
                assert!((ours - bds).abs() < 2.0e-3, "{name}: {ours}, BDS {bds}");
            }
            _ => panic!("{name}: {ours:?}, BDS {bds:?}"),
        }
    }
    assert_eq!(falls.as_object().unwrap().len(), 3);
}

/// `flying_speed`, `free_camera_controlled`, `vertical_movement_action`,
/// `behavior.player_ride_tamed` of the happy ghast: five sets of keys held for
/// 40 ticks and let go for 20, and the jump key with and without the forward
/// key and a view down. The last is a client's, whose first ticks still carry
/// what went before: there the pace after 29 ticks is compared.
#[test]
fn the_keys_fly_a_happy_ghast_as_on_bds() {
    let fresh = |h: &mut Harness| {
        let player = h.player;
        let ghast = ghasts::harnessed(h, ghasts::ALOFT);
        ghasts::board(h, player, ghast);
        h.route(ghasts::keys((0.0, 0.0), 0.0, &[]));
        h.tick();
        h.world().get_mut::<Velocity>(ghast).unwrap().0 = DVec3::ZERO;
        ghast
    };
    let flown = table("ghast");
    assert_eq!(flown.len(), 5);
    for (key, axes) in flown {
        let vector = match key.as_str() {
            "F 0" => (0.0, 1.0),
            "B 0" => (0.0, -1.0),
            "L 0" => (1.0, 0.0),
            "FL 0" => (1.0, 1.0),
            "BL 0" => (1.0, -1.0),
            other => panic!("no key {other}"),
        };
        let axes: Vec<Vec<f64>> = axes.as_array().unwrap().iter().map(numbers).collect();
        let mut h = ghasts::sky();
        let ghast = fresh(&mut h);
        let steps = axes[0].iter().zip(&axes[1]).zip(&axes[2]);
        for (tick, ((x, y), z)) in steps.enumerate() {
            let before = feet_of(&mut h, ghast);
            let held = if tick < 40 { vector } else { (0.0, 0.0) };
            h.route(ghasts::keys(held, 0.0, &[]));
            h.tick();
            let ours = feet_of(&mut h, ghast) - before;
            let bds = DVec3::new(*x, *y, *z);
            assert!(
                ours.distance(bds) < 1.0e-3,
                "{key}, tick {tick}: {ours}, BDS {bds}"
            );
        }
    }
    let mut compared = 0;
    for (name, rows) in table("ghast_wire") {
        let (vector, pitch) = match name.as_str() {
            "jump" => ((0.0, 0.0), 0.0),
            "jump ahead" => ((0.0, 1.0), 0.0),
            "jump looking down ahead" => ((0.0, 1.0), 45.0),
            _ => continue,
        };
        let rows: Vec<Vec<f64>> = rows.as_array().unwrap().iter().map(numbers).collect();
        let bds = DVec3::new(0.0, rows[30][1] - rows[29][1], rows[30][2] - rows[29][2]);
        let mut h = ghasts::sky();
        let ghast = fresh(&mut h);
        let mut ours = DVec3::ZERO;
        for _ in 0..30 {
            let before = feet_of(&mut h, ghast);
            h.route(ghasts::keys(vector, pitch, &[Flag::JumpDown]));
            h.tick();
            ours = feet_of(&mut h, ghast) - before;
        }
        assert!(ours.distance(bds) < 6.0e-3, "{name}: {ours}, BDS {bds}");
        compared += 1;
    }
    assert_eq!(compared, 3);

    // A silent driver's flies on by the last keys, unlike a horse.
    let recorded = table("silence");
    let (_, silent) = recorded.iter().find(|(name, _)| name == "ghast").unwrap();
    let rows: Vec<Vec<f64>> = silent["silent 50"]
        .as_array()
        .unwrap()
        .iter()
        .map(numbers)
        .collect();
    assert!(rows[55][2] - rows[54][2] > 0.17, "BDS's does");
    let mut h = ghasts::sky();
    let ghast = fresh(&mut h);
    h.route(ghasts::keys((0.0, 1.0), 0.0, &[]));
    h.ticks(50);
    let before = feet_of(&mut h, ghast);
    h.tick();
    assert!(feet_of(&mut h, ghast).z - before.z > 0.17);
}

/// A saddled camel does not sit down under its driver, not even an idle one:
/// none of 32 did in a minute each.
#[test]
fn a_camel_does_not_sit_down_under_a_driver() {
    let mut h = field();
    let camel = driven(&mut h, "camel", None);
    let goal = h
        .world()
        .get_mut::<crate::entity::mob::components::LookAroundAndSitGoal>(camel);
    goal.unwrap().probability = 1.0;
    for _ in 0..40 {
        h.route(keys((0.0, 0.0), &[]));
        h.tick();
        let flags = h.world().get::<ActorFlags>(camel).unwrap();
        assert!(!flags.get(actor_flags::SITTING).unwrap());
    }
    // Nor has its jump anything to do with a horse's.
    assert!(h.world().get::<stats::JumpStrength>(camel).is_none());
}
