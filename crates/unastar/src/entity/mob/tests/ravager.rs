//! The ravager: its delayed attack, what a shield does to it, its roar, the
//! plants it breaks and its riders. Its raids are in [`raids`](super::raids).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{McpePacketData, actor_flags};

use super::drowned::summon;
use super::facets::{Arena, floor};
use super::pets::{flag, wait};
use super::raiders::{GROUND, PILLAGER, RAVAGER, health, hit, still, tough_player, without};
use super::villager::fire;
use crate::entity::components::{
    GameMode, OffhandSlot, PlayerInput, PlayerState, Rotation, Velocity,
};
use crate::entity::definition::components::MovementConfig;
use crate::entity::mob::components::ravager::{KnockbackRoarGoal, TramplesConfig};
use crate::entity::mob::components::{
    HurtByTargetGoal, MeleeAttackGoal, MountPathingGoal, NearestAttackableTargetGoal,
    RandomStrollGoal,
};
use crate::entity::mob::life::trample::reaches;
use crate::entity::mob::state::Dead;
use crate::entity::mob::*;
use crate::entity::riding::riders_of;
use crate::entity::systems::BlockSource;
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::server::game::item_use::shield::SneakTicks;
use crate::server::game::world_stack;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::{Difficulty, GameRule, GameRules};
use unastar_data::actor_components::body::ActorDamageCause;

fn ravager(a: &mut Arena) -> Entity {
    let mob = a.adult(RAVAGER, GROUND);
    a.world().entity_mut(mob).remove::<RandomStrollGoal>();
    mob
}

