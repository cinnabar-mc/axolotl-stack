//! The horse family: what each mob is when it appears (against the native
//! summons), taming, breeding, equipment, the saved record and the skeleton
//! trap. What a player does on a horse's back is in
//! `player_life::tests::horses`; behaviour every mob shares is in the facet
//! tests.

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{AddActorPacket, McpePacketData, actor_data_i_ds as ids, actor_flags};
use rand::SeedableRng;
use uuid::Uuid;
use valentine::bedrock::codec::BedrockCodec;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::facets::{Arena, SURFACE, arena, block, floor};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    GameMode, Health, MainInventory, PhysicsBody, PlayerUuid, Position, RuntimeId,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::{self, Hit};
use crate::entity::mob::components::mount::SkeletonTrap;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{
    AttackConfig, FloatGoal, KnockbackPower, LeashableConfig, OffspringConfig, RandomStrollGoal,
    TamemountConfig,
};
use crate::entity::mob::events::fire_event;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::life::pets;
use crate::entity::mob::mounts::stats::JumpStrength;
use crate::entity::mob::mounts::storage::{self, BODY_SLOT};
use crate::entity::mob::mounts::temper::Temper;
use crate::entity::mob::mounts::trap;
use crate::entity::mob::net::network::add_actor_packet;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::{Dead, InLove, MateRequest};
use crate::entity::mob::*;
use crate::entity::riding::{Boarding, mount, mount_of, riders_of};
use crate::world::regional_difficulty::regional_difficulty;
use crate::world::rules::{Difficulty, GameRules};
use unastar_data::actor_components::body::ActorDamageCause;

const HORSE: &str = "minecraft:horse";
const DONKEY: &str = "minecraft:donkey";
const MULE: &str = "minecraft:mule";
const ZOMBIE_HORSE: &str = "minecraft:zombie_horse";
const SKELETON_HORSE: &str = "minecraft:skeleton_horse";
const SADDLE: &str = "minecraft:saddle";
const ARMOUR: &str = "minecraft:iron_horse_armor";
/// The mobs a player tames by riding.
const WILD: [&str; 4] = [HORSE, DONKEY, MULE, ZOMBIE_HORSE];

const HERE: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const NEAR: DVec3 = DVec3::new(2.5, SURFACE, 0.5);
/// In sight, far from anything a test does at [`HERE`].
const AWAY: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);
/// Ten points of damage by nobody.
const BLOW: Hit = Hit {
    damage: 10.0,
    cause: ActorDamageCause::EntityAttack,
    attacker: None,
    by_player: false,
    knockback_from: None,
    knockback_power: KnockbackPower::DEFAULT,
};
const OWNER: Uuid = Uuid::from_u128(0x57e7e);

/// A field with a player that can own animals, [`NEAR`] the middle, and no
/// mobs but the test's.
fn field(seed: u64, mode: GameMode) -> Arena {
    let mut a = floor(seed, Difficulty::Normal, mode);
    let player = a.player;
    a.world().entity_mut(player).insert(PlayerUuid(OWNER));
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a.move_player(NEAR);
    a
}

/// `reference` (an actor, or `actor<event>`), standing still at `feet`.
fn spawn(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let parsed: ActorReference = reference.parse().unwrap();
    let mob = spawn_mob_as(world, &parsed, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{reference}: {error}"));
    apply_pending_definitions(world);
    world.entity_mut(mob).remove::<RandomStrollGoal>();
    mob
}

fn tame(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    spawn(
        a,
        &format!("{identifier}<minecraft:spawn_tame_adult>"),
        feet,
    )
}

fn flag(a: &mut Arena, mob: Entity, flag: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(flag).unwrap()
}

fn look(world: &World, mob: Entity) -> (i32, i32) {
    let metadata = world.get::<EntityMetadata>(mob).unwrap();
    (
        appearance_id(metadata, ids::VARIANT).unwrap(),
        appearance_id(metadata, ids::MARK_VARIANT).unwrap(),
    )
}

/// Health, speed and jump.
fn stats(world: &World, mob: Entity) -> [f32; 3] {
    [
        world.get::<Health>(mob).unwrap().max,
        world.get::<MovementConfig>(mob).unwrap().value,
        world.get::<JumpStrength>(mob).unwrap().0,
    ]
}

fn held(a: &mut Arena) -> (String, u8) {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    let stack = inventory.0.item(0).unwrap();
    (stack.item_id().to_owned(), stack.count)
}

fn worn(a: &mut Arena, mob: Entity) -> Vec<String> {
    let inventory = a.world().get::<MobInventory>(mob).unwrap();
    let names = inventory.slots().iter().map(|stack| {
        if stack.is_empty() {
            String::new()
        } else {
            stack.item_id().to_owned()
        }
    });
    names.collect()
}

fn dropped(a: &mut Arena) -> Vec<(String, u32)> {
    let mut drops = a.take_drops();
    drops.sort();
    drops
}

fn sounds(packets: &[McpePacketData]) -> Vec<String> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .collect()
}

// ----- as they appear -----

fn native(bytes: &[u8]) -> AddActorPacket {
    assert_eq!(bytes[0], 0x0d);
    let mut input = &bytes[1..];
    let packet = AddActorPacket::decode(&mut input, ()).unwrap();
    assert!(input.is_empty());
    packet
}

macro_rules! summon {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../../bds-extractor/captures/1.26.71/operator/summons/",
            $name,
            ".bin"
        ))
    };
}

