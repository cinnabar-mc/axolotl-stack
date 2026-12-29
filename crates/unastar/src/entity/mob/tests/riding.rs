//! Mobs riding mobs, and a pig a player steers, through the server's ticks.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::facets::{Arena, SURFACE, floor};
use crate::entity::components::{GameMode, Health, MainInventory, Position, Rotation, RuntimeId};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::components::riding::{PlayerSteeredGoal, RidersDue, Seat};
use crate::entity::mob::components::{
    FindMountGoal, HurtByTargetGoal, NearestAttackableTargetGoal, RandomLookAroundGoal,
    RandomStrollGoal, RideableConfig,
};
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::gear::MobEquipment;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::Dead;
use crate::entity::mob::*;
use crate::entity::riding::{
    Boarding, Leave, Refusal, Seated, can_ride, dismount, mount, mount_of, riders_of, seat_data,
};
use crate::item::enchant::durability_damage;
use crate::server::game::item_use::{ItemUseQueue, UseRequest};
use crate::world::rules::Difficulty;

const SPIDERS: [&str; 2] = ["minecraft:spider", "minecraft:cave_spider"];
const ZOMBIE: &str = "minecraft:zombie";
const CHICKEN: &str = "minecraft:chicken";
const PIG: &str = "minecraft:pig";

/// `reference` (an actor, or `actor<event>`) with its feet at `feet`.
pub(super) fn spawn(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let reference: ActorReference = reference.parse().unwrap();
    let mob = spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{reference:?}: {error}"));
    apply_pending_definitions(world);
    mob
}

/// `mob` gains the component group `group` of its definition.
fn add_group(a: &mut Arena, mob: Entity, group: &str) {
    let world = a.world();
    let kind = world.get::<MobKind>(mob).unwrap().0.clone();
    let group = kind.definition.group(group).expect(group);
    queue_group_change(world, mob, GroupChange::Add(group)).unwrap();
    apply_pending_definitions(world);
    derive_entity(world, mob);
}

fn identifier(a: &mut Arena, mob: Entity) -> String {
    let kind = a.world().get::<MobKind>(mob).unwrap();
    kind.0.identifier.to_string()
}

fn yaw(a: &mut Arena, mob: Entity) -> f32 {
    a.world().get::<Rotation>(mob).unwrap().yaw
}

/// Where the only rider of `mount` sits by the mount's vanilla seat: its
/// height, and how far behind the mount's feet.
fn seat(a: &mut Arena, mount: Entity) -> DVec3 {
    let config = a.world().get::<RideableConfig>(mount).unwrap();
    let Seat { position, .. } = *config.seat(0, 1).unwrap();
    assert_eq!(position.x, 0.0);
    let yaw = f64::from(yaw(a, mount)).to_radians();
    let ahead = DVec3::new(-yaw.sin(), 0.0, yaw.cos());
    a.feet(mount) + DVec3::Y * position.y + ahead * position.z
}

/// A grown skeleton sits half a block below the seat, everybody else here on it.
pub(super) fn assert_seated(a: &mut Arena, rider: Entity, on: Entity) {
    assert_eq!(mount_of(a.world(), rider), Some(on));
    let undead = ["skeleton", "stray", "bogged", "parched"];
    let sinks = undead
        .iter()
        .any(|kind| identifier(a, rider).ends_with(kind));
    let sink = if sinks { 0.5 } else { 0.0 };
    let (at, seat) = (a.feet(rider), seat(a, on) - DVec3::Y * sink);
    assert!(at.distance(seat) < 1e-6, "{at} is not on {seat}");
}

/// Each jockey group of the spiders spawns its own rider, sitting on the
/// spider before anyone is told of either, and shown riding.
#[test]
fn spider_jockeys_spawn_with_their_rider() {
    let mut a = floor(3, Difficulty::Normal, GameMode::Creative);
    for (x, spider) in [4.5, 14.5].into_iter().zip(SPIDERS) {
        for (z, (group, rider)) in (0..5).zip([
            ("minecraft:spider_jockey", "minecraft:skeleton"),
            ("minecraft:spider_stray_jockey", "minecraft:stray"),
            ("minecraft:spider_bogged_jockey", "minecraft:bogged"),
            ("minecraft:spider_parched_jockey", "minecraft:parched"),
            (
                "minecraft:spider_wither_jockey",
                "minecraft:wither_skeleton",
            ),
        ]) {
            let at = DVec3::new(x, SURFACE, -8.5 + 6.0 * f64::from(z));
            let mob = spawn(&mut a, spider, at);
            add_group(&mut a, mob, group);
            a.packets();
            a.ticks(1);
            let riders = riders_of(a.world(), mob).to_vec();
            assert_eq!(riders.len(), 1, "{spider} {group}");
            assert_eq!(identifier(&mut a, riders[0]), rider);
            assert_seated(&mut a, riders[0], mob);
            let flags = a.world().get::<ActorFlags>(riders[0]).unwrap();
            assert!(flags.get(actor_flags::RIDING).unwrap());
            let packets = a.packets();
            let linked = packets
                .iter()
                .filter(|packet| matches!(packet, McpePacketData::SetActorLinkPacket(_)))
                .count();
            assert_eq!(linked, 1, "{spider} {group}");
            a.ticks(3);
            assert_eq!(riders_of(a.world(), mob), riders, "no second rider");
        }
    }
}