/// `behavior.delayed_attack` as on BDS 1.26.51: the swing sounds a tick after it
/// began, the hit lands in the 6th with its actor event and its own sound, and
/// the next swing begins after 31.
#[test]
fn a_ravagers_hit_lands_half_way_through_its_swing() {
    let mut a = floor(401, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let mob = ravager(&mut a);
    let before = health(&mut a, player);
    let place = GROUND + DVec3::X * 2.2;
    let (mut swings, mut hurt) = (Vec::new(), None);
    let mut shown = Vec::new();
    let mut swinging = false;
    a.packets();
    for tick in 0..200u64 {
        a.move_player(place);
        a.ticks(1);
        let swings_now = flag(&mut a, mob, actor_flags::DELAYED_ATTACK);
        if swings_now && !swinging {
            swings.push(tick);
        }
        swinging = swings_now;
        for packet in a.packets() {
            match packet {
                McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::StartAttacking =>
                {
                    shown.push(("event", tick));
                }
                McpePacketData::LevelSoundEventPacket(sound)
                    if &*sound.sound_event == "attack.strong" =>
                {
                    shown.push(("swing", tick));
                }
                McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "attack" => {
                    shown.push(("blow", tick));
                }
                _ => {}
            }
        }
        if hurt.is_none() && health(&mut a, player) < before {
            hurt = Some(tick);
            assert_eq!(before - health(&mut a, player), 12.0);
        }
        if swings.len() == 2 {
            break;
        }
    }
    let [began, next] = swings[..] else {
        panic!("it swings again: {swings:?}");
    };
    assert_eq!(hurt.expect("it hits") - began, 6);
    assert_eq!(next - began, 31);
    shown.retain(|(_, tick)| *tick < next);
    let blow = began + 6;
    assert_eq!(
        shown,
        [("swing", began + 1), ("event", blow), ("blow", blow)]
    );
    a.move_player(GROUND + DVec3::X * 14.0);
    a.world().entity_mut(mob).remove::<MeleeAttackGoal>();
    a.ticks(2);
    assert!(
        !flag(&mut a, mob, actor_flags::DELAYED_ATTACK),
        "it is over"
    );
}

/// `ravager_blocked`, `is_stunned`, `timer`, `behavior.knockback_roar`: a
/// blocked hit pushes the player back and stuns the ravager half the time. Two
/// seconds later it roars, which hurts, and then it fights again.
#[test]
fn a_shield_stuns_a_ravager_and_it_roars() {
    let mut a = floor(402, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let mob = ravager(&mut a);
    let world = a.world();
    let shield = world_stack(world, "minecraft:shield", 1).unwrap();
    world
        .entity_mut(player)
        .insert((OffhandSlot(shield), PlayerState::default()));
    let place = GROUND + DVec3::X * 2.2;
    let mut stunned = false;
    for _ in 0..600 {
        a.move_player(place);
        let world = a.world();
        // It faces the ravager, west of it, behind a raised shield.
        world.get_mut::<Rotation>(player).unwrap().yaw = 90.0;
        world.get_mut::<PlayerState>(player).unwrap().sneaking = true;
        world.entity_mut(player).insert(SneakTicks::sneaking(100));
        a.ticks(1);
        stunned = flag(&mut a, mob, actor_flags::STUNNED);
        if stunned {
            break;
        }
    }
    assert!(stunned, "never stunned");
    assert!(a.world().get::<MeleeAttackGoal>(mob).is_none());
    // Out of the way until it roars.
    a.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
    a.world().entity_mut(player).insert(SneakTicks::sneaking(0));
    a.move_player(place + DVec3::X * 0.5);
    let before = health(&mut a, player);
    wait(&mut a, 60, "it roars", |a| {
        flag(a, mob, actor_flags::ROARING)
    });
    assert!(!flag(&mut a, mob, actor_flags::STUNNED));
    a.move_player(place + DVec3::X * 0.5);
    wait(&mut a, 20, "the roar hurts", |a| health(a, player) < before);
    wait(&mut a, 20, "it fights again", |a| {
        a.world().get::<MeleeAttackGoal>(mob).is_some()
    });
    assert!(!flag(&mut a, mob, actor_flags::ROARING));
    assert!(a.world().get::<KnockbackRoarGoal>(mob).is_none());
}

/// The roar's filters: a pillager is thrown but not hurt, a cow both, another
/// ravager is not thrown, and who is farther than 4 blocks off neither.
#[test]
fn a_roar_spares_illagers() {
    let mut a = floor(403, Difficulty::Normal, GameMode::Creative);
    let mob = still(&mut a, RAVAGER, GROUND);
    let near = [
        (PILLAGER, DVec3::X * 3.0, false, true),
        ("minecraft:cow", DVec3::Z * 3.0, true, true),
        (RAVAGER, -DVec3::X * 4.0, true, false),
        ("minecraft:pig", -DVec3::Z * 9.0, false, false),
    ];
    let mobs = near.map(|(identifier, way, ..)| still(&mut a, identifier, GROUND + way));
    let full = mobs.map(|other| health(&mut a, other));
    a.world().entity_mut(mob).remove::<MeleeAttackGoal>();
    fire(&mut a, mob, "minecraft:start_roar");
    a.packets();
    combat::roar::roar(a.world(), mob);
    // BDS 1.26.51 sends the particles of every roar 1.1 above its feet, at -60.
    let recorded = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/technical/ravager.json"
    ));
    let blows: Vec<&str> = recorded.split(r#"["2022","#).skip(1).collect();
    assert!(blows.len() > 5);
    for blow in blows {
        let numbers = blow.split(']').next().unwrap();
        let numbers: Vec<f64> = numbers.split(',').map(|n| n.parse().unwrap()).collect();
        assert_eq!((numbers[1], numbers[3]), (-58.9, 0.0));
    }
    let shown: Vec<_> = a
        .packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) if event.event_id == 2022 => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].data, 0);
    let above = f64::from(shown[0].position.y) - GROUND.y;
    assert!((above - 1.1).abs() < 0.01, "{above}");
    for (index, (identifier, _, hurts, throws)) in near.into_iter().enumerate() {
        let lost = full[index] - health(&mut a, mobs[index]);
        assert_eq!(lost, if hurts { 6.0 } else { 0.0 }, "{identifier}");
        let velocity = a.world().get::<Velocity>(mobs[index]);
        let speed = velocity.unwrap().0.with_y(0.0).length();
        assert_eq!(speed > 0.5, throws, "{identifier}: {speed}");
    }
}

