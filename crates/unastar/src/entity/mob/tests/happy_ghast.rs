//! The happy ghast and its ghastling: the native `AddActor`, wandering near
//! surfaces and its home, following snowballs, the harness, standing still under
//! players, healing and growing up. Riding is in
//! `player_life::tests::riding::ghasts`, the dried ghast in
//! `server::game::dried_ghast`. No capture shows one do any of it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{GROUND, flag, held_count, wait, yard};
use super::raiders::hit;
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health, PhysicsBody, Position, Rotation, Velocity};
use crate::entity::mob::components::{
    AirNavigation, BreathableConfig, FloatNavigation, FloatWanderGoal, FollowMobGoal, Home,
    HomeRange, RandomHoverGoal,
};
use crate::entity::mob::gear::body::BodyGear;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::Persistent;
use crate::entity::mob::*;
use crate::world::rules::Difficulty;

const GHAST: &str = "minecraft:happy_ghast";
const HARNESS: &str = "minecraft:blue_harness";
const SHEARS: &str = "minecraft:shears";
const SNOWBALL: &str = "minecraft:snowball";

/// A grown happy ghast that floats where it is.
fn calm(a: &mut Arena, feet: DVec3) -> Entity {
    let ghast = a.adult(GHAST, feet);
    a.world().entity_mut(ghast).remove::<FloatWanderGoal>();
    ghast
}

/// The same with a harness on, and nobody near.
fn harnessed(a: &mut Arena, feet: DVec3) -> Entity {
    let ghast = calm(a, feet);
    a.hold(HARNESS, 1);
    a.interact(ghast);
    a.ticks(1);
    ghast
}

fn worn(a: &mut Arena, ghast: Entity) -> Option<String> {
    let gear = a.world().get::<BodyGear>(ghast)?;
    Some(gear.0.item_id().to_owned())
}

/// Every flag, attribute, property and actor data entry of the summon is BDS's.
#[test]
fn a_happy_ghasts_add_actor_matches_the_native_summon() {
    let native = native(
        &include_bytes!(
            "../../../../../bds-extractor/captures/1.26.51/operator/summons/happy_ghast.bin"
        )[..],
    );
    let mut a = floor(801, Difficulty::Easy, GameMode::Creative);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let ghast = a.adult(GHAST, feet);
    assert_add_actor_matches(a.world(), GHAST, ghast, &native);
}

/// `behavior.float_wander`, `home`, `navigation.float`: a happy ghast keeps
/// within its home's radius, and one high above everything comes down to where
/// there is something near.
#[test]
fn a_happy_ghast_wanders_around_its_home_near_surfaces() {
    let mut a = yard(802, GameMode::Creative);
    let home = GROUND + DVec3::Y * 6.0;
    let ghast = a.adult(GHAST, home);
    let mut range = a.world().get::<HomeRange>(ghast).unwrap().clone();
    assert_eq!(range.radius, 64.0);
    range.radius = 8.0;
    a.world().entity_mut(ghast).insert(range);
    let (mut farthest, mut moved) = (0.0f64, 0.0f64);
    let mut last = home;
    for _ in 0..2400 {
        a.ticks(1);
        let feet = a.feet(ghast);
        farthest = farthest.max(feet.distance(home));
        moved += feet.distance(last);
        last = feet;
    }
    assert!(moved > 20.0, "it moved {moved} blocks");
    // It slides on for a block or two.
    assert!(farthest < 11.0, "{farthest} blocks from home");

    let mut a = yard(803, GameMode::Creative);
    let ghast = a.adult(GHAST, GROUND + DVec3::Y * 45.0);
    a.world().entity_mut(ghast).insert(Persistent);
    wait(&mut a, 3000, "it comes down", |a| {
        a.feet(ghast).y - SURFACE < 18.0
    });
}