/// A summoned one of each, the horse and the donkey young, is shown as BDS 1.26.71 shows it: the same actor
/// data (box, scale, flags, sound interval, buoyancy, ...) and the same
/// attributes with the same bounds. What a mob draws for itself (its look,
/// and the stats its definition gives a range for) lies in the same range.
#[test]
fn horses_are_shown_as_the_native_summons_are() {
    type Ranges = [Option<(f32, f32)>; 3];
    let drawn: Ranges = [Some((15.0, 30.0)), None, None];
    let cases: [(&str, &[u8], Ranges); 5] = [
        (
            HORSE,
            summon!("horse"),
            [Some((15.0, 30.0)), Some((0.1125, 0.3375)), Some((0.4, 1.0))],
        ),
        (DONKEY, summon!("donkey"), drawn),
        (MULE, summon!("mule"), drawn),
        (
            ZOMBIE_HORSE,
            summon!("zombie_horse"),
            [None, Some((0.205, 0.275)), Some((0.5, 0.7))],
        ),
        (
            SKELETON_HORSE,
            summon!("skeleton_horse"),
            [None, None, Some((0.4, 1.0))],
        ),
    ];
    for (identifier, capture, ranges) in cases {
        let native = native(capture);
        let mut a = field(1, GameMode::Creative);
        let young = matches!(identifier, HORSE | DONKEY);
        let mob = a.spawn(identifier, DVec3::new(105.5, 136.0, -25.5), young);
        let world = a.world();
        let ours = add_actor_packet(
            identifier,
            world.get::<RuntimeId>(mob).unwrap().0,
            world.get::<Position>(mob).unwrap().0,
            world.get::<Velocity>(mob).unwrap().0,
            world.get::<Rotation>(mob).unwrap(),
            true,
            world.get::<EntityMetadata>(mob).unwrap(),
            world.get::<ActorProperties>(mob).unwrap(),
            world.get::<ActorAttributes>(mob).unwrap(),
        );
        assert_eq!(ours.actor_type, native.actor_type);
        assert_eq!(
            ours.attributes_list.len(),
            native.attributes_list.len(),
            "{identifier}"
        );
        for (our, their) in ours.attributes_list.iter().zip(&native.attributes_list) {
            assert_eq!(our.attribute_name, their.attribute_name, "{identifier}");
            let name = our.attribute_name.to_string();
            let range = match name.as_str() {
                "minecraft:health" => ranges[0],
                "minecraft:movement" => ranges[1],
                "minecraft:horse.jump_strength" => ranges[2],
                _ => None,
            };
            let Some((low, high)) = range else {
                assert_eq!(our, their, "{identifier}");
                continue;
            };
            for value in [our.current_value, their.current_value] {
                assert!(
                    (low..=high).contains(&value),
                    "{identifier} {name}: {value}"
                );
            }
            assert_eq!(our.min_value, their.min_value, "{identifier} {name}");
            if name != "minecraft:health" {
                assert_eq!(our.max_value, their.max_value, "{identifier} {name}");
            }
        }
        let shown = |packet: &AddActorPacket| -> Vec<(u32, DataItemEntryPayload)> {
            packet
                .actor_data
                .data
                .iter()
                .filter(|entry| {
                    identifier != HORSE || ![ids::VARIANT, ids::MARK_VARIANT].contains(&entry.id)
                })
                .map(|entry| (entry.id, entry.payload.clone()))
                .collect()
        };
        assert_eq!(shown(&ours), shown(&native), "{identifier}");
    }
}

/// `health`, `movement`, `horse.jump_strength`, `variant`, `mark_variant`:
/// horses differ, over the whole authored range, with all seven coats and
/// five markings.
#[test]
fn every_horse_draws_its_own_stats_and_look() {
    let mut a = field(2, GameMode::Creative);
    let mut looks = (BTreeSet::new(), BTreeSet::new());
    let mut seen = [[f32::MAX, f32::MIN]; 3];
    for _ in 0..300 {
        let horse = a.adult(HORSE, HERE);
        let world = a.world();
        let (coat, marks) = look(world, horse);
        looks.0.insert(coat);
        looks.1.insert(marks);
        for (seen, value) in seen.iter_mut().zip(stats(world, horse)) {
            *seen = [seen[0].min(value), seen[1].max(value)];
        }
        let health = world.get::<Health>(horse).unwrap();
        assert_eq!(health.current, health.max);
        assert_eq!(health.max.fract(), 0.0);
        world.despawn(horse);
    }
    assert_eq!(looks.0, (0..7).collect());
    assert_eq!(looks.1, (0..5).collect());
    for ([low, high], (first, last)) in
        seen.into_iter()
            .zip([(15.0, 30.0), (0.1125, 0.3375), (0.4, 1.0)])
    {
        assert!(first <= low && high <= last, "{low} to {high}");
        assert!(high - low > 0.9 * (last - first), "{low} to {high}");
    }
}

// ----- taming -----

/// `tamemount` `feed_items`, `healable`: a wild mount eats to get well first and
/// only then to get calmer, without an end
/// (`mounts_measured::wild_mounts_eat_as_on_bds` compares each food).
#[test]
fn wild_mounts_eat_until_they_are_well_and_then_get_calmer() {
    for (identifier, food, gain, heals) in [
        (HORSE, "minecraft:apple", 3, 3.0),
        (DONKEY, "minecraft:wheat", 3, 2.0),
        (MULE, "minecraft:golden_apple", 10, 10.0),
        (ZOMBIE_HORSE, "minecraft:red_mushroom", 10, 3.0),
    ] {
        let mut a = field(3, GameMode::Survival);
        let mount = a.adult(identifier, HERE);
        let world = a.world();
        world.entity_mut(mount).insert(Temper(99));
        let mut health = world.get_mut::<Health>(mount).unwrap();
        let full = health.max;
        health.current = full - heals - 1.0;
        let state = |a: &mut Arena| {
            let world = a.world();
            let temper = world.get::<Temper>(mount).unwrap().0;
            (temper, world.get::<Health>(mount).unwrap().current)
        };
        a.hold(food, 6);
        for expected in [
            (99, full - 1.0),
            (99, full),
            (99 + gain, full),
            (99 + 2 * gain, full),
        ] {
            a.interact(mount);
            assert_eq!(state(&mut a), expected, "{identifier}");
        }
        assert_eq!(held(&mut a).1, 2);
    }
}