/// The spiders' own spawn event at midnight: one in a hundred is a jockey.
#[test]
fn some_spiders_spawned_at_night_are_jockeys() {
    for spider in SPIDERS {
        let mut a = floor(5, Difficulty::Normal, GameMode::Creative);
        let mut jockeys = 0;
        for _ in 0..1000 {
            let mob = spawn(&mut a, spider, DVec3::new(4.5, SURFACE, 4.5));
            let world = a.world();
            let due = world.get::<RidersDue>(mob).is_some();
            jockeys += u32::from(due);
            world.despawn(mob);
        }
        // Mean 10, deviation 3.1.
        assert!((1..=25).contains(&jockeys), "{jockeys} {spider} jockeys");
    }
}

/// The baby jockeys look for a mount, walk to it and sit on it.
#[test]
fn baby_jockeys_find_a_mount() {
    for (zombie, group) in [
        ("minecraft:zombie<minecraft:as_baby_jockey>", None),
        ("minecraft:husk<minecraft:as_baby_jockey>", None),
        ("minecraft:drowned<minecraft:as_baby_jockey>", None),
        // Vanilla's spawn event misspells this one's, so none spawns by
        // itself; the group works.
        (
            "minecraft:zombie_pigman<spawn_baby>",
            Some("minecraft:pig_zombie_jockey"),
        ),
    ] {
        let mut a = floor(7, Difficulty::Normal, GameMode::Creative);
        let chicken = a.adult(CHICKEN, DVec3::new(8.5, SURFACE, 4.5));
        let rider = spawn(&mut a, zombie, DVec3::new(4.5, SURFACE, 4.5));
        if let Some(group) = group {
            add_group(&mut a, rider, group);
        }
        a.ticks(1);
        assert_eq!(mount_of(a.world(), rider), None, "{zombie}: not yet");
        for _ in 0..1200 {
            a.ticks(1);
            if mount_of(a.world(), rider).is_some() {
                break;
            }
        }
        assert_seated(&mut a, rider, chicken);
        a.ticks(20);
        assert_seated(&mut a, rider, chicken);
    }
}

/// `behavior.find_mount` of a zombie villager: its spawn event adds a trade after the
/// child and the jockey, whose families take the place of the child's, and no mount
/// takes them.
#[test]
fn a_zombie_villager_with_a_trade_finds_no_mount() {
    let mut a = floor(8, Difficulty::Normal, GameMode::Creative);
    let chicken = a.adult(CHICKEN, DVec3::new(6.5, SURFACE, 4.5));
    let rider = a.adult(
        "minecraft:zombie_villager_v2",
        DVec3::new(4.5, SURFACE, 4.5),
    );
    for group in ["baby", "jockey", "farmer"] {
        add_group(&mut a, rider, group);
    }
    a.ticks(1);
    assert!(a.world().get::<FindMountGoal>(rider).is_some());
    a.ticks(430);
    assert_eq!(mount_of(a.world(), rider), None);
    assert!(riders_of(a.world(), chicken).is_empty());
}

#[test]
fn a_jockey_without_a_mount_near_gives_up() {
    let mut a = floor(7, Difficulty::Normal, GameMode::Creative);
    // 20 searches, one a second.
    let baby = spawn(
        &mut a,
        "minecraft:zombie<minecraft:as_baby_jockey>",
        DVec3::new(4.5, SURFACE, 4.5),
    );
    a.ticks(430);
    let near = a.feet(baby) + DVec3::X;
    let chicken = a.adult(CHICKEN, near);
    a.ticks(200);
    assert!(riders_of(a.world(), chicken).is_empty());
}

/// Every mount with `behavior.mount_pathing` and no target of its own takes
/// a baby zombie to the player the zombie is after.
#[test]
fn mounts_take_their_rider_to_its_target() {
    for reference in [
        "minecraft:spider",
        "minecraft:cave_spider",
        "minecraft:zombie<minecraft:as_adult>",
        "minecraft:husk<minecraft:as_adult>",
        "minecraft:zombie_pigman<spawn_adult>",
        "minecraft:zombie_villager_v2",
        CHICKEN,
        "minecraft:cow",
        "minecraft:mooshroom",
        PIG,
        "minecraft:sheep",
        "minecraft:horse",
        "minecraft:donkey",
        "minecraft:mule",
        "minecraft:zombie_horse",
        "minecraft:skeleton_horse",
        "minecraft:cat",
        "minecraft:ocelot",
        "minecraft:wolf",
    ] {
        let mut a = floor(9, Difficulty::Normal, GameMode::Creative);
        let start = DVec3::new(1.5, SURFACE, 12.5);
        let on = if reference.contains('<') {
            spawn(&mut a, reference, start)
        } else {
            a.adult(reference, start)
        };
        a.ticks(5);
        a.world().entity_mut(on).remove::<(
            NearestAttackableTargetGoal,
            HurtByTargetGoal,
            RandomStrollGoal,
            RandomLookAroundGoal,
        )>();
        let baby = spawn(&mut a, "minecraft:zombie<minecraft:as_baby>", start);
        mount(a.world(), baby, on, Boarding::Placed)
            .unwrap_or_else(|refusal| panic!("{reference}: {refusal}"));
        let player = a.player;
        *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
        let goal = DVec3::new(12.5, SURFACE, 12.5);
        // Its `target_dist` is 4.
        let close = if reference == "minecraft:skeleton_horse" {
            4.5
        } else {
            2.0
        };
        let mut nearest = f64::MAX;
        for _ in 0..600 {
            a.ticks(1);
            // The player only has to live through the bites.
            if let Some(mut health) = a.world().get_mut::<Health>(player) {
                health.current = health.max;
            }
            assert_seated(&mut a, baby, on);
            nearest = nearest.min(a.feet(on).distance(goal));
            if nearest < close {
                break;
            }
        }
        assert!(nearest < close, "{reference} came within {nearest}");
    }
}

