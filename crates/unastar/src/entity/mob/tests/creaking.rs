//! The creaking and its heart: it stands still while a player looks at it and
//! hunts one who looks away, takes no damage while a heart keeps it, and comes
//! and goes with the night and the heart (`server::game::creaking_heart`). No
//! capture shows one acting: what is checked is the vanilla definition's groups
//! and events, driven through ticks, block changes and a player's hits.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;

use super::facets::{Arena, SURFACE, arena_of, block};
use crate::entity::components::{ArmourInventory, GameMode, Health, Position, Rotation};
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::components::{Home, HomeRange};
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::world_stack;
use crate::world::clock::set_time;
use crate::world::rules::{Difficulty, GameRules};

const CREAKING: &str = "minecraft:creaking";
const LOG: &str = "minecraft:pale_oak_log";
const HEART: IVec3 = IVec3::new(0, 65, 0);
const NOON: i64 = 6_000;
const MIDNIGHT: i64 = 18_000;

/// A flat arena at a midnight that stays, its player in `mode` and tough enough
/// to outlive the test. Hearts call nobody without `doMobSpawning`.
fn grove(seed: u64, mode: GameMode, spawning: bool) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, 3, |_| None);
    let player = a.player;
    let world = a.world();
    let mut rules = world.resource_mut::<GameRules>();
    rules.do_daylight_cycle = false;
    rules.do_mob_spawning = spawning;
    world.entity_mut(player).insert(Health::new(10_000.0));
    a
}

/// Place `name` as a player or a command would.
fn put(a: &mut Arena, pos: IVec3, name: &str) {
    set_block(a.world(), pos, block(name), false);
}

/// A heart between two logs at [`HEART`].
fn root(a: &mut Arena) {
    put(a, HEART - IVec3::Y, LOG);
    put(a, HEART + IVec3::Y, LOG);
    put(a, HEART, "minecraft:creaking_heart");
}

fn heart_state(a: &mut Arena) -> &'static str {
    let world = a.world();
    let state = world.block_at(HEART).unwrap();
    let block = world.registry().get_by_runtime_id(state).unwrap();
    match block.state_value(state, "creaking_heart_state") {
        Some(StateValue::Str(state)) => state,
        other => panic!("{}: {other:?}", block.string_id),
    }
}

fn creakings(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == CREAKING)
        .map(|(entity, _)| entity)
        .collect()
}

/// Tick until the heart has its creaking.
fn called(a: &mut Arena) -> Entity {
    for _ in 0..200 {
        a.ticks(1);
        if let [creaking] = creakings(a)[..] {
            return creaking;
        }
    }
    panic!("the heart called nobody");
}

/// Tick at most `ticks` times until `creaking` is gone; the ticks it took.
fn gone(a: &mut Arena, creaking: Entity, ticks: u32) -> Option<u32> {
    (1..=ticks).find(|_| {
        a.ticks(1);
        a.world().get_entity(creaking).is_err()
    })
}

fn mood(a: &mut Arena, creaking: Entity) -> String {
    let properties = a.world().get::<ActorProperties>(creaking).unwrap();
    properties
        .named_values()
        .find_map(|(name, value)| match value {
            NamedPropertyValue::Enum(mood) if name == "minecraft:creaking_state" => {
                Some(mood.to_owned())
            }
            _ => None,
        })
        .unwrap()
}

fn sway(a: &mut Arena, creaking: Entity) -> i32 {
    let properties = a.world().get::<ActorProperties>(creaking).unwrap();
    properties
        .named_values()
        .find_map(|(_, value)| match value {
            NamedPropertyValue::Int(ticks) => Some(ticks),
            _ => None,
        })
        .unwrap()
}

/// Turn the player's view; yaw 90 looks at -x.
fn face(a: &mut Arena, yaw: f32) {
    let player = a.player;
    a.world().entity_mut(player).insert(Rotation::new(yaw, 0.0));
}

fn punch(a: &mut Arena, creaking: Entity) {
    let feet = a.feet(creaking);
    a.move_player(feet - DVec3::X * 2.0);
    let player = a.player;
    combat::player_attack(a.world(), player, creaking, &Default::default());
}