/// `break_blocks`: plants and leaves in its way go, other blocks stay, and all
/// stays while `mobGriefing` is off.
#[test]
fn a_ravager_tramples_plants_and_leaves() {
    for griefing in [true, false] {
        let mut a = floor(404, Difficulty::Normal, GameMode::Creative);
        a.world()
            .resource_mut::<GameRules>()
            .set(GameRule::MobGriefing, griefing);
        let blocks = [
            (IVec3::new(1, 65, 0), "minecraft:oak_leaves", true),
            (IVec3::new(-1, 65, 0), "minecraft:azalea_leaves", true),
            (IVec3::new(0, 64, 0), "minecraft:poppy", true),
            (IVec3::new(0, 65, 1), "minecraft:oak_log", false),
            (IVec3::new(4, 65, 0), "minecraft:oak_leaves", false),
        ];
        for (at, name, _) in blocks {
            a.set_block(at, name);
        }
        still(&mut a, RAVAGER, GROUND);
        a.ticks(2);
        for (at, name, breaks) in blocks {
            let gone = a.world().block_at(at) == Some(*AIR);
            assert_eq!(gone, breaks && griefing, "{name} at {at}");
        }
    }
}

/// The blocks beside a ravager that stands still in `measured/technical/trample.json`:
/// 101 kinds at two or three distances, and leaves at eleven. Three cells lie
/// beside its box; where BDS took some of the three they are flowers it sets
/// aside by their place, and where it took all around, they had fallen.
#[test]
fn a_ravager_breaks_what_bds_breaks_beside_it() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/trample.json"
    ))
    .unwrap();
    let mut a = floor(407, Difficulty::Normal, GameMode::Creative);
    let mob = still(&mut a, RAVAGER, GROUND);
    let listed = a.world().get::<TramplesConfig>(mob).unwrap().clone();
    let registry = crate::registry::BlockRegistry::vanilla();
    let (mut broken, mut kept) = (0, 0);
    for (name, case) in fixture["cases"].as_object().unwrap() {
        let (block, how) = name.split_once(", ").unwrap_or(("oak_leaves", name));
        let beside = ["touched", "stood in", "stood deep in"].contains(&how);
        if !beside && !how.ends_with("from its side") {
            continue;
        }
        let value = |what: &str| {
            let rows = case["rows"].as_array().unwrap().iter();
            let mut rows = rows.chain(case["only"][0].as_array().into_iter().flatten());
            rows.rfind(|row| row[1] == what).map(|row| &row[2])
        };
        let gone = value("gone").unwrap().as_array().unwrap().len();
        if gone != 0 && gone != 3 {
            continue;
        }
        // `wheat ["growth"=7]`
        let (kind, property) = block.split_once(" [").unwrap_or((block, ""));
        let entry = registry.get_by_name(&format!("minecraft:{kind}")).unwrap();
        let mut state = entry.default_state_id;
        if let Some((key, number)) = property.trim_end_matches(']').split_once('=') {
            let number = StateValue::Int(number.parse().unwrap());
            let key = key.trim_matches('"');
            state = entry.with_state_value(state, key, number).unwrap();
        }
        let middle = value("box").unwrap();
        let [x, z] = [0, 1].map(|axis| middle[axis].as_f64().unwrap());
        let body = Aabb::from_feet(DVec3::new(x, 0.0, z), 1.95, 2.2);
        let ours = (-1..=1)
            .filter(|&z| listed.0.contains(state) && reaches(body, IVec3::new(2, 0, z), state))
            .count();
        assert_eq!(ours, gone, "{name}");
        broken += usize::from(gone == 3);
        kept += usize::from(gone == 0);
    }
    assert!(broken > 70 && kept > 60, "{broken} broken, {kept} kept");
}

