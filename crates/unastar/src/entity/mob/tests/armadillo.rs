//! The armadillo: its native AddActor, rolling up from threats and the
//! states it goes through to unroll, its armour, its scutes, and the
//! spiders that keep away from it.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::field;
use crate::entity::components::{GameMode, Health, MainInventory, PlayerState};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::spawn_entity::{SpawnEntityTimers, SpawnTimer};
use crate::entity::mob::components::{KnockbackPower, LeapAtTargetGoal, RandomStrollGoal};
use crate::entity::mob::state::InLove;
use crate::entity::mob::*;
use crate::entity::riding::{Boarding, mount};

const ARMADILLO: &str = "minecraft:armadillo";
const STATE: &str = "minecraft:armadillo_state";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// Five blocks away: inside the sensor's seven.
const NEAR: DVec3 = DVec3::new(5.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(14.5, SURFACE, 14.5);

fn state(a: &mut Arena, armadillo: Entity) -> String {
    let properties = a.world().get::<ActorProperties>(armadillo).unwrap();
    match properties.named_values().find(|(name, _)| *name == STATE) {
        Some((_, NamedPropertyValue::Enum(state))) => state.to_owned(),
        other => panic!("{other:?}"),
    }
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    a.world()
        .get::<ActorFlags>(mob)
        .unwrap()
        .get(index)
        .unwrap()
}

/// Tick until the armadillo is `wanted`; the ticks it took.
fn until(a: &mut Arena, armadillo: Entity, wanted: &str, limit: u32) -> u32 {
    for tick in 1..=limit {
        a.ticks(1);
        if state(a, armadillo) == wanted {
            return tick;
        }
    }
    let state = state(a, armadillo);
    panic!("still {state}, not {wanted}, after {limit} ticks");
}

fn sprint(a: &mut Arena, sprinting: bool) {
    let player = a.player;
    a.world().entity_mut(player).insert(PlayerState {
        sprinting,
        ..PlayerState::default()
    });
}

/// An adult that does not wander off.
fn armadillo(a: &mut Arena) -> Entity {
    let mob = a.adult(ARMADILLO, GROUND);
    a.world().entity_mut(mob).remove::<RandomStrollGoal>();
    mob
}

/// One that rolled up from the sprinting player at [`NEAR`].
fn rolled_up(a: &mut Arena) -> Entity {
    a.move_player(NEAR);
    sprint(a, true);
    let mob = armadillo(a);
    until(a, mob, "rolled_up", 10);
    a.ticks(2);
    mob
}

fn hurt(a: &mut Arena, mob: Entity, damage: f32) -> f32 {
    let world = a.world();
    let before = world.get::<Health>(mob).unwrap().current;
    combat::hurt_mob(
        world,
        mob,
        combat::Hit {
            damage,
            cause: ActorDamageCause::EntityAttack,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
    before - world.get::<Health>(mob).unwrap().current
}

#[test]
fn spawned_armadillo_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/armadillo.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let mob = a.adult(ARMADILLO, feet);
    assert_add_actor_matches(a.world(), ARMADILLO, mob, &native);
}

/// `entity_sensor`, `behavior.timer_flag_1` and `timer`: a walking player
/// is no threat, a sprinting one is; the armadillo stays shut, peeks every
/// 5 to 20 seconds, and once the player is gone starts to unroll after 2.5
/// seconds and is out after 4.
#[test]
fn an_armadillo_rolls_up_from_a_sprinting_player_and_unrolls_when_it_is_gone() {
    let mut a = field(30, GameMode::Survival, 1, |_| None);
    a.move_player(NEAR);
    sprint(&mut a, false);
    let mob = armadillo(&mut a);
    a.ticks(40);
    assert_eq!(state(&mut a, mob), "unrolled");

    sprint(&mut a, true);
    assert!(until(&mut a, mob, "rolled_up", 10) <= 6);
    a.ticks(2);
    assert!(flag(&mut a, mob, actor_flags::BODY_ROTATION_BLOCKED));
    let rolled_at = a.feet(mob);
    let shut = until(&mut a, mob, "rolled_up_peeking", 480);
    assert!(shut >= 50 + 100 - 5, "peeked after {shut} ticks");
    assert!(a.feet(mob).distance(rolled_at) < 1.0e-6, "it cannot move");

    a.move_player(FAR);
    until(&mut a, mob, "rolled_up_relaxing", 10);
    let unrolling = until(&mut a, mob, "rolled_up_unrolling", 60);
    assert!((49..=53).contains(&unrolling), "{unrolling} ticks, 2.5 s");
    assert!(flag(&mut a, mob, actor_flags::TIMER_FLAG_1));
    let out = unrolling + until(&mut a, mob, "unrolled", 60);
    assert!((79..=83).contains(&out), "{out} ticks, 4 s");
    a.ticks(2);
    assert!(!flag(&mut a, mob, actor_flags::BODY_ROTATION_BLOCKED));
    assert!(!flag(&mut a, mob, actor_flags::TIMER_FLAG_1));
}

/// A threat that comes back while it relaxes shuts it again.
#[test]
fn a_relaxing_armadillo_shuts_when_the_threat_returns() {
    let mut a = field(31, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    a.move_player(FAR);
    until(&mut a, mob, "rolled_up_relaxing", 10);
    a.ticks(20);
    a.move_player(NEAR);
    until(&mut a, mob, "rolled_up", 10);
    a.ticks(100);
    assert_ne!(state(&mut a, mob), "unrolled");
}

/// Its state is in the shared tags of its record: an armadillo saved shut
/// comes back shut, and still unrolls once nothing threatens it.
#[test]
fn a_reloaded_armadillo_is_still_rolled_up() {
    let mut a = field(40, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    let world = a.world();
    let record = persistence::encode_for_tests(world, mob);
    world.despawn(mob);
    let mob = persistence::restore_mob(world, &record).unwrap();
    assert_eq!(state(&mut a, mob), "rolled_up");
    assert!(flag(&mut a, mob, actor_flags::BODY_ROTATION_BLOCKED));
    a.ticks(20);
    assert_ne!(state(&mut a, mob), "unrolled", "the player still sprints");
    a.move_player(FAR);
    until(&mut a, mob, "unrolled", 100);
}

/// `environment_sensor`: fire and water open the shell, threat or not.
#[test]
fn fire_and_water_unroll_an_armadillo() {
    let mut a = field(38, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    combat::fire::ignite(a.world(), mob, 100);
    until(&mut a, mob, "unrolled", 3);
    a.ticks(20);
    assert_eq!(state(&mut a, mob), "unrolled", "burning, it stays open");

    let mut a = field(39, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    a.set_block(glam::IVec3::new(0, 64, 0), "minecraft:water");
    until(&mut a, mob, "unrolled", 3);
}

#[test]
fn an_armadillo_rolls_up_from_the_undead() {
    let mut a = field(32, GameMode::Creative, 1, |_| None);
    a.move_player(FAR);
    let mob = armadillo(&mut a);
    a.ticks(20);
    assert_eq!(state(&mut a, mob), "unrolled");
    let zombie = a.adult("minecraft:zombie", NEAR);
    a.world().entity_mut(zombie).remove::<MobBrain>();
    until(&mut a, mob, "rolled_up", 10);
}

/// `damage_sensor`: rolled up it takes half of what is left after one
/// point. A player's hit rolls it up instead of making it panic
/// (`ignore_mob_damage`), and it stays shut while the player is near.
#[test]
fn a_rolled_up_armadillo_is_armoured_and_a_hit_shuts_it() {
    let mut a = field(33, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    // As on BDS 1.26.71: half of what is left after one, but never less than 1.
    for (damage, took) in [(7.0, 3.0), (3.5, 1.25), (3.0, 1.0), (1.1, 1.0), (1.0, 0.0)] {
        a.world().get_mut::<Health>(mob).unwrap().current = 12.0;
        a.ticks(12);
        assert_eq!(hurt(&mut a, mob, damage), took, "of {damage}");
    }

    let mut a = field(34, GameMode::Survival, 1, |_| None);
    let mob = armadillo(&mut a);
    a.ticks(5);
    assert_eq!(hurt(&mut a, mob, 7.0), 7.0);

    let mut a = field(34, GameMode::Survival, 1, |_| None);
    a.move_player(GROUND + DVec3::X * 2.0);
    let mob = armadillo(&mut a);
    a.ticks(5);
    let player = a.player;
    combat::player_attack(a.world(), player, mob, &Default::default());
    assert_eq!(state(&mut a, mob), "rolled_up");
    for _ in 0..80 {
        a.ticks(1);
        assert_ne!(state(&mut a, mob), "unrolled", "the player is still near");
        assert!(!a.world().get::<MobBrain>(mob).unwrap().is_panicking());
    }
}

/// `spawn_entity`: a scute every 5 to 10 minutes; `interact`: a brush takes
/// one off and wears by 16 of its 64, so the fifth use breaks it.
#[test]
fn an_armadillo_sheds_scutes_by_itself_and_under_a_brush() {
    const SCUTE: &str = "minecraft:armadillo_scute";
    let mut a = field(35, GameMode::Survival, 1, |_| None);
    a.move_player(FAR);
    let mob = armadillo(&mut a);
    a.ticks(1);
    let now = a.world().resource::<crate::ecs::TickCounter>().current;
    let timers = a.world().get::<SpawnEntityTimers>(mob).unwrap().clone();
    let [SpawnTimer::Due(due)] = timers.0[..] else {
        panic!("{timers:?}");
    };
    assert!((5_990..12_000).contains(&(due - now)), "{}", due - now);
    a.world().get_mut::<SpawnEntityTimers>(mob).unwrap().0[0] = SpawnTimer::Due(now + 3);
    a.packets();
    a.ticks(4);
    assert_eq!(a.take_drops(), [(SCUTE.to_owned(), 1)]);
    assert!(a.packets().iter().any(|packet| matches!(packet,
        McpePacketData::LevelSoundEventPacket(p)
            if &*p.sound_event == "mob.armadillo.scute_drop")));

    a.hold("minecraft:brush", 1);
    let feet = a.feet(mob);
    a.move_player(feet + DVec3::X * 2.0);
    let player = a.player;
    for brushed in 1..=5 {
        // A mob gives one interaction a tick.
        a.ticks(1);
        a.interact(mob);
        assert_eq!(a.take_drops(), [(SCUTE.to_owned(), 1)], "brush {brushed}");
        let held = a.world().get::<MainInventory>(player).unwrap();
        let worn_out = held.0.item(0).is_none_or(|stack| stack.is_empty());
        assert_eq!(worn_out, brushed == 5, "after {brushed}");
    }
}

/// `breedable.love_filters`: only an unrolled armadillo takes a spider eye.
#[test]
fn a_rolled_up_armadillo_does_not_eat() {
    let mut a = field(36, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    a.hold("minecraft:spider_eye", 2);
    a.interact(mob);
    assert!(a.world().get::<InLove>(mob).is_none());

    let mut a = field(36, GameMode::Survival, 1, |_| None);
    a.move_player(NEAR);
    let mob = armadillo(&mut a);
    a.hold("minecraft:spider_eye", 2);
    a.interact(mob);
    assert!(a.world().get::<InLove>(mob).is_some());
}

/// The spider's `behavior.avoid_mob_type`: it runs from an armadillo within
/// six blocks that is out of its shell, and does not mind a shut one.
#[test]
fn spiders_run_from_an_unrolled_armadillo() {
    for identifier in ["minecraft:spider", "minecraft:cave_spider"] {
        for (shell, flees) in [("unrolled", true), ("rolled_up", false)] {
            let mut a = field(37, GameMode::Creative, 2, |_| None);
            a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
            let mob = armadillo(&mut a);
            a.world().entity_mut(mob).remove::<MobBrain>();
            let start = GROUND + DVec3::X * 3.0;
            let spider = a.adult(identifier, start);
            a.world()
                .entity_mut(spider)
                .remove::<(RandomStrollGoal, LeapAtTargetGoal)>();
            let fled = (0..if flees { 400 } else { 60 }).any(|_| {
                a.world()
                    .get_mut::<ActorProperties>(mob)
                    .unwrap()
                    .set_named(STATE, NamedPropertyValue::Enum(shell))
                    .unwrap();
                a.ticks(1);
                // `max_flee` 10, less the reach of the last waypoint.
                a.feet(spider).distance(GROUND) >= 9.0
            });
            assert_eq!(fled, flees, "{identifier}, {shell}");
            if !flees {
                assert!(a.feet(spider).distance(start) < 1.0, "{identifier}");
            }
        }
    }
}

/// `environment_sensor`: a lead and a vehicle open the shell, threat or not.
#[test]
fn a_lead_and_a_vehicle_unroll_an_armadillo() {
    let mut a = field(41, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    let player = a.player;
    assert!(leash::attach(a.world(), mob, player));
    until(&mut a, mob, "unrolled", 3);

    let mut a = field(42, GameMode::Survival, 1, |_| None);
    let mob = rolled_up(&mut a);
    let cart = cart(&mut a, GROUND);
    mount(a.world(), mob, cart, Boarding::Placed).unwrap();
    until(&mut a, mob, "unrolled", 3);
}

fn cart(a: &mut Arena, feet: DVec3) -> Entity {
    let cart = "minecraft:minecart";
    spawn_mob(a.world(), cart, feet, 0.0, SpawnCause::Spawned).unwrap()
}

/// `entity_sensor`: a player that rides past is a threat, one that stands there
/// is none.
#[test]
fn an_armadillo_rolls_up_from_a_riding_player() {
    let mut a = field(43, GameMode::Survival, 1, |_| None);
    a.move_player(NEAR);
    sprint(&mut a, false);
    let mob = armadillo(&mut a);
    a.ticks(40);
    assert_eq!(state(&mut a, mob), "unrolled");
    let cart = cart(&mut a, NEAR);
    let player = a.player;
    mount(a.world(), player, cart, Boarding::Placed).unwrap();
    until(&mut a, mob, "rolled_up", 10);
}