/// The resin clumps near the heart.
fn clumps(a: &mut Arena) -> usize {
    let resin = a.world().registry().get_by_name("minecraft:resin_clump");
    let resin = resin.unwrap().id;
    let world: &World = a.world();
    let span = -3..=3;
    span.clone()
        .flat_map(|x| span.clone().map(move |y| (x, y)))
        .flat_map(|(x, y)| span.clone().map(move |z| HEART + IVec3::new(x, y, z)))
        .filter_map(|pos| world.registry().get_by_runtime_id(world.block_at(pos)?))
        .filter(|block| block.id == resin)
        .count()
}

/// `looked_at` with its events, `body_rotation_blocked`, `movement`,
/// `behavior.melee_box_attack` and `attack`: a look anywhere in its wide cone
/// makes a creaking hostile and holds it in place, whoever turns away is hunted
/// and hit, and a look stops it again. A carved pumpkin hides the look.
#[test]
fn a_creaking_moves_only_while_nobody_looks_at_it() {
    let mut a = grove(1, GameMode::Survival, false);
    let start = DVec3::new(4.5, SURFACE, 12.5);
    let player = a.player;
    face(&mut a, -90.0);
    let creaking = a.adult(CREAKING, start);
    a.ticks(5);
    assert_eq!(mood(&mut a, creaking), "neutral", "nobody looked");
    let full = a.world().get::<Health>(player).unwrap().current;

    // Fifty degrees past it is still inside the 120 degree cone.
    face(&mut a, 90.0 + 50.0);
    a.ticks(5);
    assert_eq!(mood(&mut a, creaking), "hostile_observed");
    let target = a.world().get::<AttackTarget>(creaking).map(|t| t.0);
    assert_eq!(target, Some(player));
    let held = a.feet(creaking);
    a.ticks(60);
    let moved = a.feet(creaking).distance(held);
    assert!(moved < 0.05, "it moved {moved} while looked at");

    face(&mut a, -90.0);
    a.ticks(5);
    assert_eq!(mood(&mut a, creaking), "hostile_unobserved");
    let hurt = (0..200).any(|_| {
        a.ticks(1);
        a.world().get::<Health>(player).unwrap().current < full
    });
    assert!(hurt, "it never came: {}", a.feet(creaking));
    let taken = full - a.world().get::<Health>(player).unwrap().current;
    assert_eq!(taken, 3.0, "its authored damage on normal");

    face(&mut a, 90.0);
    let feet = a.feet(creaking);
    a.move_player(feet + DVec3::X * 6.0);
    // It was running: what is left of its speed fades by the ground's friction.
    a.ticks(60);
    assert_eq!(mood(&mut a, creaking), "hostile_observed");
    let held = a.feet(creaking);
    a.ticks(20);
    assert!(a.feet(creaking).distance(held) < 1.0e-6);

    let pumpkin = world_stack(a.world(), "minecraft:carved_pumpkin", 1).unwrap();
    let mut armour = ArmourInventory::default();
    armour.set_slot(0, pumpkin).unwrap();
    a.world().entity_mut(player).insert(armour);
    a.ticks(5);
    assert_eq!(mood(&mut a, creaking), "hostile_unobserved");
}

/// Its `environment_sensor`: a player out of 24 blocks, or none it can hunt, is
/// forgotten.
#[test]
fn a_creaking_calms_down_when_its_player_is_gone() {
    let mut a = grove(2, GameMode::Survival, false);
    let creaking = a.adult(CREAKING, DVec3::new(4.5, SURFACE, 12.5));
    face(&mut a, 90.0);
    a.ticks(5);
    assert_eq!(mood(&mut a, creaking), "hostile_observed");
    a.move_player(DVec3::new(34.5, SURFACE, 12.5));
    a.ticks(5);
    assert_eq!(mood(&mut a, creaking), "neutral");
    assert!(a.world().get::<AttackTarget>(creaking).is_none());
}