/// The adult zombies' seat locks its rider: it faces where its mount faces.
#[test]
fn a_locked_seat_turns_its_rider() {
    let mut a = floor(11, Difficulty::Normal, GameMode::Creative);
    let on = a.adult(ZOMBIE, DVec3::new(4.5, SURFACE, 4.5));
    let baby = spawn(
        &mut a,
        "minecraft:zombie<minecraft:as_baby>",
        DVec3::new(8.5, SURFACE, 4.5),
    );
    mount(a.world(), baby, on, Boarding::Placed).unwrap();
    for turn in 0..24 {
        a.world().get_mut::<Rotation>(on).unwrap().yaw = turn as f32 * 15.0 - 180.0;
        a.ticks(1);
        let off = (yaw(&mut a, baby) - yaw(&mut a, on)).rem_euclid(360.0);
        assert!(!(1e-3..=360.0 - 1e-3).contains(&off), "{off} degrees off");
        assert_seated(&mut a, baby, on);
    }
}

/// `rotation_locked_to_vehicle`: a skeleton on a spider, and the zombies on a
/// skeleton horse, face where their mount faces, though its seat locks nobody.
#[test]
fn a_rider_locked_to_its_vehicle_turns_with_it() {
    for (rider, vehicle) in [
        ("minecraft:skeleton", SPIDERS[0]),
        ("minecraft:husk", "minecraft:skeleton_horse"),
        ("minecraft:drowned", "minecraft:skeleton_horse"),
        (ZOMBIE, "minecraft:skeleton_horse"),
    ] {
        let mut a = floor(11, Difficulty::Normal, GameMode::Creative);
        let on = a.adult(vehicle, DVec3::new(4.5, SURFACE, 4.5));
        let mob = if vehicle == SPIDERS[0] {
            // Its group brings the skeleton and the seat for it.
            add_group(&mut a, on, "minecraft:spider_jockey");
            a.ticks(1);
            riders_of(a.world(), on)[0]
        } else {
            let mob = a.adult(rider, DVec3::new(8.5, SURFACE, 4.5));
            mount(a.world(), mob, on, Boarding::Placed).unwrap();
            mob
        };
        assert_eq!(identifier(&mut a, mob), rider);
        let config = a.world().get::<RideableConfig>(on).unwrap();
        assert_eq!(config.seat(0, 1).unwrap().lock_degrees, None, "{vehicle}");
        for turn in 0..24 {
            a.world().get_mut::<Rotation>(on).unwrap().yaw = turn as f32 * 15.0 - 180.0;
            a.ticks(1);
            let off = (yaw(&mut a, mob) - yaw(&mut a, on)).rem_euclid(360.0);
            assert!(
                !(1e-3..=360.0 - 1e-3).contains(&off),
                "{rider}: {off} degrees off"
            );
            assert_eq!(mount_of(a.world(), mob), Some(on), "{rider}");
        }
    }
}

/// A seat configuration every actor may use, `count` seats at height 1.
fn open_seats(count: usize) -> RideableConfig {
    let seat = Seat {
        position: DVec3::Y,
        lock_degrees: None,
        min_riders: 0,
        max_riders: count,
        turn: None,
    };
    RideableConfig {
        seats: vec![seat; count].into(),
        turns: Vec::new().into(),
        seat_count: count,
        families: Vec::new().into(),
        crouching_skip_interact: true,
        pulls_in: false,
        passenger_max_width: None,
        interact_text: "".into(),
        on_enter: None,
        on_exit: None,
        get_off: Default::default(),
    }
}