/// `tamemount` `auto_reject_items`: a wild mount takes no saddle, rears, and
/// lets nobody on; the saddle stays in the hand.
#[test]
fn wild_mounts_refuse_a_saddle_and_whoever_brings_it() {
    for identifier in WILD {
        let mut a = field(4, GameMode::Survival);
        let mount = a.adult(identifier, HERE);
        let player = a.player;
        a.packets();
        a.hold(SADDLE, 1);
        // However often it is offended, it is angry once at a time.
        for _ in 0..5 {
            a.interact(mount);
            a.interact(mount);
            a.ticks(1);
        }
        assert_eq!(held(&mut a), (SADDLE.to_owned(), 1));
        assert_eq!(mount_of(a.world(), player), None, "{identifier}");
        assert!(flag(&mut a, mount, actor_flags::STANDING), "it rears");
        a.ticks(25);
        assert!(!flag(&mut a, mount, actor_flags::SADDLED));
        let sounds = sounds(&a.packets());
        let mad = sounds.iter().filter(|sound| *sound == "mad").count();
        assert_eq!(mad, 1, "{identifier}: {sounds:?}");
        assert!(!flag(&mut a, mount, actor_flags::STANDING), "comes down");
    }
}

/// Ride the wild `horse` until it throws the player off or is tamed; how far
/// it ran meanwhile.
fn ride_it_out(a: &mut Arena, horse: Entity) -> f64 {
    let player = a.player;
    let from = a.feet(horse);
    a.move_player(from + DVec3::X * 1.5);
    mount(a.world(), player, horse, Boarding::Asked).unwrap();
    let mut ran = 0.0f64;
    for _ in 0..4000 {
        a.ticks(1);
        ran = ran.max(a.feet(horse).distance(from));
        let world = a.world();
        if mount_of(world, player).is_none() || pets::is_tamed(world, horse) {
            a.ticks(2);
            return ran;
        }
    }
    panic!("the horse never made up its mind");
}

/// `behavior.run_around_like_crazy`: with no temper the mount runs with its
/// rider, throws it off and is a little calmer.
#[test]
fn wild_mounts_run_and_throw_their_rider_off() {
    for identifier in WILD {
        let mut a = field(5, GameMode::Survival);
        let player = a.player;
        let horse = a.adult(identifier, HERE);
        let mut ran = 0.0f64;
        // One ride may end before the mount got going.
        for _ in 0..6 {
            a.world().entity_mut(horse).insert(Temper(0));
            ran = ran.max(ride_it_out(&mut a, horse));
            let world = a.world();
            assert_eq!(mount_of(world, player), None);
            assert!(!pets::is_tamed(world, horse));
            assert_eq!(world.get::<Temper>(horse), Some(&Temper(5)));
        }
        assert!(ran > 0.5, "{identifier} runs about");
    }
}

/// `tamemount` `tame_event`: with all its temper the mount is tamed for the
/// rider, who stays on. It is no wild mount any more and has room for a
/// saddle.
#[test]
fn calm_mounts_are_tamed_for_their_rider() {
    for identifier in WILD {
        let mut a = field(6, GameMode::Survival);
        let player = a.player;
        let horse = a.adult(identifier, HERE);
        a.world().entity_mut(horse).insert(Temper(100));
        ride_it_out(&mut a, horse);
        let world = a.world();
        assert!(pets::is_tamed(world, horse) && pets::owns(world, player, horse));
        assert_eq!(mount_of(world, player), Some(horse), "{identifier}");
        assert!(world.get::<TamemountConfig>(horse).is_none());
        assert!(world.get::<MobInventory>(horse).is_some());
    }
}

// ----- foals -----

/// Two tame animals fed golden carrots, until their baby is there.
fn breed(a: &mut Arena, parents: [Entity; 2]) -> Entity {
    let world = a.world();
    let known: Vec<Entity> = world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .collect();
    a.hold("minecraft:golden_carrot", 2);
    for parent in parents {
        a.interact(parent);
        assert!(a.world().get::<InLove>(parent).is_some());
    }
    for _ in 0..590 {
        a.ticks(1);
        let world = a.world();
        let baby = world
            .query_filtered::<Entity, With<MobKind>>()
            .iter(world)
            .find(|mob| !known.contains(mob));
        if let Some(baby) = baby {
            return baby;
        }
    }
    panic!("no baby");
}

/// `behavior.breed`, `breedable`, `offspring`: a horse and a donkey have a
/// mule, two horses a horse and two donkeys a donkey; it is wild and nobody's.
#[test]
fn a_horse_and_a_donkey_have_a_mule() {
    for (kinds, baby_kind) in [
        ([HORSE, DONKEY], MULE),
        ([DONKEY, HORSE], MULE),
        ([HORSE, HORSE], HORSE),
        ([DONKEY, DONKEY], DONKEY),
    ] {
        let mut a = field(6, GameMode::Survival);
        let parents = [
            tame(&mut a, kinds[0], HERE),
            tame(&mut a, kinds[1], HERE + DVec3::X * 4.0),
        ];
        let baby = breed(&mut a, parents);
        let world = a.world();
        let kind = world.get::<MobKind>(baby).unwrap();
        assert_eq!(&*kind.0.identifier, baby_kind);
        assert!(!pets::is_tamed(world, baby));
        assert!(flag(&mut a, baby, actor_flags::BABY));
    }
}

/// A wild horse falls in love with nobody, whatever it is fed.
#[test]
fn a_wild_horse_does_not_breed() {
    let mut a = field(7, GameMode::Survival);
    let horse = a.adult(HORSE, HERE);
    a.world().entity_mut(horse).insert(Temper(0));
    a.hold("minecraft:golden_carrot", 1);
    a.interact(horse);
    let world = a.world();
    assert!(world.get::<InLove>(horse).is_none());
    assert_eq!(world.get::<Temper>(horse), Some(&Temper(5)));
}