/// `minecraft:creaking_heart`: uprooted without its logs, dormant by day, awake
/// at night, when it calls one creaking and no more. By day that crumbles, and
/// the next night another comes; without a log none does.
#[test]
fn a_heart_between_pale_oak_logs_keeps_one_creaking_a_night() {
    let mut a = grove(3, GameMode::Creative, true);
    put(&mut a, HEART, "minecraft:creaking_heart");
    a.ticks(25);
    assert_eq!(heart_state(&mut a), "uprooted");
    assert!(creakings(&mut a).is_empty());

    set_time(a.world(), NOON);
    root(&mut a);
    a.ticks(25);
    assert_eq!(heart_state(&mut a), "dormant");
    assert!(creakings(&mut a).is_empty());

    set_time(a.world(), MIDNIGHT);
    let creaking = called(&mut a);
    assert_eq!(heart_state(&mut a), "awake");
    let home = a.world().get::<Home>(creaking).unwrap().0;
    assert_eq!(home.floor().as_ivec3(), HEART);
    assert!(a.feet(creaking).distance(home) <= 34.0);
    a.ticks(200);
    assert_eq!(creakings(&mut a), [creaking]);

    set_time(a.world(), NOON);
    assert!(gone(&mut a, creaking, 5).is_some(), "it outlives the night");
    assert!(a.take_drops().is_empty(), "it leaves nothing");
    a.ticks(50);
    assert_eq!(heart_state(&mut a), "dormant");
    assert!(creakings(&mut a).is_empty());

    set_time(a.world(), MIDNIGHT);
    let next = called(&mut a);
    a.world().despawn(next);
    put(&mut a, HEART + IVec3::Y, "minecraft:stone");
    a.ticks(50);
    assert_eq!(heart_state(&mut a), "uprooted");
    assert!(creakings(&mut a).is_empty());
}

/// Peaceful worlds, `doMobSpawning` off and players out of reach: an awake heart
/// calls nobody.
#[test]
fn an_awake_heart_calls_nobody_without_a_player_or_against_the_rules() {
    for case in ["peaceful", "rule", "far"] {
        let mut a = grove(4, GameMode::Creative, true);
        match case {
            "peaceful" => *a.world().resource_mut::<Difficulty>() = Difficulty::Peaceful,
            "rule" => a.world().resource_mut::<GameRules>().do_mob_spawning = false,
            _ => a.move_player(DVec3::new(45.5, SURFACE, 0.5)),
        }
        root(&mut a);
        a.ticks(120);
        assert_eq!(heart_state(&mut a), "awake", "{case}");
        assert!(creakings(&mut a).is_empty(), "{case}");
    }
}

/// `damage_sensor`: hits do a heart's creaking no harm; a player's makes it sway
/// and the heart ooze two or three resin clumps, once in five seconds.
#[test]
fn a_hit_on_a_hearts_creaking_brings_resin_instead_of_harm() {
    let mut a = grove(5, GameMode::Survival, true);
    root(&mut a);
    let creaking = called(&mut a);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a.ticks(1);
    let hit = combat::Hit {
        damage: 100.0,
        cause: unastar_data::actor_components::body::ActorDamageCause::EntityAttack,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: components::KnockbackPower::DEFAULT,
    };
    assert_eq!(combat::hurt_mob(a.world(), creaking, hit), 0.0);
    assert_eq!(clumps(&mut a), 0, "nobody's hit brings no resin");

    a.ticks(12);
    punch(&mut a, creaking);
    assert!(a.world().get::<Dead>(creaking).is_none());
    assert_eq!(a.world().get::<Health>(creaking).unwrap().current, 1.0);
    let resin = clumps(&mut a);
    // Two on one cell are one block.
    assert!((1..=3).contains(&resin), "{resin} clumps");
    assert_eq!(sway(&mut a, creaking), 1);
    a.ticks(3);
    assert!(sway(&mut a, creaking) > 1, "it sways on");
    a.ticks(10);
    assert_eq!(sway(&mut a, creaking), 0, "and stops");
    punch(&mut a, creaking);
    assert_eq!(clumps(&mut a), resin, "too soon for more");
    a.ticks(100);
    punch(&mut a, creaking);
    assert!(a.world().get_entity(creaking).is_ok());
}