/// No ring, no endless stack, no more riders than seats: whatever a
/// definition allows.
#[test]
fn stacks_are_bounded_and_never_form_a_ring() {
    let mut a = floor(13, Difficulty::Normal, GameMode::Creative);
    let cows: Vec<Entity> = (0..12)
        .map(|i| {
            let cow = a.adult(
                "minecraft:cow",
                DVec3::new(f64::from(i) - 5.0, SURFACE, 4.5),
            );
            a.world().entity_mut(cow).insert(open_seats(1));
            cow
        })
        .collect();
    let world = a.world();
    assert_eq!(can_ride(world, cows[0], cows[0]), Err(Refusal::Stack));
    let mut seated = 0;
    for pair in cows.windows(2) {
        match mount(world, pair[1], pair[0], Boarding::Placed) {
            Ok(()) => seated += 1,
            Err(refusal) => {
                assert_eq!(refusal, Refusal::Stack);
                break;
            }
        }
    }
    assert_eq!(seated, 8);
    assert_eq!(can_ride(world, cows[11], cows[0]), Err(Refusal::Full));
    assert_eq!(mount(world, cows[10], cows[9], Boarding::Placed), Ok(()));
    assert_eq!(can_ride(world, cows[9], cows[10]), Err(Refusal::Stack));
    // A tick places the whole stack, each cow one above the one it rides.
    a.ticks(1);
    let base = a.feet(cows[0]);
    for (height, cow) in cows[..=8].iter().enumerate() {
        let expected = base + DVec3::Y * height as f64;
        assert!(a.feet(*cow).distance(expected) < 1e-6);
    }
}

/// Each mob baby zombies ride takes one of them, and neither an adult nor a
/// player.
#[test]
fn vanilla_seats_take_only_their_families() {
    let mut a = floor(13, Difficulty::Normal, GameMode::Creative);
    let at = DVec3::new(4.5, SURFACE, 4.5);
    let adult = a.adult(ZOMBIE, at);
    let player = a.player;
    for identifier in [
        ZOMBIE,
        "minecraft:husk",
        "minecraft:zombie_pigman",
        "minecraft:zombie_villager_v2",
        CHICKEN,
        "minecraft:cow",
        "minecraft:mooshroom",
        "minecraft:sheep",
        PIG,
        SPIDERS[0],
        SPIDERS[1],
    ] {
        let on = a.adult(identifier, at);
        let babies: Vec<Entity> = (0..2)
            .map(|_| spawn(&mut a, "minecraft:zombie<minecraft:as_baby>", at))
            .collect();
        let world = a.world();
        let refused = |rider| can_ride(world, rider, on);
        assert_eq!(refused(adult), Err(Refusal::Family), "{identifier}");
        assert_eq!(refused(player), Err(Refusal::Family), "{identifier}");
        assert_eq!(can_ride(world, on, babies[0]), Err(Refusal::NotRideable));
        let seated = mount(world, babies[0], on, Boarding::Placed);
        assert_eq!(seated, Ok(()), "{identifier}");
        let second = can_ride(world, babies[1], on);
        assert_eq!(second, Err(Refusal::Full), "{identifier}");
    }
}

/// Every pair of `measured/technical/riders.json`: whether BDS 1.26.51 seats
/// the rider, how high its feet are over the mount's, and the seat it sends.
#[test]
fn mobs_sit_as_high_as_on_bds() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/riders.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_object().unwrap();
    let sent = |rider: &str, on: &str| {
        let (kind, baby) = match rider.strip_prefix("baby_") {
            Some(kind) => (kind, " (baby)"),
            None if rider == "villager" => ("villager_v2", ""),
            None => (rider, ""),
        };
        let name = format!("{kind}{baby} on {on}");
        let rows = cases["wire"]["rows"].as_array().unwrap();
        let row = rows.iter().find(|row| row[1] == *name)?;
        row[2][1].as_f64()
    };
    let (mut seated, mut refused) = (0, 0);
    for (name, case) in cases {
        let Some((rider, on)) = name.split_once(" on ") else {
            continue;
        };
        let row = |what: &str| {
            let rows = case["rows"].as_array().unwrap();
            let only = case["only"][0].as_array();
            let mut all = rows.iter().chain(only.into_iter().flatten());
            all.rfind(|row| row[1] == what).map(|row| &row[2])
        };
        // The session found no zombie villager to seat.
        if rider == "zombie_villager" {
            continue;
        }
        let taken = row("taken").unwrap() == true;
        let mut a = floor(14, Difficulty::Normal, GameMode::Creative);
        let mount_of_case = a.adult(&format!("minecraft:{on}"), DVec3::new(4.5, SURFACE, 4.5));
        let aside = DVec3::new(-6.5, SURFACE, -6.5);
        let mob = match rider.strip_prefix("baby_") {
            Some(kind) => spawn(
                &mut a,
                &format!("minecraft:{kind}<minecraft:as_baby>"),
                aside,
            ),
            None if rider == "villager" => a.adult("minecraft:villager_v2", aside),
            None => a.adult(&format!("minecraft:{rider}"), aside),
        };
        let ours = mount(a.world(), mob, mount_of_case, Boarding::Placed);
        assert_eq!(ours.is_ok(), taken, "{name}: {ours:?}");
        if !taken {
            refused += 1;
            continue;
        }
        let height = a.feet(mob).y - a.feet(mount_of_case).y;
        let bds = row("riders").unwrap()[0][3].as_f64().unwrap();
        assert!((height - bds).abs() < 1e-3, "{name}: {height} for {bds}");
        if let Some(bds) = sent(rider, on) {
            let shown = f64::from(seat_data(a.world(), mob).offset[1]);
            assert!((shown - bds).abs() < 1e-3, "{name}: sent {shown} for {bds}");
        }
        seated += 1;
    }
    assert!(
        seated > 40 && refused > 15,
        "{seated} seated, {refused} not"
    );
}