/// Give `mob` the look of the event `look`.
fn paint(a: &mut Arena, mob: Entity, look: &str) {
    let world = a.world();
    let kind = world.get::<MobKind>(mob).unwrap().0.clone();
    let event = kind.events.event(look).unwrap();
    fire_event(world, mob, &event, None).unwrap();
    apply_pending_definitions(world);
}

/// The baby two animals have at once.
fn foal_of(a: &mut Arena, parents: [Entity; 2]) -> Entity {
    let world = a.world();
    for parent in parents {
        world.entity_mut(parent).insert(InLove {
            until_tick: u64::MAX,
            player: None,
        });
    }
    let mate = MateRequest {
        a: parents[0],
        b: parents[1],
    };
    world.resource_mut::<Messages<MateRequest>>().write(mate);
    a.ticks(1);
    let world = a.world();
    let foals: Vec<Entity> = world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .filter(|mob| !parents.contains(mob))
        .collect();
    assert_eq!(foals.len(), 1);
    foals[0]
}

/// A coat that comes with more than the coat, as the fox's does, is handed on
/// whole; a group of the same coat that the parent does not wear is not.
#[test]
fn a_coat_that_brings_more_than_a_look_is_inherited() {
    const BLACK: &str = "minecraft:base_black";
    let mut horse = (**unastar_data::actor_definitions::get(HORSE).unwrap()).clone();
    let damage = |points: i32| serde_json::json!({ "damage": points });
    let coat = horse.component_groups.get_mut(BLACK).unwrap();
    let mut unworn = coat.clone();
    coat.insert("minecraft:attack".into(), damage(3));
    unworn.insert("minecraft:attack".into(), damage(9));
    horse
        .component_groups
        .insert("another_black".into(), unworn);
    let mut a = field(24, GameMode::Survival);
    super::anger::install(a.world(), horse);
    let parents = [HERE, HERE + DVec3::X * 3.0].map(|at| tame(&mut a, HORSE, at));
    for parent in parents {
        paint(&mut a, parent, "minecraft:make_black");
    }
    let mut black = 0;
    for _ in 0..40 {
        let foal = foal_of(&mut a, parents);
        let world = a.world();
        if look(world, foal).0 == 4 {
            black += 1;
            let attack = world.get::<AttackConfig>(foal).unwrap();
            assert_eq!(attack, world.get::<AttackConfig>(parents[0]).unwrap());
        }
        world.despawn(foal);
    }
    // One in nine draws another coat.
    assert!((28..=40).contains(&black), "{black} of 40");
}

/// Marks are inherited only where `mutation_factor.extra_variant` is authored:
/// the mooshroom's say what flower it was fed, which is not its calf's.
#[test]
fn a_fed_mooshrooms_calf_is_brown_but_not_fed() {
    let mut a = field(25, GameMode::Survival);
    let parents = [HERE, HERE + DVec3::X * 3.0].map(|at| a.adult("minecraft:mooshroom", at));
    for parent in parents {
        paint(&mut a, parent, "minecraft:become_brown");
        paint(&mut a, parent, "minecraft:ate_allium");
        assert_eq!(look(a.world(), parent), (1, 7));
    }
    for _ in 0..10 {
        let calf = foal_of(&mut a, parents);
        let world = a.world();
        let (coat, fed) = look(world, calf);
        assert!(coat == 1 && fed != 7, "{coat} {fed}");
        world.despawn(calf);
    }
}

/// `deny_parents_variant`: now and then (0.00098 of the time, here always) the
/// calf of two of one colour has the other one; one of two colours takes a
/// parent's.
#[test]
fn a_calf_may_have_neither_parents_colour() {
    let mut a = field(26, GameMode::Survival);
    let parents = [HERE, HERE + DVec3::X * 3.0].map(|at| a.adult("minecraft:mooshroom", at));
    for parent in parents {
        let mut parent = a.world().entity_mut(parent);
        let mut config = parent.get_mut::<OffspringConfig>().unwrap();
        assert_eq!(config.denied, Some((0.00098, 0, 1)));
        config.denied = Some((1.0, 0, 1));
    }
    for (colour, calves) in [("minecraft:become_brown", 0), ("minecraft:become_red", 1)] {
        for parent in parents {
            paint(&mut a, parent, colour);
        }
        let calf = foal_of(&mut a, parents);
        let world = a.world();
        assert_eq!(look(world, calf).0, calves, "{colour}");
        world.despawn(calf);
    }
}

/// `offspring` `mutation_factor`, `parent_centric_attribute_blending`: most
/// foals look like a parent, some do not, and their stats lie around their
/// parents', inside the authored ranges.
#[test]
fn foals_take_after_their_parents() {
    let mut a = field(8, GameMode::Survival);
    let parents = [HERE, HERE + DVec3::X * 3.0].map(|at| tame(&mut a, HORSE, at));
    for (parent, coat) in parents
        .into_iter()
        .zip(["minecraft:make_black", "minecraft:make_gray"])
    {
        paint(&mut a, parent, coat);
        let mut parent = a.world().entity_mut(parent);
        parent.insert(MovementConfig { value: 0.3 });
        crate::entity::mob::mounts::stats::set_jump_strength(&mut parent, 0.9);
    }
    let (mut like_a_parent, mut other) = (0, 0);
    for _ in 0..300 {
        let foal = foal_of(&mut a, parents);
        let world = a.world();
        let (coat, _) = look(world, foal);
        assert!((0..7).contains(&coat));
        if [4, 5].contains(&coat) {
            like_a_parent += 1;
        } else {
            other += 1;
        }
        let [health, speed, jump] = stats(world, foal);
        assert!((15.0..=30.0).contains(&health) && health.fract() == 0.0);
        // Parents alike: half of 0.3 of the range to either side.
        assert!((speed - 0.3).abs() <= 0.15 * 0.225 + 1e-6, "{speed}");
        assert!((0.81 - 1e-6..=1.0).contains(&jump), "{jump}");
        world.despawn(foal);
    }
    // 0.111 mutate, two in seven of those into a parent's coat: 8 % differ.
    assert!((8..=45).contains(&other), "{other} of {like_a_parent}");
}