/// `behavior.float_tempt`: a happy ghast floats to a player with a snowball and
/// stops `stop_distance` away. Where it is when the player puts it away is its
/// home (`set_home_position`).
#[test]
fn a_happy_ghast_follows_a_snowball_and_settles_there() {
    let mut a = yard(804, GameMode::Creative);
    let start = GROUND + DVec3::Y;
    let ghast = calm(&mut a, start);
    let player = GROUND + DVec3::X * 15.0;
    a.move_player(player);
    a.ticks(60);
    assert!(a.feet(ghast).distance(start) < 0.5, "nothing to follow");
    a.hold(SNOWBALL, 1);
    wait(&mut a, 300, "it comes", |a| {
        a.feet(ghast).distance(player) < 9.8
    });
    assert!(flag(&mut a, ghast, actor_flags::TEMPTED));
    a.ticks(100);
    assert!(
        a.feet(ghast).distance(player) > 6.0,
        "it keeps its distance"
    );
    a.hold("minecraft:dirt", 1);
    a.ticks(5);
    let home = a.world().get::<Home>(ghast).unwrap().0;
    assert!(home.distance(start) > 3.0 && home.distance(a.feet(ghast)) < 1.0);
}

/// `interact`: a harness goes from the hand onto a grown happy ghast, once, and
/// viewers see it; shears take it off again and it falls from its top. No item
/// is lost or doubled on the way.
#[test]
fn a_harness_goes_on_and_comes_off_once() {
    let mut a = yard(805, GameMode::Survival);
    let ghast = calm(&mut a, GROUND - DVec3::X * 3.0);
    a.ticks(2);
    a.packets();
    a.hold("minecraft:dirt", 1);
    a.interact(ghast);
    assert_eq!((worn(&mut a, ghast), held_count(&mut a)), (None, 1));

    a.hold(HARNESS, 1);
    a.interact(ghast);
    assert_eq!(worn(&mut a, ghast).as_deref(), Some(HARNESS));
    assert_eq!(held_count(&mut a), 0);
    assert!(a.world().get::<Persistent>(ghast).is_some());
    // Another in the same tick stays in the hand.
    a.hold("minecraft:red_harness", 1);
    a.interact(ghast);
    assert_eq!(held_count(&mut a), 1);
    a.ticks(2);
    let shown = a.packets().iter().any(
        |packet| matches!(packet, McpePacketData::MobArmorEquipmentPacket(p) if p.body.id != 0),
    );
    assert!(shown, "viewers see it");

    a.hold(SHEARS, 1);
    a.interact(ghast);
    a.interact(ghast);
    assert_eq!(worn(&mut a, ghast), None);
    assert_eq!(a.take_drops(), [(HARNESS.to_owned(), 1)]);
    // It takes another one now.
    a.ticks(2);
    a.hold(HARNESS, 1);
    a.interact(ghast);
    assert_eq!(worn(&mut a, ghast).as_deref(), Some(HARNESS));
}

/// The harness is saved, and drops when its wearer dies.
#[test]
fn a_harness_is_saved_and_drops() {
    let mut a = yard(806, GameMode::Survival);
    let ghast = harnessed(&mut a, GROUND - DVec3::X * 3.0);
    let nbt = encode_for_tests(a.world(), ghast);
    a.world().despawn(ghast);
    let restored = restore_mob(a.world(), &nbt).unwrap();
    a.ticks(1);
    assert_eq!(worn(&mut a, restored).as_deref(), Some(HARNESS));
    assert!(
        a.world()
            .get::<components::RideableConfig>(restored)
            .is_some()
    );
    a.take_drops();
    let blow = hit(100.0, ActorDamageCause::EntityAttack, None);
    combat::hurt_mob(a.world(), restored, blow);
    assert_eq!(a.take_drops(), [(HARNESS.to_owned(), 1)]);
    assert_eq!(worn(&mut a, restored), None);
}

/// `entity_sensor`, `is_collidable`, `rotation_axis_aligned`,
/// `body_rotation_blocked`, `stop_movement`: under a player it stops, faces the
/// nearest direction and is solid; when the player is gone it goes on.
#[test]
fn a_happy_ghast_stands_still_under_players() {
    let mut a = yard(807, GameMode::Creative);
    let ghast = a.adult(GHAST, GROUND);
    a.move_player(GROUND + DVec3::X * 12.0);
    a.ticks(5);
    let still = |a: &mut Arena| {
        flag(a, ghast, actor_flags::COLLIDABLE)
            && flag(a, ghast, actor_flags::BODY_ROTATION_BLOCKED)
    };
    assert!(!still(&mut a));
    let world = a.world();
    world.entity_mut(ghast).insert(Rotation::new(50.0, 0.0));
    world.get_mut::<Velocity>(ghast).unwrap().0 = DVec3::X * 0.1;
    let feet = a.feet(ghast);
    a.move_player(feet + DVec3::Y * 4.0);
    a.ticks(2);
    assert!(still(&mut a));
    let feet = a.feet(ghast);
    a.move_player(feet + DVec3::Y * 4.0);
    a.ticks(100);
    assert!(a.feet(ghast).distance(feet) < 1.0e-6, "it does not move");
    let rotation = *a.world().get::<Rotation>(ghast).unwrap();
    assert_eq!(rotation.yaw.rem_euclid(90.0), 0.0, "{rotation:?}");
    assert_eq!(rotation.yaw, rotation.head_yaw);

    a.move_player(GROUND + DVec3::X * 12.0);
    a.ticks(2);
    assert!(!still(&mut a));
    wait(&mut a, 400, "it goes on", |a| {
        a.feet(ghast).distance(feet) > 1.0
    });
}