/// A comparator reads how near the creaking is to its heart, and a player's hit on it
/// sends a trail to the heart and resin also into the water around the logs.
#[test]
fn a_heart_shows_where_its_creaking_is() {
    use crate::server::game::blocks::layer_at;
    use crate::server::game::creaking_heart::{HeartEvent, comparator_signal, home_event};
    use crate::world::chunk::blocks::{AIR, WATER};
    let mut a = grove(6, GameMode::Survival, true);
    root(&mut a);
    assert_eq!(
        comparator_signal(a.world(), HEART),
        Some(0),
        "it has none yet"
    );
    let creaking = called(&mut a);
    a.world().entity_mut(creaking).remove::<ai::MobBrain>();
    for (away, reads) in [(0.0, 15), (8.0, 12), (16.0, 8), (31.9, 1)] {
        let at = HEART.as_dvec3() + DVec3::new(0.5 + away, 0.5, 0.5);
        a.world().get_mut::<Position>(creaking).unwrap().0 = at;
        assert_eq!(comparator_signal(a.world(), HEART), Some(reads), "{away}");
    }
    assert_eq!(comparator_signal(a.world(), HEART + IVec3::X * 3), None);

    let around =
        (-3..=3).flat_map(|x| (-3..=3).flat_map(move |y| (-3..=3).map(move |z| (x, y, z))));
    let around: Vec<IVec3> = around
        .map(|(x, y, z)| HEART + IVec3::new(x, y, z))
        .collect();
    for at in &around {
        if a.world().block_at(*at) == Some(*AIR) {
            put(&mut a, *at, "minecraft:water");
        }
    }
    a.packets();
    home_event(a.world(), creaking, HeartEvent::HurtByPlayer);
    a.ticks(1);
    let trails = a.packets().into_iter().filter(|packet| {
        matches!(packet, McpePacketData::LevelEventGenericPacket(event) if event.event_id == 9816)
    });
    assert_eq!(trails.count(), 1);
    assert!(clumps(&mut a) > 0);
    let world: &World = a.world();
    let resin = world
        .registry()
        .get_by_name("minecraft:resin_clump")
        .unwrap()
        .id;
    for at in around {
        let block = world
            .registry()
            .get_by_runtime_id(world.block_at(at).unwrap());
        if block.is_some_and(|block| block.id == resin) {
            assert_eq!(layer_at(world, at), Some(*WATER), "{at}");
        }
    }
}

/// A broken heart's creaking twitches for two and a quarter seconds and falls
/// apart without loot; one lured more than 34 blocks away crumbles at once.
#[test]
fn a_creaking_ends_with_its_heart_and_far_from_it() {
    let mut a = grove(6, GameMode::Creative, true);
    root(&mut a);
    let creaking = called(&mut a);
    a.ticks(5);
    put(&mut a, HEART, "minecraft:air");
    a.ticks(3);
    assert_eq!(mood(&mut a, creaking), "twitching");
    let ticks = gone(&mut a, creaking, 60).expect("it falls apart");
    assert!((44..=56).contains(&(ticks + 3)), "after {ticks} ticks");
    assert!(a.take_drops().is_empty());

    put(&mut a, HEART, "minecraft:creaking_heart");
    let creaking = called(&mut a);
    a.world()
        .entity_mut(creaking)
        .insert(Position(DVec3::new(30.5, SURFACE, 30.5)));
    assert!(gone(&mut a, creaking, 5).is_some(), "42 blocks away");
}

/// `home`: a stroller keeps to its home's radius, but only while the block that
/// makes it one (`home_block_list`) is there.
#[test]
fn a_mob_strolls_within_its_homes_radius_while_its_block_stands() {
    for (home_block, held) in [("minecraft:grass_block", true), ("minecraft:stone", false)] {
        let mut a = grove(8, GameMode::Creative, false);
        let start = DVec3::new(0.5, SURFACE, 0.5);
        let cow = a.adult("minecraft:cow", start);
        let home = start - DVec3::Y * 0.5;
        let state = block(home_block);
        a.world().entity_mut(cow).insert((
            Home(home),
            HomeRange {
                radius: 3.0,
                blocks: Some([(state, state)].into()),
                every_walk: false,
            },
        ));
        let left = (0..6000).any(|_| {
            a.ticks(1);
            a.feet(cow).distance(home) > 5.0
        });
        assert_eq!(left, !held, "{home_block}: {}", a.feet(cow));
    }
}

/// `home` is saved: a restored creaking is its heart's again, unless that has
/// called another by then.
#[test]
fn a_restored_creaking_finds_its_heart_unless_another_took_its_place() {
    let mut a = grove(7, GameMode::Creative, true);
    root(&mut a);
    let creaking = called(&mut a);
    a.ticks(1);
    let record = persistence::encode_for_tests(a.world(), creaking);
    a.world().despawn(creaking);
    let restored = persistence::restore_mob(a.world(), &record).unwrap();
    a.ticks(100);
    assert_eq!(creakings(&mut a), [restored]);

    a.world().despawn(restored);
    let other = called(&mut a);
    a.ticks(1);
    let late = persistence::restore_mob(a.world(), &record).unwrap();
    assert!(gone(&mut a, late, 5).is_some(), "the heart has another");
    assert_eq!(creakings(&mut a), [other]);
}