/// `behavior.follow_parent`, `ageable`: a foal follows an adult, and grows up
/// on five golden apples; the undead ones stay small.
#[test]
fn foals_follow_and_grow_up_on_food() {
    for identifier in [HORSE, DONKEY, MULE, ZOMBIE_HORSE, SKELETON_HORSE] {
        let mut a = field(9, GameMode::Survival);
        let adult = a.adult(identifier, HERE);
        a.world().entity_mut(adult).remove::<MobBrain>();
        let foal = a.spawn(identifier, HERE + DVec3::X * 6.0, true);
        a.world().entity_mut(foal).remove::<RandomStrollGoal>();
        a.move_player(AWAY);
        a.ticks(200);
        let distance = a.feet(foal).distance(HERE);
        assert!(distance < 4.0, "{identifier}: {distance} blocks away");
        let at = a.feet(foal);
        a.move_player(at + DVec3::X * 1.5);
        a.hold("minecraft:golden_apple", 5);
        for _ in 0..5 {
            a.interact(foal);
            a.ticks(2);
        }
        let grows = ![ZOMBIE_HORSE, SKELETON_HORSE].contains(&identifier);
        assert_eq!(
            !flag(&mut a, foal, actor_flags::BABY),
            grows,
            "{identifier}"
        );
        assert_eq!(a.world().get::<TamemountConfig>(foal).is_some(), grows);
    }
}

/// `behavior.tempt`, `jump.static`, `behavior.panic`: they come for their
/// food, up a block, and run from a hurt (the zombie horse does not).
#[test]
fn horses_come_for_food_and_run_when_hurt() {
    let stone = block("minecraft:stone");
    for (identifier, food) in [
        (HORSE, "minecraft:golden_carrot"),
        (DONKEY, "minecraft:golden_carrot"),
        (MULE, "minecraft:golden_apple"),
        (ZOMBIE_HORSE, "minecraft:red_mushroom"),
    ] {
        let mut a = arena(21, Difficulty::Normal, GameMode::Creative, |pos| {
            (pos.y == 64 && pos.x >= 4).then_some(stone)
        });
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let mob = a.adult(identifier, HERE);
        a.world().entity_mut(mob).remove::<RandomStrollGoal>();
        a.move_player(DVec3::new(8.5, SURFACE + 1.0, 0.5));
        a.hold(food, 1);
        let climbed = (0..600).any(|_| {
            a.ticks(1);
            a.feet(mob).y == SURFACE + 1.0
        });
        assert!(climbed, "{identifier} at {}", a.feet(mob));
        a.hold("minecraft:dirt", 1);
        let from = a.feet(mob);
        let hurt = Hit {
            damage: 1.0,
            cause: ActorDamageCause::Magic,
            ..BLOW
        };
        combat::hurt_mob(a.world(), mob, hurt);
        let (mut panicked, mut ran) = (false, 0.0f64);
        for _ in 0..60 {
            a.ticks(1);
            panicked |= a.world().get::<MobBrain>(mob).unwrap().is_panicking();
            ran = ran.max(a.feet(mob).distance(from));
        }
        let panics = identifier != ZOMBIE_HORSE;
        assert_eq!(panicked, panics, "{identifier}");
        assert!(!panics || ran > 1.0, "{identifier} ran {ran}");
    }
}

/// `buoyant`: without the goal that swims up, a horse still comes to float
/// with its back out of the water; a skeleton horse, which has no such
/// component, sinks.
#[test]
fn horses_float_and_a_skeleton_horse_sinks() {
    let (water, stone) = (block("minecraft:water"), block("minecraft:stone"));
    for identifier in [HORSE, DONKEY, MULE, ZOMBIE_HORSE, SKELETON_HORSE] {
        let mut a = arena(
            22,
            Difficulty::Normal,
            GameMode::Creative,
            |pos| match pos.y {
                55 => Some(stone),
                56..=63 => Some(water),
                _ => None,
            },
        );
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let mob = a.adult(identifier, DVec3::new(0.5, 59.0, 0.5));
        a.world()
            .entity_mut(mob)
            .remove::<(FloatGoal, RandomStrollGoal)>();
        a.ticks(300);
        let world = a.world();
        let height = world.get::<PhysicsBody>(mob).unwrap().height;
        let feet = a.feet(mob).y;
        if identifier == SKELETON_HORSE {
            assert!((feet - 56.0).abs() < 1e-6, "{feet}");
        } else {
            let floats = SURFACE - 0.75 * height..SURFACE - 0.25 * height;
            assert!(floats.contains(&feet), "{identifier} at {feet}");
        }
    }
}

/// `behavior.float` `time_under_water_to_dismount_passengers`: two seconds
/// under water take the rider off, not less.
#[test]
fn a_rider_is_lost_two_seconds_under_water() {
    let (water, stone) = (block("minecraft:water"), block("minecraft:stone"));
    // A flooded cellar: the horse cannot come up for air.
    let mut a = arena(
        23,
        Difficulty::Normal,
        GameMode::Creative,
        |pos| match pos.y {
            55 | 60..=63 => Some(stone),
            56..=59 => Some(water),
            _ => None,
        },
    );
    let player = a.player;
    let horse = tame(&mut a, HORSE, DVec3::new(0.5, 56.0, 0.5));
    mount(a.world(), player, horse, Boarding::Placed).unwrap();
    a.ticks(35);
    assert_eq!(mount_of(a.world(), player), Some(horse));
    a.ticks(10);
    assert_eq!(mount_of(a.world(), player), None);
}

// ----- equipment -----