/// A mount's landing hurts its rider by the rider's own rule, unless falls do
/// nothing to the mount: a chicken flutters down with its jockey.
#[test]
fn riders_share_their_mounts_landing() {
    for (identifier, hurt) in [("minecraft:cow", true), (CHICKEN, false)] {
        let mut a = floor(29, Difficulty::Normal, GameMode::Creative);
        let on = a.adult(identifier, DVec3::new(4.5, SURFACE + 8.0, 4.5));
        let feet = a.feet(on);
        let baby = spawn(&mut a, "minecraft:zombie<minecraft:as_baby>", feet);
        mount(a.world(), baby, on, Boarding::Placed).unwrap();
        for _ in 0..400 {
            a.ticks(1);
            if a.feet(on).y <= SURFACE {
                break;
            }
        }
        a.ticks(2);
        assert_eq!(a.feet(on).y, SURFACE, "{identifier} landed");
        let health = a.world().get::<Health>(baby).unwrap();
        let lost = health.max - health.current;
        assert_eq!(lost > 0.0, hurt, "{identifier}'s rider lost {lost}");
    }
}

/// Powder snow freezes a rider its mount takes there, and lets go of it once
/// the mount left.
#[test]
fn a_rider_freezes_only_where_its_mount_takes_it() {
    let mut a = floor(41, Difficulty::Easy, GameMode::Creative);
    let snow = DVec3::new(0.5, SURFACE, 0.5);
    a.set_block(
        IVec3::new(0, SURFACE as i32 + 1, 0),
        "minecraft:powder_snow",
    );
    let cow = a.adult("minecraft:cow", DVec3::new(6.5, SURFACE, 0.5));
    a.world().entity_mut(cow).remove::<ai::MobBrain>();
    a.world().entity_mut(cow).insert(open_seats(1));
    let rider = a.adult("minecraft:pillager", snow);
    a.world().entity_mut(rider).insert(MobEquipment::default());
    mount(a.world(), rider, cow, Boarding::Placed).unwrap();
    for (at, freezes) in [(snow, true), (DVec3::new(6.5, SURFACE, 0.5), false)] {
        a.world().get_mut::<Position>(cow).unwrap().0 = at;
        a.ticks(6);
        assert_eq!(mount_of(a.world(), rider), Some(cow));
        let cold = a.world().get::<Freezing>(rider).is_some();
        assert_eq!(cold, freezes, "at {at}");
    }
}

/// A pig that turns into a zombified piglin lets its rider off in the same
/// tick, one that rides changes on the ground beside its mount, and the saddle
/// goes with the pig.
#[test]
fn a_transformed_pig_ends_its_rides() {
    let mut a = floor(43, Difficulty::Easy, GameMode::Survival);
    let carrier = ridden_pig(&mut a);
    let cow = a.adult("minecraft:cow", DVec3::new(-6.5, SURFACE, 4.5));
    a.world().entity_mut(cow).insert(open_seats(1));
    let passenger = a.adult(PIG, DVec3::new(-4.5, SURFACE, 4.5));
    mount(a.world(), passenger, cow, Boarding::Placed).unwrap();
    let player = a.player;
    for (pig, rider, on) in [(carrier, player, carrier), (passenger, passenger, cow)] {
        a.ticks(1);
        assert_eq!(mount_of(a.world(), rider), Some(on));
        add_group(&mut a, pig, "minecraft:pig_transform");
        for _ in 0..20 {
            a.ticks(1);
            if a.world().get_entity(pig).is_err() {
                break;
            }
        }
        assert!(a.world().get_entity(pig).is_err(), "never changed");
        assert!(riders_of(a.world(), on).is_empty());
        assert!(a.world().get::<Seated>(player).is_none());
    }
    let mut mobs = a.world().query::<(&MobKind, &Position)>();
    let feet: Vec<f64> = mobs
        .iter(a.world())
        .filter(|(kind, _)| &*kind.0.identifier == "minecraft:zombie_pigman")
        .map(|(_, position)| position.0.y)
        .collect();
    assert_eq!(feet, [SURFACE; 2]);
    assert!(a.take_drops().is_empty(), "the saddle is gone");
}