/// A shield that is hit is pushed 1.2 along, and half as far when the block
/// stuns the ravager (BDS 1.26.51).
#[test]
fn a_block_that_stuns_pushes_half_as_far() {
    let mut a = floor(408, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 2.2);
    a.world().entity_mut(player).insert(PlayerInput::default());
    let mut seen = [false; 2];
    for _ in 0..30 {
        let mob = still(&mut a, RAVAGER, GROUND);
        a.world().get_mut::<PlayerInput>(player).unwrap().velocity = DVec3::ZERO;
        combat::roar::blocked(a.world(), mob, player);
        let push = a.world().get::<PlayerInput>(player).unwrap().velocity;
        a.ticks(1);
        let stunned = flag(&mut a, mob, actor_flags::STUNNED);
        let bds = if stunned { 0.6 } else { 1.2 };
        assert!((push.x - bds).abs() < 1e-3, "{push}, stunned {stunned}");
        assert!((push.y - 0.4).abs() < 1e-3, "{push}");
        seen[usize::from(stunned)] = true;
        a.world().despawn(mob);
    }
    assert_eq!(seen, [true; 2]);
}

/// `addrider`, `rideable`: the riders of a raid come seated, and are raiders by
/// their own definition.
#[test]
fn a_ravager_brings_its_rider() {
    for (event, rider) in [
        ("minecraft:spawn_for_raid_with_pillager_rider", PILLAGER),
        (
            "minecraft:spawn_for_raid_with_evoker_rider",
            "minecraft:evocation_illager",
        ),
    ] {
        let mut a = floor(405, Difficulty::Normal, GameMode::Creative);
        let mob = summon(&mut a, RAVAGER, event, GROUND, 0.0);
        a.ticks(2);
        let riders = riders_of(a.world(), mob).to_vec();
        let [seated] = riders.as_slice() else {
            panic!("{event}: {riders:?}");
        };
        let kind = a.world().get::<MobKind>(*seated).unwrap();
        assert_eq!(&*kind.0.identifier, rider);
        assert!(
            a.world()
                .get::<components::raider::MoveToVillageGoal>(*seated)
                .is_some()
        );
    }
}

/// `health`, `movement`, `attack`, `type_family`, `loot`, `experience_reward`:
/// a player that kills it gets its saddle and 20 experience.
#[test]
fn a_ravager_lives_and_dies_by_its_definition() {
    let mut a = floor(406, Difficulty::Normal, GameMode::Survival);
    let mob = still(&mut a, RAVAGER, GROUND);
    let world = a.world();
    for family in ["monster", "ravager", "mob"] {
        assert!(events::is_family(world, mob, family), "{family}");
    }
    assert!(!events::is_family(world, mob, "illager"));
    assert_eq!(world.get::<MovementConfig>(mob).unwrap().value, 0.4);
    combat::hurt_mob(world, mob, hit(99.0, ActorDamageCause::Override, None));
    assert!(world.get::<Dead>(mob).is_none());
    // The punch would be nothing beside a hit of 99 it was just dealt.
    a.ticks(u64::from(constants::HURT_TICKS));
    a.kill_by_player(mob);
    // Too far off for the orbs to come to it.
    a.move_player(GROUND + DVec3::X * 20.0);
    a.ticks(25);
    let drops = a.take_drops();
    assert!(
        drops.iter().any(|(item, _)| item == "minecraft:saddle"),
        "{drops:?}"
    );
    assert_eq!(a.take_orbs().iter().sum::<u32>(), 20);
}

/// `behavior.look_at_player`, `behavior.look_at_entity`: a ravager turns its head
/// to a player and to a cow within its 45 degrees of view, not to one beside it.
#[test]
fn a_ravager_looks_at_what_is_before_it() {
    let ahead = 4.0 * DVec3::new(18f64.to_radians().sin(), 0.0, 18f64.to_radians().cos());
    for (cow, place, looks) in [
        (false, ahead, true),
        (false, DVec3::X * 4.0, false),
        (true, ahead, true),
        (true, DVec3::X * 4.0, false),
    ] {
        let mut a = floor(407, Difficulty::Normal, GameMode::Creative);
        let mob = ravager(&mut a);
        if cow {
            a.move_player(GROUND - DVec3::splat(14.0).with_y(0.0));
            still(&mut a, "minecraft:cow", GROUND + place);
        } else {
            a.move_player(GROUND + place);
        }
        let mut farthest = 0.0f32;
        let looked = (0..2400).any(|_| {
            a.ticks(1);
            let yaw = a.world().get::<Rotation>(mob).unwrap().head_yaw;
            farthest = farthest.max(yaw.abs());
            (yaw + 18.0).abs() < 1.0
        });
        assert_eq!(looked, looks, "a cow: {cow}, at {place}");
        assert!(looks || farthest < 1.0, "it turned {farthest}");
    }
}