/// `equippable`, `interact`, `is_saddled`: a tame horse, dead or alive, is
/// given a saddle and armour from the hand, one of each; shears take them off again, armour
/// first. Every item is in exactly one place all the while.
#[test]
fn saddle_and_armour_go_on_and_come_off_once() {
    for identifier in [HORSE, ZOMBIE_HORSE] {
        let mut a = field(10, GameMode::Survival);
        let horse = tame(&mut a, identifier, HERE);
        a.ticks(1);
        a.packets();
        a.hold(SADDLE, 1);
        a.interact(horse);
        assert_eq!(worn(&mut a, horse), [SADDLE, ""]);
        assert_eq!(held(&mut a).1, 0, "the saddle left the hand");
        a.ticks(1);
        assert!(flag(&mut a, horse, actor_flags::SADDLED));
        assert!(flag(&mut a, horse, actor_flags::CAN_POWER_JUMP));
        assert!(sounds(&a.packets()).contains(&"saddle".to_owned()));
        // A second one stays in the hand (the click mounts instead).
        a.hold(SADDLE, 1);
        a.interact(horse);
        assert_eq!(held(&mut a), (SADDLE.to_owned(), 1));
        let player = a.player;
        crate::entity::riding::dismount(a.world(), player, crate::entity::riding::Leave::Asked);
        a.move_player(NEAR);

        a.hold(ARMOUR, 1);
        a.interact(horse);
        assert_eq!(worn(&mut a, horse), [SADDLE, ARMOUR]);
        a.ticks(1);
        let shown = a.packets().into_iter().any(
            |packet| matches!(packet, McpePacketData::MobArmorEquipmentPacket(p) if p.body.id != 0),
        );
        assert!(shown, "viewers see the armour");

        a.hold("minecraft:shears", 1);
        assert!(dropped(&mut a).is_empty());
        a.interact(horse);
        a.interact(horse);
        assert_eq!(worn(&mut a, horse), [SADDLE, ""], "once a tick");
        assert_eq!(dropped(&mut a), [(ARMOUR.to_owned(), 1)]);
        a.ticks(1);
        a.interact(horse);
        a.ticks(1);
        assert_eq!(worn(&mut a, horse), ["", ""]);
        assert_eq!(dropped(&mut a), [(SADDLE.to_owned(), 1)]);
        assert!(!flag(&mut a, horse, actor_flags::SADDLED));
    }
}

/// Horse armour takes its share of a blow, and keeps a zombie horse from
/// burning in the sun.
#[test]
fn horse_armour_protects() {
    let mut a = field(11, GameMode::Creative);
    let mut lost = |armour: Option<&str>| {
        let horse = tame(&mut a, HORSE, HERE);
        let world = a.world();
        if let Some(armour) = armour {
            let armour = crate::server::game::world_stack(world, armour, 1).unwrap();
            assert!(storage::equip(world, horse, BODY_SLOT, armour));
        }
        let lost = combat::hurt_mob(world, horse, BLOW);
        world.despawn(horse);
        lost
    };
    assert_eq!(lost(None), 10.0);
    let (leather, diamond) = (
        lost(Some("minecraft:leather_horse_armor")),
        lost(Some("minecraft:diamond_horse_armor")),
    );
    assert!(diamond < leather && leather < 10.0, "{diamond} {leather}");

    crate::world::clock::set_time(a.world(), 6_000);
    for armoured in [false, true] {
        let horse = tame(&mut a, ZOMBIE_HORSE, HERE);
        if armoured {
            let world = a.world();
            let armour = crate::server::game::world_stack(world, ARMOUR, 1).unwrap();
            assert!(storage::equip(world, horse, BODY_SLOT, armour));
        }
        a.ticks(6);
        let burns = combat::fire::is_burning(a.world(), horse);
        assert_eq!(burns, !armoured);
        a.world().despawn(horse);
    }
}

/// `is_chested`, `inventory`, death: a donkey or mule given a chest
/// carries things, and all of it, chest and saddle too, falls once when it
/// dies.
#[test]
fn a_dying_donkey_or_mule_drops_what_it_carries_once() {
    for identifier in [DONKEY, MULE] {
        let mut a = field(12, GameMode::Survival);
        let donkey = tame(&mut a, identifier, HERE);
        a.hold("minecraft:chest", 2);
        a.interact(donkey);
        a.ticks(1);
        assert!(flag(&mut a, donkey, actor_flags::CHESTED));
        assert_eq!(held(&mut a).1, 1, "one chest used");
        a.hold(SADDLE, 1);
        a.interact(donkey);
        let world = a.world();
        let dirt = crate::server::game::world_stack(world, "minecraft:dirt", 40).unwrap();
        storage::change(world, donkey, None, |inventory| {
            inventory.set(15, dirt);
        });
        let blow = Hit {
            damage: 1000.0,
            ..BLOW
        };
        assert!(combat::hurt_mob(world, donkey, blow) > 0.0);
        a.ticks(1);
        assert!(a.world().get::<Dead>(donkey).is_some());
        let mut drops = dropped(&mut a);
        drops.retain(|(item, _)| item != "minecraft:leather");
        assert_eq!(
            drops,
            [
                ("minecraft:chest".to_owned(), 1),
                ("minecraft:dirt".to_owned(), 40),
                (SADDLE.to_owned(), 1),
            ]
        );
        a.ticks(30);
        assert!(dropped(&mut a).is_empty());
        assert!(a.world().get_entity(donkey).is_err());
    }
}

/// Component groups that take the inventory away leave its items on the
/// ground.
#[test]
fn an_inventory_that_goes_drops_its_items() {
    let mut a = field(13, GameMode::Survival);
    let horse = tame(&mut a, HORSE, HERE);
    a.hold(SADDLE, 1);
    a.interact(horse);
    let world = a.world();
    let kind = world.get::<MobKind>(horse).unwrap().0.clone();
    let group = kind.definition.group("minecraft:horse_tamed").unwrap();
    crate::entity::definition::queue_group_change(
        world,
        horse,
        crate::entity::definition::GroupChange::Remove(group),
    )
    .unwrap();
    apply_pending_definitions(world);
    assert!(world.get::<MobInventory>(horse).is_none());
    assert_eq!(dropped(&mut a), [(SADDLE.to_owned(), 1)]);
}