/// Shears clicked twice in one tick, by one player or by two: the mob's groups
/// change later in the tick, and it must not give twice until then.
#[test]
fn a_mob_gives_one_interaction_a_tick() {
    for (identifier, item) in [
        (PIG, "minecraft:saddle"),
        ("minecraft:sheep", "wool"),
        ("minecraft:mooshroom", "mushroom"),
        ("minecraft:bogged", "mushroom"),
    ] {
        let mut a = floor(31, Difficulty::Normal, GameMode::Survival);
        let mob = a.adult(identifier, DVec3::new(4.5, SURFACE, 4.5));
        a.move_player(DVec3::new(6.5, SURFACE, 4.5));
        if identifier == PIG {
            a.hold("minecraft:saddle", 1);
            a.interact(mob);
            a.ticks(1);
        }
        a.hold("minecraft:shears", 1);
        a.interact(mob);
        let first = a.take_drops();
        assert!(!first.is_empty(), "{identifier}");
        assert!(
            first.iter().all(|(drop, _)| drop.contains(item)),
            "{first:?}"
        );
        a.interact(mob);
        let second = a.take_drops();
        assert!(second.is_empty(), "{identifier} gave twice: {second:?}");
    }
}

/// Shears and the killing blow in one tick, as a client can send them: the
/// saddle or the wool goes once, though the mob's groups change after both.
/// The pig then drops nothing more: its saddled group takes the loot table
/// away with it, and BDS does not give back what the adult group had set
/// (`docs/quirks/bds.md`, removing a component group). The sheep's shorn group
/// brings a table of its own.
#[test]
fn a_mob_sheared_and_killed_in_one_tick_gives_once() {
    use interaction::actions::{MobActionQueue, apply_mob_actions};
    use jolyne::valentine::types::{
        ActorRuntimeId, EnumsItemUseOnActorInventoryTransactionActionType as Action,
        ItemUseOnActorInventoryTransaction,
    };
    for (identifier, once, loot, loot_stacks) in [
        (PIG, "minecraft:saddle", "minecraft:porkchop", 0),
        ("minecraft:sheep", "_wool", "minecraft:mutton", 1),
    ] {
        let mut a = floor(41, Difficulty::Peaceful, GameMode::Survival);
        let mob = a.adult(identifier, DVec3::new(4.5, SURFACE, 4.5));
        a.move_player(DVec3::new(6.5, SURFACE, 4.5));
        if identifier == PIG {
            a.hold("minecraft:saddle", 1);
            a.interact(mob);
            a.ticks(1);
        }
        a.hold("minecraft:shears", 1);
        let player = a.player;
        let world = a.world();
        world.get_mut::<Health>(mob).unwrap().current = 0.01;
        let runtime_id = world.get::<RuntimeId>(mob).unwrap().0 as u64;
        let shears = crate::item::test_support::stack("minecraft:shears", 1);
        let shears = shears.item().unwrap().network_id();
        for action_type in [Action::Interact, Action::Attack] {
            let mut action = ItemUseOnActorInventoryTransaction {
                runtime_id: ActorRuntimeId {
                    actor_runtime_id: runtime_id,
                },
                action_type,
                ..Default::default()
            };
            action.item.id = shears as i16;
            world
                .resource_mut::<MobActionQueue>()
                .0
                .push((player, action));
        }
        apply_mob_actions(world);
        assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
        // Each roll is a stack of its own until the items tick.
        let drops = a.take_drops();
        let stacks = |item: &str| {
            drops
                .iter()
                .filter(|(drop, _)| drop.ends_with(item))
                .count()
        };
        assert_eq!(stacks(once), 1, "{identifier}: {drops:?}");
        assert_eq!(stacks(loot), loot_stacks, "{identifier}: {drops:?}");
    }
}

#[test]
fn a_saddled_pig_drops_its_saddle_once() {
    let mut a = floor(37, Difficulty::Peaceful, GameMode::Survival);
    let pig = ridden_pig(&mut a);
    let player = a.player;
    let world = a.world();
    world.get_mut::<Health>(pig).unwrap().current = 0.01;
    combat::player_attack(world, player, pig, &Default::default());
    assert!(world.get::<Dead>(pig).is_some());
    let mut drops = a.take_drops();
    // Past the death animation.
    a.ticks(30);
    drops.extend(a.take_drops());
    let saddles: u32 = drops
        .iter()
        .filter(|(item, _)| item == "minecraft:saddle")
        .map(|(_, count)| count)
        .sum();
    assert_eq!(saddles, 1, "{drops:?}");
}

/// A jockey saved and loaded sits again, whichever of the two is read first,
/// and its mount brings no second rider.
#[test]
fn a_saved_jockey_loads_with_its_rider() {
    for rider_first in [false, true] {
        let mut a = floor(17, Difficulty::Normal, GameMode::Creative);
        let spider = spawn(&mut a, SPIDERS[0], DVec3::new(4.5, SURFACE, 4.5));
        add_group(&mut a, spider, "minecraft:spider_jockey");
        a.ticks(1);
        let world = a.world();
        let skeleton = riders_of(world, spider)[0];
        let mount_record = encode_for_tests(world, spider);
        let rider_record = encode_for_tests(world, skeleton);
        world.despawn(spider);
        world.despawn(skeleton);

        let (first, second) = if rider_first {
            (&rider_record, &mount_record)
        } else {
            (&mount_record, &rider_record)
        };
        let first = restore_mob(world, first).unwrap();
        a.ticks(2);
        if !rider_first {
            // Saved again before its rider came, the mount still names it.
            let again = encode_for_tests(a.world(), first);
            assert_eq!(links(&again), links(&mount_record));
        }
        let second = restore_mob(a.world(), second).unwrap();
        a.ticks(2);
        let (spider, skeleton) = if rider_first {
            (second, first)
        } else {
            (first, second)
        };
        assert_eq!(riders_of(a.world(), spider), [skeleton]);
        assert_seated(&mut a, skeleton, spider);
        let world = a.world();
        let mobs = world.query::<&MobKind>().iter(world).count();
        assert_eq!(mobs, 2);
    }
}