/// `pushable_by_entity`: two that overlap push each other apart.
#[test]
fn happy_ghasts_push_each_other_apart() {
    let mut a = yard(811, GameMode::Creative);
    a.move_player(GROUND + DVec3::Z * 14.0);
    let left = calm(&mut a, GROUND);
    let right = calm(&mut a, GROUND + DVec3::X * 3.0);
    wait(&mut a, 200, "they part", |a| {
        a.feet(left).distance(a.feet(right)) > 3.9
    });
}

/// A hurt happy ghast heals 1 health every 30 seconds, and every second up
/// among the clouds, under a roof too
/// (`mounts_measured::hurt_happy_ghasts_heal_as_on_bds` has the heights).
#[test]
fn a_hurt_happy_ghast_heals() {
    let mut a = yard(808, GameMode::Creative);
    let ghast = calm(&mut a, GROUND);
    a.world().entity_mut(ghast).insert(Persistent);
    let heals = |a: &mut Arena, feet: DVec3, ticks: u64| {
        let world = a.world();
        world.get_mut::<Position>(ghast).unwrap().0 = feet;
        world.get_mut::<Health>(ghast).unwrap().current = 5.0;
        a.ticks(ticks);
        a.world().get::<Health>(ghast).unwrap().current - 5.0
    };
    assert_eq!(heals(&mut a, GROUND, 600), 1.0);
    let clouds = GROUND.with_y(190.0);
    assert_eq!(heals(&mut a, clouds, 100), 5.0);
    a.set_block(IVec3::new(0, 210, 0), "minecraft:stone");
    assert_eq!(heals(&mut a, clouds, 100), 5.0);
}

/// `ageable`, `follow_mob`, `scale`: a ghastling keeps to players before other
/// company, eats snowballs, and grows into a happy ghast that floats.
#[test]
fn a_ghastling_follows_players_and_grows_up() {
    let mut a = yard(809, GameMode::Survival);
    let baby = a.spawn(GHAST, GROUND + DVec3::Y, true);
    a.world().entity_mut(baby).remove::<RandomHoverGoal>();
    assert!(a.world().get::<FollowMobGoal>(baby).is_some());
    let breathes = |a: &mut Arena| {
        let world = a.world();
        world.get::<BreathableConfig>(baby).unwrap().breathes_water
    };
    assert!(breathes(&mut a), "a ghastling does not drown");
    let size = a.world().get::<PhysicsBody>(baby).unwrap().width;
    assert!((size - 0.95).abs() < 1.0e-6, "{size} wide");
    let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 8.0);
    a.world().entity_mut(cow).remove::<ai::MobBrain>();
    let player = GROUND - DVec3::X * 12.0;
    a.move_player(player);
    wait(&mut a, 400, "it comes to the player", |a| {
        a.feet(baby).distance(player) < 5.5
    });

    let feet = a.feet(baby);
    a.move_player(feet + DVec3::X * 2.0);
    a.hold(SNOWBALL, 2);
    a.interact(baby);
    assert_eq!(held_count(&mut a), 1, "it eats one");
    let now = a.world().resource::<TickCounter>().current;
    a.world()
        .entity_mut(baby)
        .insert(BabyAge::Growing { grow_tick: now + 1 });
    a.ticks(3);
    assert!(!flag(&mut a, baby, actor_flags::BABY));
    assert!(!breathes(&mut a));
    let world = a.world();
    assert_eq!(world.get::<PhysicsBody>(baby).unwrap().width, 4.0);
    assert!(world.get::<FloatNavigation>(baby).is_some());
    assert!(world.get::<AirNavigation>(baby).is_none());
    assert!(world.get::<FloatWanderGoal>(baby).is_some());
}