// ----- the saved record -----

fn record(bytes: &[u8]) -> tag::Compound {
    match NBTTag::read(&mut &bytes[..], LittleEndian).unwrap() {
        NBTTag::Compound(root) => root,
        other => panic!("{other:?}"),
    }
}

fn bytes(root: tag::Compound) -> Vec<u8> {
    let mut out = Vec::new();
    NBTTag::Compound(root)
        .write(&mut out, LittleEndian)
        .unwrap();
    out
}

/// A horse comes back from its record as it was: stats, look, temper, owner,
/// saddle and armour, each once.
#[test]
fn a_saved_horse_comes_back_as_it_was() {
    let mut a = field(14, GameMode::Survival);
    let wild = a.adult(HORSE, HERE);
    a.world().entity_mut(wild).insert(Temper(42));
    let tamed = tame(&mut a, HORSE, HERE);
    for item in [SADDLE, ARMOUR] {
        a.hold(item, 1);
        a.interact(tamed);
        a.ticks(1);
    }
    let player = a.player;
    assert!(pets::own(a.world(), tamed, player, None));
    for (horse, is_tame) in [(wild, false), (tamed, true)] {
        let world = a.world();
        let before = (stats(world, horse), look(world, horse));
        let saved = encode_for_tests(world, horse);
        world.despawn(horse);
        let horse = restore_mob(world, &saved).unwrap();
        assert_eq!((stats(world, horse), look(world, horse)), before);
        a.ticks(2);
        assert!(dropped(&mut a).is_empty());
        let again = encode_for_tests(a.world(), horse);
        let (first, second) = (record(&saved), record(&again));
        for tag in ["Temper", "ChestItems", "definitions", "OwnerUUID"] {
            assert_eq!(first.0.get(tag), second.0.get(tag), "{tag}");
        }
        if is_tame {
            assert_eq!(worn(&mut a, horse), [SADDLE, ARMOUR]);
            assert!(flag(&mut a, horse, actor_flags::SADDLED));
            assert!(pets::owns(a.world(), player, horse));
        } else {
            assert_eq!(a.world().get::<Temper>(horse), Some(&Temper(42)));
        }
    }
}

/// A record with the tags the public description of Bedrock's format gives a
/// horse, none of ours: it loads, saddle, stats and all. What it claims beyond
/// the definition's ranges is brought into them.
#[test]
fn a_record_in_bedrocks_form_loads_and_cannot_cheat() {
    let attribute = |name: &str, base: f32, max: f32| {
        NBTTag::Compound(
            tag::Compound::builder()
                .with_string("Name", name)
                .with_float("Base", base)
                .with_float("Current", base)
                .with_float("Max", max)
                .with_float("Min", 0.0)
                .build(),
        )
    };
    let mut a = field(15, GameMode::Survival);
    for (saved, expected) in [
        ([22.0, 0.25, 0.75], [Some(22.0), Some(0.25), Some(0.75)]),
        ([9e9, 50.0, 9.0], [Some(30.0), Some(0.3375), Some(1.0)]),
        // An infinite speed is none: the horse keeps the one it drew.
        ([22.0, f32::INFINITY, -3.0], [Some(22.0), None, Some(0.4)]),
    ] {
        let horse = tame(&mut a, HORSE, HERE);
        let world = a.world();
        let mut root = record(&encode_for_tests(world, horse));
        world.despawn(horse);
        let list = |values: Vec<NBTTag>| NBTTag::List(tag::List(values));
        let text = |value: &str| NBTTag::String(value.into());
        root.0.insert(
            "definitions".into(),
            list(vec![
                text("+minecraft:horse"),
                text("+minecraft:horse_adult"),
                text("+minecraft:base_brown"),
                text("+minecraft:markings_white_dots"),
                text("+minecraft:horse_tamed"),
                text("+minecraft:horse_saddled"),
            ]),
        );
        root.0.insert(
            "Attributes".into(),
            list(vec![
                attribute("minecraft:health", saved[0], saved[0]),
                attribute("minecraft:movement", saved[1], f32::MAX),
                attribute("minecraft:horse.jump_strength", saved[2], f32::MAX),
            ]),
        );
        let saddle = tag::Compound::builder()
            .with_string("Name", SADDLE)
            .with_byte("Count", 1u8)
            .with_short("Damage", 0i16)
            .with_byte("WasPickedUp", 0u8)
            .with_byte("Slot", 0u8)
            .build();
        root.0
            .insert("ChestItems".into(), list(vec![NBTTag::Compound(saddle)]));
        root.0.remove("OwnerUUID");
        // The look follows from the groups; these are of the horse it was made from.
        root.0.remove("Variant");
        root.0.remove("MarkVariant");
        let horse = restore_mob(a.world(), &bytes(root)).unwrap();
        a.ticks(1);
        assert_eq!(worn(&mut a, horse), [SADDLE, ""]);
        assert!(flag(&mut a, horse, actor_flags::SADDLED));
        assert!(flag(&mut a, horse, actor_flags::TAMED));
        let world = a.world();
        assert_eq!(look(world, horse), (3, 3));
        for (value, expected) in stats(world, horse).into_iter().zip(expected) {
            match expected {
                Some(expected) => assert_eq!(value, expected),
                None => assert!((0.1125..=0.3375).contains(&value)),
            }
        }
        world.despawn(horse);
    }
}

// ----- undead horses -----