fn record(bytes: &[u8]) -> tag::Compound {
    match NBTTag::read(&mut &bytes[..], LittleEndian).unwrap() {
        NBTTag::Compound(root) => root,
        other => panic!("{other:?}"),
    }
}

/// The unique ids a mount's record links, in order.
fn links(bytes: &[u8]) -> Vec<i64> {
    let Some(NBTTag::List(links)) = record(bytes).0.remove("LinksTag") else {
        return Vec::new();
    };
    links
        .0
        .iter()
        .map(|link| match link {
            NBTTag::Compound(link) => match link.0.get("entityID") {
                Some(NBTTag::Long(id)) => id.0,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        })
        .collect()
}

/// The links of a record that names more riders than any mob has seats are not worked
/// through: the mob comes back alone.
#[test]
fn absurd_links_are_left_out() {
    let mut a = floor(17, Difficulty::Normal, GameMode::Creative);
    let cow = a.adult("minecraft:cow", DVec3::new(4.5, SURFACE, 4.5));
    let world = a.world();
    let mut root = record(&encode_for_tests(world, cow));
    world.despawn(cow);
    let link = |id| {
        NBTTag::Compound(
            tag::Compound::builder()
                .with_long("entityID", id)
                .with_int("linkID", 0)
                .build(),
        )
    };
    root.0.insert(
        "LinksTag".into(),
        NBTTag::List(tag::List((0..10_000i64).map(link).collect())),
    );
    let mut bytes = Vec::new();
    NBTTag::Compound(root)
        .write(&mut bytes, LittleEndian)
        .unwrap();
    let cow = restore_mob(world, &bytes).unwrap();
    let saved = record(&encode_for_tests(world, cow));
    assert!(!saved.0.contains_key("LinksTag"));
}

/// The chicken jockey's disc needs its table to know what the baby rode.
#[test]
fn a_chicken_jockey_killed_by_a_player_drops_its_disc() {
    let mut a = floor(19, Difficulty::Normal, GameMode::Survival);
    let chicken = a.adult(CHICKEN, DVec3::new(11.0, SURFACE, 12.5));
    let baby = spawn(
        &mut a,
        "minecraft:zombie<minecraft:as_baby>",
        DVec3::new(11.0, SURFACE, 12.5),
    );
    mount(a.world(), baby, chicken, Boarding::Placed).unwrap();
    let player = a.player;
    let world = a.world();
    // Low enough for a punch through any armour it spawned with.
    world.get_mut::<Health>(baby).unwrap().current = 0.01;
    combat::player_attack(world, player, baby, &Default::default());
    assert!(world.get::<Dead>(baby).is_some());
    let drops = a.take_drops();
    let disc = "minecraft:music_disc_lava_chicken";
    assert!(drops.iter().any(|(item, _)| item == disc), "{drops:?}");
    a.ticks(1);
    assert!(
        riders_of(a.world(), chicken).is_empty(),
        "the dead fall off"
    );
}

/// A saddled pig at (4.5, 4.5) facing +z that only its rider moves, with the
/// player on it.
fn ridden_pig(a: &mut Arena) -> Entity {
    let pig = a.adult(PIG, DVec3::new(4.5, SURFACE, 4.5));
    a.move_player(DVec3::new(6.5, SURFACE, 4.5));
    a.hold("minecraft:saddle", 1);
    a.interact(pig);
    a.world()
        .entity_mut(pig)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    a.ticks(2);
    a.world().get_mut::<Rotation>(pig).unwrap().yaw = 0.0;
    // The saddle is used up: an empty hand mounts.
    a.interact(pig);
    let player = a.player;
    assert_eq!(mount_of(a.world(), player), Some(pig));
    pig
}

/// The saddle shows, and shears take it off again, but not from under a
/// rider.
#[test]
fn shears_unsaddle_a_pig_nobody_rides() {
    let mut a = floor(23, Difficulty::Peaceful, GameMode::Survival);
    let pig = ridden_pig(&mut a);
    let saddled = |a: &mut Arena| {
        let flags = a.world().get::<ActorFlags>(pig).unwrap();
        flags.get(actor_flags::SADDLED).unwrap()
    };
    a.hold("minecraft:shears", 1);
    a.interact(pig);
    a.ticks(2);
    assert!(saddled(&mut a), "ridden");
    let player = a.player;
    dismount(a.world(), player, Leave::Asked);
    a.interact(pig);
    let drops = a.take_drops();
    a.ticks(2);
    assert!(!saddled(&mut a));
    let world = a.world();
    assert_eq!(can_ride(world, player, pig), Err(Refusal::Family));
    assert!(
        drops.contains(&("minecraft:saddle".to_owned(), 1)),
        "{drops:?}"
    );
}

fn look(a: &mut Arena, yaw: f32) {
    let player = a.player;
    a.world().get_mut::<Rotation>(player).unwrap().yaw = yaw;
}

#[test]
fn a_carrot_on_a_stick_steers_a_saddled_pig_by_the_view() {
    let mut a = floor(23, Difficulty::Peaceful, GameMode::Survival);
    let pig = ridden_pig(&mut a);
    let start = a.feet(pig);
    look(&mut a, 90.0);
    a.ticks(20);
    assert_eq!(a.feet(pig), start, "an empty hand steers nothing");
    a.hold("minecraft:carrot_on_a_stick", 1);
    let mut before = yaw(&mut a, pig);
    // It looked down when it was mounted, and does not keep that.
    a.world().get_mut::<Rotation>(pig).unwrap().pitch = 30.0;
    a.ticks(1);
    assert_eq!(a.world().get::<Rotation>(pig).unwrap().pitch, 0.0);
    // Half the way to the view, but at most 5 degrees a tick.
    assert_eq!(yaw(&mut a, pig), before + 5.0);
    for _ in 0..60 {
        before = yaw(&mut a, pig);
        a.ticks(1);
        let turn = yaw(&mut a, pig) - before;
        assert!((0.0..=5.0 + 1e-3).contains(&turn), "{turn}");
    }
    assert!((yaw(&mut a, pig) - 90.0).abs() < 0.1);
    // Yaw 90 faces -x.
    let at = a.feet(pig);
    a.ticks(20);
    let moved = a.feet(pig) - at;
    assert!(moved.x < -2.0 && moved.z.abs() < 0.1, "{moved}");
}

#[test]
fn a_steered_pig_climbs_a_block() {
    let mut a = floor(23, Difficulty::Peaceful, GameMode::Survival);
    for x in 0..10 {
        for z in 8..12 {
            a.set_block(IVec3::new(x, 64, z), "minecraft:stone");
        }
    }
    let pig = ridden_pig(&mut a);
    a.hold("minecraft:carrot_on_a_stick", 1);
    look(&mut a, 0.0);
    for _ in 0..200 {
        a.ticks(1);
        if a.feet(pig).z > 9.0 {
            break;
        }
    }
    let at = a.feet(pig);
    assert!(at.z > 9.0 && at.y >= SURFACE + 1.0, "{at}");
}

fn use_held(a: &mut Arena) {
    let player = a.player;
    a.world()
        .resource_mut::<ItemUseQueue>()
        .0
        .push((player, UseRequest::UseAir));
}

/// Using the carrot on a stick makes the pig 3.055 times as fast for three
/// seconds and costs 2 durability, once per boost; worn out it becomes a
/// fishing rod.
#[test]
fn a_boost_speeds_the_pig_up_and_wears_the_carrot() {
    let mut a = floor(23, Difficulty::Peaceful, GameMode::Survival);
    let pig = ridden_pig(&mut a);
    let start = a.feet(pig);
    a.hold("minecraft:carrot_on_a_stick", 1);
    look(&mut a, 0.0);
    a.ticks(30);
    let step = |a: &mut Arena| {
        let from = a.feet(pig);
        a.ticks(1);
        a.feet(pig).distance(from)
    };
    let walking = step(&mut a);
    use_held(&mut a);
    a.ticks(1);
    use_held(&mut a);
    a.ticks(20);
    let boosted = step(&mut a);
    // BDS 1.26.71: 0.1377 and 0.4206 blocks a tick.
    let ratio = boosted / walking;
    assert!((walking - 0.1377).abs() < 0.001, "{walking}");
    assert!((ratio - 3.055).abs() < 0.01, "{ratio}");
    let held = |a: &mut Arena| {
        let player = a.player;
        let inventory = a.world().get::<MainInventory>(player).unwrap();
        inventory.0.item(0).unwrap().clone()
    };
    assert_eq!(durability_damage(&held(&mut a)), 2, "one boost at a time");
    // 1 + 22 of the 60 ticks are over. It would leave the loaded ground.
    for _ in 0..5 {
        a.world().get_mut::<Position>(pig).unwrap().0 = start;
        a.ticks(10);
    }
    let after = step(&mut a);
    assert!((after - walking).abs() < 1e-3, "{after} after the boost");

    // The pig waits while the carrot wears out, 2 a boost. BDS's item table
    // gives it 26, and an item worn by all of its durability still works.
    a.world().entity_mut(pig).remove::<PlayerSteeredGoal>();
    for boosts in 2..=14 {
        assert_eq!(held(&mut a).item_id(), "minecraft:carrot_on_a_stick");
        use_held(&mut a);
        a.ticks(61);
        if boosts < 14 {
            assert_eq!(durability_damage(&held(&mut a)), 2 * boosts);
        }
    }
    assert_eq!(held(&mut a).item_id(), "minecraft:fishing_rod");
}