/// `behavior.mount_pathing`: a ravager that sees nobody to fight itself takes its
/// pillager to the player that one is after.
#[test]
fn a_ravager_takes_its_rider_to_its_target() {
    for goal in [true, false] {
        let mut a = floor(408, Difficulty::Normal, GameMode::Survival);
        tough_player(&mut a);
        let player = GROUND + DVec3::X * 11.0;
        a.move_player(player);
        let event = "minecraft:spawn_with_pillager_rider";
        let mob = summon(&mut a, RAVAGER, event, GROUND, 0.0);
        a.world().entity_mut(mob).remove::<(
            HurtByTargetGoal,
            NearestAttackableTargetGoal,
            RandomStrollGoal,
        )>();
        if !goal {
            without::<MountPathingGoal>(&mut a, mob);
        }
        let came = (0..800).any(|_| {
            a.ticks(1);
            a.feet(mob).distance(player) < 5.0
        });
        assert_eq!(came, goal, "it is at {}", a.feet(mob));
        assert_eq!(riders_of(a.world(), mob).len(), 1);
    }
}

/// Every recorded roar at a player: what it hurts and how it throws in survival,
/// adventure, creative and spectator mode, how far away, and behind a wall.
#[test]
fn a_roar_throws_players_as_on_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-ravager.json")).unwrap();
    let roars = recording["roars"].as_array().unwrap();
    assert_eq!(roars.len(), 11);
    for roar in roars {
        let mode = match roar[0].as_str().unwrap() {
            "survival" => GameMode::Survival,
            "adventure" => GameMode::Adventure,
            "creative" => GameMode::Creative,
            "spectator" => GameMode::Spectator,
            other => panic!("{other}"),
        };
        let number = |at: usize| roar[at].as_f64().unwrap();
        let mut a = floor(409, Difficulty::Normal, mode);
        let player = tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * number(1));
        if roar[2] == true {
            for y in 64..68 {
                a.set_block(IVec3::new(2, y, 0), "minecraft:stone");
            }
        }
        a.world()
            .entity_mut(player)
            .insert((PlayerInput::default(), mode));
        let mob = still(&mut a, RAVAGER, GROUND);
        fire(&mut a, mob, "minecraft:start_roar");
        let full = health(&mut a, player);
        combat::roar::roar(a.world(), mob);
        let lost = f64::from(full - health(&mut a, player));
        let push = a.world().get::<PlayerInput>(player).unwrap().velocity;
        assert_eq!(lost, number(3), "{roar}");
        assert!((push.x - number(4)).abs() < 1e-2, "{roar}: {push}");
        assert!((push.y - number(5)).abs() < 1e-2, "{roar}: {push}");
    }
}

/// `reach_multiplier`: a villager 3 blocks away is in reach of its horns, one 3.05 away
/// is not.
#[test]
fn a_ravagers_horns_reach_as_far_as_on_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-ravager.json")).unwrap();
    for row in recording["horns"].as_array().unwrap() {
        let far = row[0].as_f64().unwrap();
        let mut a = floor(410, Difficulty::Normal, GameMode::Creative);
        let mob = ravager(&mut a);
        let villager = still(&mut a, "minecraft:villager_v2", GROUND + DVec3::X * far);
        let full = health(&mut a, villager);
        let mut hit = false;
        for _ in 0..120 {
            for (actor, x) in [(mob, 0.0), (villager, far)] {
                a.world().get_mut::<Position>(actor).unwrap().0 = GROUND + DVec3::X * x;
            }
            a.ticks(1);
            hit |= a.world().get_entity(villager).is_err() || health(&mut a, villager) < full;
            if hit {
                break;
            }
        }
        assert_eq!(hit, row[1] == true, "{far} blocks away");
    }
}