/// The zombie horseman of the spawn rules: the zombie stays on, and once it
/// is off the horse can be put on a lead (`addrider`, `environment_sensor`,
/// `is_controlling_passenger_family`).
#[test]
fn a_zombie_horse_keeps_its_rider_and_can_be_led_without_one() {
    let mut a = field(16, GameMode::Creative);
    let horse = spawn(
        &mut a,
        "minecraft:zombie_horse<minecraft:spawn_adult_with_rider>",
        HERE,
    );
    a.ticks(400);
    let riders = riders_of(a.world(), horse).to_vec();
    assert_eq!(riders.len(), 1, "still ridden");
    let kind = a.world().get::<MobKind>(riders[0]).unwrap();
    assert_eq!(&*kind.0.identifier, "minecraft:zombie");
    assert!(a.world().get::<LeashableConfig>(horse).is_none());
    a.world().despawn(riders[0]);
    a.ticks(3);
    assert!(a.world().get::<LeashableConfig>(horse).is_some());
}

fn horsemen(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == SKELETON_HORSE)
        .map(|(horse, _)| horse)
        .collect()
}

/// `behavior.skeleton_horse_trap`: nothing happens until a player is within
/// ten blocks; then a flash, and four skeletons on horses in the trap's place,
/// once.
#[test]
fn a_skeleton_trap_springs_once_when_a_player_comes_near() {
    let mut a = field(17, GameMode::Survival);
    let player = a.player;
    a.world().entity_mut(player).insert(Health::new(10_000.0));
    a.move_player(HERE + DVec3::X * 14.0);
    let trap = spawn(&mut a, "minecraft:skeleton_horse<minecraft:set_trap>", HERE);
    a.world().entity_mut(trap).remove::<MobBrain>();
    a.ticks(40);
    assert_eq!(horsemen(&mut a), [trap]);
    a.packets();
    a.move_player(HERE + DVec3::X * 8.0);
    a.ticks(2);
    let bolts = a
        .packets()
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::AddActorPacket(add)
                if &*add.actor_type == "minecraft:lightning_bolt")
        })
        .count();
    assert_eq!(bolts, 1);
    let horses = horsemen(&mut a);
    assert_eq!(horses.len(), 4);
    assert!(!horses.contains(&trap));
    let trap = horses[0];
    for horse in &horses {
        let riders = riders_of(a.world(), *horse).to_vec();
        assert_eq!(riders.len(), 1);
        let world = a.world();
        let gear = world.get::<MobEquipment>(riders[0]).unwrap();
        assert_eq!(gear.get(GearSlot::Mainhand).item_id(), "minecraft:bow");
        assert!(!gear.get(GearSlot::Head).is_empty());
        assert_eq!(world.get::<Health>(*horse).unwrap().current, 15.0, "unhurt");
    }
    a.ticks(20);
    assert_eq!(horsemen(&mut a).len(), 4, "it springs once");
    // `damage_sensor`: lightning does not hurt it.
    let at = a.feet(trap);
    crate::world::weather::lightning::summon(a.world(), at);
    let health = a.world().get::<Health>(trap).unwrap().current;
    assert_eq!(health, 15.0);
    // Nor is any of them a trap again when it comes from storage.
    let world = a.world();
    let saved = encode_for_tests(world, trap);
    world.despawn(trap);
    let trap = restore_mob(world, &saved).unwrap();
    assert!(world.get::<SkeletonTrap>(trap).is_none());
}

#[test]
fn a_skeleton_trap_nobody_springs_is_gone_after_its_time() {
    let mut a = field(18, GameMode::Survival);
    a.move_player(AWAY);
    let trap = spawn(&mut a, "minecraft:skeleton_horse<minecraft:set_trap>", HERE);
    let now = a.world().resource::<TickCounter>().current;
    let until = a.world().get::<SkeletonTrap>(trap).unwrap().until_tick;
    assert!((17_990..=18_000).contains(&(until - now)), "900 seconds");
    let mut waiting = a.world().get_mut::<SkeletonTrap>(trap).unwrap();
    waiting.until_tick = now + 3;
    a.ticks(5);
    assert!(a.world().get_entity(trap).is_err());
}

/// A storm leaves a trap about once in two hundred strikes per point of
/// regional difficulty (BDS 1.26.71: 32 of 1,152 on hard, 16 of 1,168 on
/// normal, each at noon of the first day), and none without `doMobSpawning`.
#[test]
fn storms_now_and_then_leave_a_trap() {
    let mut a = field(19, GameMode::Survival);
    a.move_player(AWAY);
    let world = a.world();
    world.resource_mut::<GameRules>().do_mob_spawning = true;
    for (difficulty, traps, strikes) in [
        (Difficulty::Hard, 32.0, 1152.0),
        (Difficulty::Normal, 16.0, 1168.0),
    ] {
        let regional = crate::world::regional_difficulty::regional_difficulty_at(difficulty, 6_000);
        let share = f64::from(regional) * 0.005;
        let deviation = f64::sqrt(strikes * share * (1.0 - share));
        let off = |share: f64| (traps - strikes * share).abs() / deviation;
        assert!(off(share) < 2.0 && off(2.0 * share) > 4.0, "{difficulty:?}");
    }
    let share = f64::from(regional_difficulty(world)) * 0.005;
    assert!(share > 0.005);
    let mut rng = rand::rngs::StdRng::seed_from_u64(4);
    let strikes = 6_000_i32;
    let mut left = 0_i32;
    for _ in 0..strikes {
        if trap::left_by_storm(world, HERE, &mut rng) {
            left += 1;
            let mut horses = world.query_filtered::<Entity, With<SkeletonTrap>>();
            let horses: Vec<Entity> = horses.iter(world).collect();
            assert_eq!(horses.len(), 1);
            world.despawn(horses[0]);
        }
    }
    let expected = share * f64::from(strikes);
    let deviation = (expected * (1.0 - share)).sqrt();
    assert!(
        (f64::from(left) - expected).abs() < 4.0 * deviation,
        "{left} traps, {expected} expected"
    );
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    assert!((0..2_000).all(|_| !trap::left_by_storm(world, HERE, &mut rng)));
}
