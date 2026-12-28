//! The warden: its native `AddActor`, coming out of the ground and digging in
//! again, what it hears and smells, its anger, its roar, its boom, the darkness
//! around it and its record. No capture shows one do any of it; these tests
//! hold it to its definition and to the rules in `mob::ai::warden` and
//! `mob::life::suspicion`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{DataItemEntryPayload, EnumsActorEvent};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::summon;
use super::facets::{Arena, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{GROUND, flag, target, wait};
use crate::entity::components::{
    ArmourInventory, EffectType, Effects, GameMode, Health, Player, PlayerInput, PlayerState,
    Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::warden::{DigGoal, InvestigateGoal, SniffGoal, SonicBoomGoal};
use crate::entity::mob::components::{KnockbackPower, MeleeAttackGoal, Pushable, RandomStrollGoal};
use crate::entity::mob::life::suspicion::{Provocation, Suspicion, level, provoke};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::server::game::vibration::{GameEvent, at_block, by_actor};
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::scoreboard::PlayerUniqueId;

const WARDEN: &str = "minecraft:warden";
/// Ticks `behavior.emerge`, `behavior.roar`, `behavior.sniff` and
/// `behavior.dig` last, and how long it waits before it digs.
const EMERGES: u64 = 140;
const ROARS: u64 = 84;
const SNIFFS: u64 = 83;
const DIGS: u64 = 110;
const PATIENCE: u64 = 1200;
const HEALTH: f32 = 10_000.0;

/// A floor by day without natural spawns, and a player who can take a lot,
/// `away` blocks east of the middle.
fn deep_dark(seed: u64, mode: GameMode, away: f64) -> Arena {
    let mut a = floor(seed, Difficulty::Normal, mode);
    crate::world::clock::set_time(a.world(), 6_000);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    let player = a.player;
    a.world().entity_mut(player).insert((
        Health::new(HEALTH),
        PlayerState::default(),
        PlayerInput::default(),
        PlayerUniqueId(4711),
    ));
    a.move_player(GROUND + DVec3::X * away);
    a
}

/// A warden in the middle that only does what a noise, a touch or a hurt makes
/// it do.
fn listening_warden(a: &mut Arena) -> Entity {
    let warden = a.adult(WARDEN, GROUND);
    a.world()
        .entity_mut(warden)
        .remove::<(SniffGoal, RandomStrollGoal, InvestigateGoal)>();
    a.ticks(2);
    warden
}

fn hit(damage: f32, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker,
        by_player: attacker.is_some(),
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn anger(a: &mut Arena, warden: Entity) -> i32 {
    level(a.world(), warden)
}

fn player_health(a: &mut Arena) -> f32 {
    let player = a.player;
    a.world().get::<Health>(player).unwrap().current
}

/// Every flag, attribute and actor data entry of the summon is BDS's: its
/// steps, its heart (a beat a second until its first tick) and its sounds.
#[test]
fn a_wardens_add_actor_matches_the_native_summon() {
    let native = native(
        &include_bytes!(
            "../../../../../bds-extractor/captures/1.26.71/operator/summons/warden.bin"
        )[..],
    );
    let mut a = floor(751, Difficulty::Easy, GameMode::Creative);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let warden = a.adult(WARDEN, feet);
    assert_add_actor_matches(a.world(), WARDEN, warden, &native);
}

/// `behavior.emerge` and its events: a called warden needs seven seconds to
/// come out of the ground, beyond harm and deaf, and can be pushed afterwards.
#[test]
fn a_called_warden_emerges_beyond_harm() {
    let mut a = deep_dark(752, GameMode::Survival, 10.0);
    let warden = summon(&mut a, WARDEN, "minecraft:spawn_emerging", GROUND, 0.0);
    for tick in 1..=EMERGES {
        let player = a.player;
        by_actor(a.world(), player, GameEvent::BlockPlace);
        a.ticks(1);
        assert!(flag(&mut a, warden, actor_flags::EMERGING), "tick {tick}");
        assert_eq!(combat::hurt_mob(a.world(), warden, hit(5.0, None)), 0.0);
    }
    assert_eq!(anger(&mut a, warden), 0, "it heard nothing");
    let feet = a.feet(warden);
    assert!(feet.distance(GROUND) < 0.01, "it stood still");
    a.ticks(3);
    assert!(!flag(&mut a, warden, actor_flags::EMERGING));
    let pushable = a.world().get::<Pushable>(warden);
    assert!(pushable.is_some_and(|pushable| pushable.by_entity));
    assert!(combat::hurt_mob(a.world(), warden, hit(5.0, None)) > 0.0);
}

/// `behavior.dig`: a minute after the last disturbance it digs in for five and
/// a half seconds and is gone; a noise starts the minute again.
#[test]
fn an_undisturbed_warden_digs_itself_in() {
    let mut a = deep_dark(753, GameMode::Creative, 12.0);
    let warden = listening_warden(&mut a);
    a.ticks(PATIENCE - 200);
    at_block(
        a.world(),
        IVec3::new(6, 64, 0),
        GameEvent::BlockChange,
        None,
    );
    a.ticks(PATIENCE - 10);
    assert!(!flag(&mut a, warden, actor_flags::DIGGING), "it heard that");
    wait(&mut a, 40, "it digs", |a| {
        flag(a, warden, actor_flags::DIGGING)
    });
    a.ticks(DIGS - 5);
    assert!(a.world().get_entity(warden).is_ok(), "not in yet");
    a.ticks(10);
    assert!(a.world().get_entity(warden).is_err(), "it is gone");
}

#[test]
fn daylight_dig_requires_an_open_sky_by_day() {
    let mut a = deep_dark(753, GameMode::Creative, 12.0);
    let warden = listening_warden(&mut a);
    let body: unastar_data::actor_components::body::BehaviorDig = serde_json::from_value(
        serde_json::json!({"digs_in_daylight": true, "idle_time": 60, "duration": 5.5}),
    )
    .unwrap();
    a.world()
        .entity_mut(warden)
        .insert(DigGoal::try_from(body).unwrap());
    crate::world::clock::set_time(a.world(), 18_000);
    a.ticks(10);
    assert!(!flag(&mut a, warden, actor_flags::DIGGING));
    let roof = IVec3::new(0, 70, 0);
    a.set_block(roof, "minecraft:stone");
    crate::world::clock::set_time(a.world(), 6_000);
    a.ticks(10);
    assert!(!flag(&mut a, warden, actor_flags::DIGGING));
    a.set_block(roof, "minecraft:air");
    a.ticks(10);
    assert!(flag(&mut a, warden, actor_flags::DIGGING));
}

#[test]
fn dig_disturbances_follow_the_goal_flags() {
    for vibration in [true, false] {
        for enabled in [false, true] {
            let mut a = deep_dark(753, GameMode::Survival, 6.0);
            let player = a.player;
            let warden = listening_warden(&mut a);
            {
                let mut goal = a.world().get_mut::<DigGoal>(warden).unwrap();
                goal.idle_ticks = 40;
                goal.vibrations_disturb = if vibration { enabled } else { !enabled };
                goal.suspicions_disturb = !goal.vibrations_disturb;
            }
            a.ticks(20);
            if vibration {
                by_actor(a.world(), player, GameEvent::Step);
            } else {
                crate::entity::mob::life::suspicion::disturb(a.world(), warden, GROUND);
            }
            a.ticks(28);
            assert_eq!(anger(&mut a, warden) > 0, vibration);
            let tick = a.world().resource::<crate::ecs::TickCounter>().current;
            let held = a.world().get::<Suspicion>(warden).unwrap();
            assert!(held.place(tick).is_some());
            assert_eq!(
                flag(&mut a, warden, actor_flags::DIGGING),
                !enabled,
                "vibration={vibration}, enabled={enabled}"
            );
        }
    }
}

/// `vibration_listener`, `anger_level`, `suspect_tracking`, `behavior.roar`:
/// a player who makes noise angers it by 35 each time, though at most every
/// two seconds; one who stands still, sneaks or is creative does not. Angry
/// enough it roars, and then it hunts.
#[test]
fn a_warden_hunts_who_it_hears_and_nobody_else() {
    let mut a = deep_dark(754, GameMode::Survival, 9.0);
    let player = a.player;
    let warden = listening_warden(&mut a);
    a.ticks(60);
    assert_eq!(anger(&mut a, warden), 0, "it does not see the player");

    let sneak = |a: &mut Arena, sneaking: bool| {
        let mut state = a.world().get_mut::<PlayerState>(player).unwrap();
        state.sneaking = sneaking;
    };
    sneak(&mut a, true);
    by_actor(a.world(), player, GameEvent::Step);
    a.ticks(20);
    assert_eq!(anger(&mut a, warden), 0, "sneaking");
    sneak(&mut a, false);
    a.world().entity_mut(player).insert(GameMode::Creative);
    by_actor(a.world(), player, GameEvent::Step);
    a.ticks(20);
    assert_eq!(anger(&mut a, warden), 0, "creative");
    a.world().entity_mut(player).insert(GameMode::Survival);

    a.packets();
    by_actor(a.world(), player, GameEvent::Step);
    a.ticks(12);
    assert!((33..=35).contains(&anger(&mut a, warden)));
    let detected = a.packets().into_iter().any(|packet| {
        matches!(packet, McpePacketData::ActorEventPacket(event)
            if event.event_id == EnumsActorEvent::VibrationDetected)
    });
    assert!(detected, "its tendrils move");
    // Deaf for 40 ticks.
    by_actor(a.world(), player, GameEvent::Step);
    a.ticks(12);
    assert!(anger(&mut a, warden) <= 35);
    for _ in 0..2 {
        a.ticks(40);
        by_actor(a.world(), player, GameEvent::Step);
        a.ticks(12);
    }
    assert!(anger(&mut a, warden) >= 80);
    assert!(target(&mut a, warden).is_none(), "first it roars");
    wait(&mut a, 5, "it roars", |a| {
        flag(a, warden, actor_flags::ROARING)
    });
    let roars = u32::try_from(ROARS).unwrap() + 5;
    wait(&mut a, roars, "it hunts", |a| {
        target(a, warden) == Some(player)
    });
    assert!(!flag(&mut a, warden, actor_flags::ROARING));
    // It comes for the player, who still does not move.
    wait(&mut a, 200, "it hits", |a| player_health(a) < HEALTH);
    assert!(HEALTH - player_health(&mut a) >= 10.0);
}

/// `default_projectile_annoyingness`: the first projectile that lands near it
/// angers it by 10 and draws it there; the second within five seconds counts
/// 35 and gives away who shot, though the projectile is gone by then.
#[test]
fn a_second_projectile_gives_the_shooter_away() {
    let mut a = deep_dark(763, GameMode::Survival, 14.0);
    let player = a.player;
    let warden = listening_warden(&mut a);
    // The throws themselves are silent.
    let mut state = a.world().get_mut::<PlayerState>(player).unwrap();
    state.sneaking = true;
    let landing = GROUND - DVec3::X * 6.0;
    let throw = |a: &mut Arena| {
        let world = a.world();
        let from = landing + DVec3::Y;
        let ball = spawn_mob(world, "minecraft:snowball", from, 0.0, SpawnCause::Spawned).unwrap();
        let mut flight = world.get_mut::<ProjectileFlight>(ball).unwrap();
        flight.owner = Some(player);
        world.get_mut::<Velocity>(ball).unwrap().0 = DVec3::Y * -0.5;
        a.ticks(14);
        assert!(a.world().get_entity(ball).is_err(), "it broke");
    };
    let place = |a: &mut Arena| {
        let tick = a.world().resource::<crate::ecs::TickCounter>().current;
        let suspicion = a.world().get::<Suspicion>(warden).unwrap();
        suspicion.place(tick).expect("a place to look at")
    };
    throw(&mut a);
    let first = anger(&mut a, warden);
    assert!((9..=10).contains(&first), "{first}");
    assert!(place(&mut a).distance(landing) < 0.6);
    a.ticks(36);
    throw(&mut a);
    let second = anger(&mut a, warden);
    assert!((40..=45).contains(&second), "{second}");
    assert!(place(&mut a).distance(GROUND + DVec3::X * 14.0) < 0.01);
}

/// `anger_decrement_interval`, `remove_targets_below_angry_threshold` and
/// `heartbeat`: anger fades a point a second, its heart beats to it, and the
/// target is let go below 80.
#[test]
fn anger_fades_and_lets_go_of_the_target() {
    let mut a = deep_dark(755, GameMode::Survival, 14.0);
    let player = a.player;
    let warden = listening_warden(&mut a);
    // A blow would be heard, and anger it more.
    a.world()
        .entity_mut(warden)
        .remove::<(MeleeAttackGoal, SonicBoomGoal)>();
    let beats = |a: &mut Arena| {
        let metadata = a.world().get::<EntityMetadata>(warden).unwrap();
        match metadata.get(ids::HEARTBEAT_INTERVAL_TICKS) {
            Some(DataItemEntryPayload::DataItemIntPayload(ticks)) => ticks.value,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(beats(&mut a), 40, "calm");
    combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
    a.ticks(2);
    let angry = anger(&mut a, warden);
    assert!((99..=100).contains(&angry), "{angry}");
    assert_eq!(target(&mut a, warden), Some(player), "it strikes back");
    assert_eq!(beats(&mut a), 10, "angry");
    a.ticks(200);
    let later = anger(&mut a, warden);
    assert!((angry - 11..=angry - 9).contains(&later), "{later}");
    wait(&mut a, 260, "it lets go", |a| target(a, warden).is_none());
    assert!(anger(&mut a, warden) < 80);
}

/// `behavior.sniff`: near a player it stops and sniffs, and one within six
/// blocks angers it.
#[test]
fn a_warden_smells_a_player_who_is_near() {
    for (away, near) in [(4.0, true), (15.0, false)] {
        let mut a = deep_dark(756, GameMode::Survival, away);
        let warden = a.adult(WARDEN, GROUND);
        a.world()
            .entity_mut(warden)
            .remove::<(RandomStrollGoal, InvestigateGoal)>();
        wait(&mut a, 5, "it sniffs", |a| {
            flag(a, warden, actor_flags::SNIFFING)
        });
        a.ticks(SNIFFS + 5);
        assert!(!flag(&mut a, warden, actor_flags::SNIFFING));
        assert_eq!(anger(&mut a, warden) > 0, near, "{away} blocks away");
        // Either way it knows where to look.
        let tick = a.world().resource::<crate::ecs::TickCounter>().current;
        let place = a.world().get::<Suspicion>(warden).unwrap().place(tick);
        let smelled = place.expect("a place to look at");
        assert!(smelled.distance(GROUND + DVec3::X * away) < 0.01);
    }
}

/// `behavior.investigate_suspicious_location`: it goes to where the noise was.
#[test]
fn a_warden_looks_where_the_noise_was() {
    let mut a = deep_dark(757, GameMode::Creative, 14.0);
    let warden = a.adult(WARDEN, GROUND);
    a.world()
        .entity_mut(warden)
        .remove::<(SniffGoal, RandomStrollGoal)>();
    a.ticks(2);
    let noise = IVec3::new(0, 64, -7);
    at_block(a.world(), noise, GameEvent::BlockChange, None);
    let place = noise.as_dvec3() + DVec3::splat(0.5);
    wait(&mut a, 100, "it gets there", |a| {
        a.feet(warden).distance(place) < 2.5
    });
}

/// `behavior.sonic_boom`: it strikes a player it cannot reach through a wall
/// and through armour, for its ten points.
#[test]
fn a_sonic_boom_goes_through_walls_and_armour() {
    let mut a = deep_dark(758, GameMode::Survival, 10.0);
    let player = a.player;
    for y in 64..68 {
        for z in -8..=8 {
            a.set_block(IVec3::new(5, y, z), "minecraft:stone");
        }
    }
    let mut armour = ArmourInventory::default();
    let plate = world_stack(a.world(), "minecraft:netherite_chestplate", 1).unwrap();
    armour.inventory_mut().set_item(1, plate).unwrap();
    a.world().entity_mut(player).insert(armour);
    let warden = listening_warden(&mut a);
    a.world().entity_mut(warden).remove::<MeleeAttackGoal>();
    combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
    a.ticks(150);
    assert_eq!(player_health(&mut a), HEALTH, "not at once");
    wait(&mut a, 120, "it charges", |a| {
        flag(a, warden, actor_flags::SONIC_BOOM)
    });
    a.ticks(30);
    assert_eq!(player_health(&mut a), HEALTH, "it charges for 1.7 seconds");
    a.ticks(8);
    let lost = HEALTH - player_health(&mut a);
    assert!((9.0..=10.0).contains(&lost), "{lost}");
}

/// `mob_effect`: whoever can be hurt within 20 blocks sees less.
#[test]
fn darkness_surrounds_a_warden() {
    let darkness = EffectType::from_name("darkness").unwrap();
    for (mode, dark) in [(GameMode::Survival, true), (GameMode::Creative, false)] {
        let mut a = deep_dark(759, mode, 15.0);
        let player = a.player;
        listening_warden(&mut a);
        a.ticks(5);
        let effect = a
            .world()
            .get::<Effects>(player)
            .and_then(|effects| effects.get(darkness).cloned());
        assert_eq!(effect.is_some(), dark, "{mode:?}");
        if let Some(effect) = effect {
            assert!((240..=260).contains(&effect.duration_ticks), "13 seconds");
        }
    }
}

/// The player a warden is angry at is in its record, also when the player is
/// not there as it loads: when the player comes back, so does the anger.
#[test]
fn a_warden_remembers_its_grudge_over_a_save() {
    let mut a = deep_dark(760, GameMode::Survival, 12.0);
    let player = a.player;
    let warden = listening_warden(&mut a);
    provoke(a.world(), warden, player, 60, Provocation::Combat);
    let record = encode_for_tests(a.world(), warden);
    a.world().despawn(warden);
    let id = a
        .world()
        .entity_mut(player)
        .take::<PlayerUniqueId>()
        .unwrap();

    let loaded = restore_mob(a.world(), &record).unwrap();
    a.world()
        .entity_mut(loaded)
        .remove::<(SniffGoal, RandomStrollGoal, InvestigateGoal)>();
    a.ticks(45);
    assert_eq!(anger(&mut a, loaded), 0, "nobody here is that player");
    a.world().entity_mut(player).insert(id);
    a.ticks(25);
    let grudge = anger(&mut a, loaded);
    assert!((50..=60).contains(&grudge), "{grudge}");
}

/// Logging out does not calm it: it knows the player again.
#[test]
fn a_warden_remembers_who_logged_out() {
    let mut a = deep_dark(762, GameMode::Survival, 12.0);
    let player = a.player;
    let warden = listening_warden(&mut a);
    a.world()
        .entity_mut(warden)
        .remove::<(SniffGoal, RandomStrollGoal, InvestigateGoal)>();
    provoke(a.world(), warden, player, 60, Provocation::Combat);
    // To the server's mobs somebody who left is no player any more.
    a.world().entity_mut(player).remove::<Player>();
    a.ticks(45);
    assert_eq!(anger(&mut a, warden), 0, "nobody is here");
    a.world().entity_mut(player).insert(Player);
    a.ticks(25);
    let grudge = anger(&mut a, warden);
    assert!((50..=60).contains(&grudge), "{grudge}");
}

/// A record cannot make a warden angrier than it gets, nor fill its memory.
#[test]
fn a_forged_record_stays_within_bounds() {
    use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};
    let mut a = deep_dark(761, GameMode::Survival, 12.0);
    let warden = listening_warden(&mut a);
    let record = encode_for_tests(a.world(), warden);
    a.world().despawn(warden);
    let NBTTag::Compound(mut root) = NBTTag::read(&mut &record[..], LittleEndian).unwrap() else {
        panic!("a compound");
    };
    let nuisances = (0..5_000i64).map(|other| {
        let id = if other == 0 { 4711 } else { 10_000 + other };
        let nuisance = tag::Compound::builder()
            .with_long("ActorId", id)
            .with_int("Anger", i32::MAX);
        NBTTag::Compound(nuisance.build())
    });
    let nuisances = NBTTag::List(tag::List(nuisances.collect()));
    root.0.insert("Nuisances".to_owned(), nuisances);
    let mut forged = Vec::new();
    NBTTag::Compound(root)
        .write(&mut forged, LittleEndian)
        .unwrap();
    let loaded = restore_mob(a.world(), &forged).unwrap();
    a.ticks(2);
    assert!(anger(&mut a, loaded) <= 150);
    let again = encode_for_tests(a.world(), loaded);
    assert!(again.len() < 20_000, "{} bytes", again.len());
}
