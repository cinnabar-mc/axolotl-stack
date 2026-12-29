//! The warden and what shriekers do about it: its native `AddActor`, and what
//! BDS 1.26.71 recorded of it (`measured/mobs/warden.json` and
//! `shrieker.json`, `docs/research/warden-bds-1.26.71.md`): coming out of the
//! ground and digging in again, whom it smells, hears and walks into, its
//! anger, roar, blows and boom, and its record.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{DataItemEntryPayload, EnumsActorEvent, Vec3};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use serde_json::{Map, Value};
use unastar_data::actor_components::body::ActorDamageCause;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::drowned::summon;
use super::facets::{Arena, arena_of, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{GROUND, flag, target, wait};
use crate::entity::components::{
    ActiveEffect, ArmourInventory, EffectType, Effects, GameMode, Health, Player, PlayerInput,
    PlayerState, Position, Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::warden::{DigGoal, InvestigateGoal, SniffGoal, SonicBoomGoal};
use crate::entity::mob::components::{KnockbackPower, MeleeAttackGoal, Pushable, RandomStrollGoal};
use crate::entity::mob::life::suspicion::{self, Provocation, Suspicion, level, provoke};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob, unique_id};
use crate::entity::mob::*;
use crate::entity::player_life::death::kill_player;
use crate::entity::player_life::respawn::respawn;
use crate::entity::projectile::ProjectileFlight;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::vibration::{GameEvent, at_block, by_actor};
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::scoreboard::PlayerUniqueId;

const WARDEN: &str = "minecraft:warden";
/// Ticks `behavior.emerge`, `behavior.roar`, `behavior.sniff` and
/// `behavior.dig` last, and how long it waits before it digs.
const EMERGES: u64 = 140;
const ROARS: u64 = 84;
const DIGS: u64 = 110;
const PATIENCE: u64 = 1200;
const HEALTH: f32 = 10_000.0;

/// A floor by day without natural spawns, and a player who can take a lot,
/// `away` blocks east of the middle.
fn deep_dark(seed: u64, mode: GameMode, away: f64) -> Arena {
    in_the_dark(floor(seed, Difficulty::Normal, mode), away)
}

/// `a` as [`deep_dark`] has it.
fn in_the_dark(mut a: Arena, away: f64) -> Arena {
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
            let held = a.world().get::<Suspicion>(warden).unwrap();
            assert!(held.place().is_some());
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

/// The ticks, of `ticks`, in which the player got darkness, new or again.
/// `before` is done ahead of each.
fn darkened(a: &mut Arena, ticks: i64, mut before: impl FnMut(&mut Arena, i64)) -> Vec<i64> {
    let darkness = EffectType::from_name("darkness").unwrap();
    let player = a.player;
    let (mut given, mut left) = (Vec::new(), 0);
    for tick in 0..ticks {
        before(a, tick);
        a.ticks(1);
        let now = a
            .world()
            .get::<Effects>(player)
            .and_then(|effects| effects.get(darkness))
            .map_or(0, |effect| effect.duration_ticks);
        if now > left {
            given.push(tick);
        }
        left = now;
    }
    given
}

/// The ticks in which BDS gave the player of `round` darkness.
fn darkened_on_bds(round: &Value) -> Vec<i64> {
    let rows = rows(round, "effects").iter();
    rows.filter(|row| row[1] != "Remove").map(tick_of).collect()
}

/// `mob_effect`: the darkness comes again when it did on BDS, every 121 ticks,
/// and never to a creative player or a spectator.
#[test]
fn darkness_comes_as_often_as_on_bds() {
    let rounds = measured("warden", "life-anger");
    for (name, mode) in [
        ("adventure at 12", GameMode::Adventure),
        ("creative at 12", GameMode::Creative),
        ("spectator at 12", GameMode::Spectator),
    ] {
        for bds in rounds[name].as_array().unwrap() {
            let mut a = deep_dark(783, mode, 12.0);
            a.adult(WARDEN, GROUND);
            let given = darkened(&mut a, bds["ticks"].as_i64().unwrap(), |_, _| {});
            let theirs = darkened_on_bds(bds);
            assert_eq!(given, theirs, "{name}");
            if mode == GameMode::Adventure {
                assert_eq!(theirs[..4], [0, 121, 242, 363], "{name}");
            }
        }
    }
}

/// `mob_effect`: the clock of the darkness runs on with nobody near. A player who
/// is 60 blocks away from tick 40 to 400 gets it at 484, not on coming back; so
/// does one who was away from the start, as when BDS's warden got near a player
/// 26 blocks off for the first time (`still at 26`).
#[test]
fn darkness_keeps_its_beat_while_nobody_is_near() {
    let rounds = measured("warden", "boom-anger");
    for bds in rounds["flee at 12"].as_array().unwrap() {
        let theirs = darkened_on_bds(bds);
        assert_eq!(theirs, [0, 484, 605]);
        for (leaves, expected) in [(40, &theirs[..]), (0, &theirs[1..])] {
            let mut a = deep_dark(785, GameMode::Survival, 12.0);
            let player = a.player;
            let warden = a.adult(WARDEN, GROUND);
            hold_still(&mut a, warden);
            let given = darkened(&mut a, bds["ticks"].as_i64().unwrap(), |a, tick| {
                if tick == leaves {
                    a.move_player(GROUND + DVec3::X * 60.0);
                }
                match tick {
                    10 => {
                        combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
                    }
                    400 => a.move_player(GROUND + DVec3::X * 12.0),
                    _ => {}
                }
            });
            assert_eq!(given, expected, "away from {leaves}");
        }
    }
    let late = measured("warden", "player-anger");
    assert_eq!(darkened_on_bds(&late["still at 26"][0]), [484, 605]);
}

/// 15 blocks off and six up on a ledge that only stairs at its side lead to, a
/// place is near enough for one search, and no part of the straight way there
/// has ground at its height: it goes the whole way at once, after a noise and
/// after a player.
#[test]
fn it_climbs_side_stairs_to_a_ledge_a_search_away() {
    const LEDGE: IVec3 = IVec3::new(15, 69, 0);
    let top = GROUND + DVec3::new(15.0, 6.0, 0.0);
    for hunts in [false, true] {
        let mode = if hunts {
            GameMode::Survival
        } else {
            GameMode::Creative
        };
        let mut a = deep_dark(784, mode, 15.0);
        for down in 0..6 {
            for y in 64..=LEDGE.y - down {
                a.set_block(IVec3::new(LEDGE.x, y, down), "minecraft:stone");
            }
        }
        a.move_player(top);
        let player = a.player;
        let warden = a.adult(WARDEN, GROUND);
        a.world()
            .entity_mut(warden)
            .remove::<(SniffGoal, RandomStrollGoal, SonicBoomGoal)>();
        a.ticks(2);
        if hunts {
            combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
        } else {
            suspicion::disturb(a.world(), warden, top);
        }
        // Up the last stair it is beside the ledge and strikes from there.
        wait(&mut a, 300, "it climbs to the ledge", |a| {
            let feet = a.feet(warden);
            feet.y >= top.y - 1.01 && feet.distance(top) < 2.5
        });
        if hunts {
            wait(&mut a, 60, "it hits", |a| player_health(a) < HEALTH);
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

/// `record` with these `Nuisances`: the id, the anger and `Priority`, which our
/// older records do not have.
fn with_nuisances(
    record: &[u8],
    nuisances: impl Iterator<Item = (i64, i32, Option<u8>)>,
) -> Vec<u8> {
    let NBTTag::Compound(mut root) = NBTTag::read(&mut &record[..], LittleEndian).unwrap() else {
        panic!("a compound");
    };
    let nuisances = nuisances.map(|(id, anger, priority)| {
        let mut nuisance = tag::Compound::builder()
            .with_long("ActorId", id)
            .with_int("Anger", anger);
        if let Some(priority) = priority {
            nuisance = nuisance.with_byte("Priority", priority);
        }
        NBTTag::Compound(nuisance.build())
    });
    let nuisances = NBTTag::List(tag::List(nuisances.collect()));
    root.0.insert("Nuisances".to_owned(), nuisances);
    let mut forged = Vec::new();
    NBTTag::Compound(root)
        .write(&mut forged, LittleEndian)
        .unwrap();
    forged
}

/// A grudge is known again by the id and by what it was held against: a mob
/// with the number of a player is not that player, nor the other way round.
#[test]
fn a_saved_grudge_tells_a_player_from_a_mob_with_its_number() {
    let mut a = deep_dark(763, GameMode::Survival, 12.0);
    let player = a.player;
    let cow = a.adult("minecraft:cow", GROUND + DVec3::Z * 12.0);
    let cow_id = unique_id(a.world(), cow);
    let warden = listening_warden(&mut a);
    let record = encode_for_tests(a.world(), warden);
    a.world().despawn(warden);
    for (id, priority, blamed) in [
        (4711, 0, Some(player)),
        (4711, 1, None),
        (cow_id, 1, Some(cow)),
        (cow_id, 0, None),
    ] {
        let forged = with_nuisances(&record, [(id, 60, Some(priority))].into_iter());
        let loaded = restore_mob(a.world(), &forged).unwrap();
        a.world()
            .entity_mut(loaded)
            .remove::<(SniffGoal, RandomStrollGoal, InvestigateGoal)>();
        a.ticks(2);
        let angriest = suspicion::angriest(a.world(), loaded).map(|(actor, _)| actor);
        assert_eq!(angriest, blamed, "{id} with Priority {priority}");
        a.world().despawn(loaded);
    }
}

/// A record cannot make a warden angrier than it gets, nor fill its memory.
#[test]
fn a_forged_record_stays_within_bounds() {
    let mut a = deep_dark(761, GameMode::Survival, 12.0);
    let warden = listening_warden(&mut a);
    let record = encode_for_tests(a.world(), warden);
    a.world().despawn(warden);
    let forged = with_nuisances(
        &record,
        (0..5_000i64).map(|other| {
            let id = if other == 0 { 4711 } else { 10_000 + other };
            (id, i32::MAX, None)
        }),
    );
    let loaded = restore_mob(a.world(), &forged).unwrap();
    a.ticks(2);
    assert!(anger(&mut a, loaded) <= 150);
    let again = encode_for_tests(a.world(), loaded);
    assert!(again.len() < 20_000, "{} bytes", again.len());
}

/// The rounds of `set` in the table `file` (`tools/bds-sweep/warden_probe.py`).
fn measured(file: &str, set: &str) -> Map<String, Value> {
    let path = format!(
        "{}/../unastar-data/data/measured/mobs/{file}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let table: Value = serde_json::from_str(&text).expect("the table is JSON");
    table["sets"][set].as_object().expect("a set").clone()
}

fn rows<'a>(round: &'a Value, what: &str) -> &'a [Value] {
    round[what].as_array().map_or(&[], Vec::as_slice)
}

fn num(value: &Value) -> f64 {
    value.as_f64().expect("a number")
}

fn tick_of(row: &Value) -> i64 {
    row[0].as_i64().expect("a tick")
}

/// The ticks BDS set (`on`) or cleared `flag`.
fn flagged(round: &Value, flag: &str, on: bool) -> Vec<i64> {
    rows(round, "flags")
        .iter()
        .filter(|row| row[1] == flag && row[2] == on)
        .map(tick_of)
        .collect()
}

/// What a warden of ours did, by the tick since it came, as the table has it.
#[derive(Default)]
struct Told {
    /// Each time its anger rose: the tick and what it was then.
    anger: Vec<(i64, i32)>,
    /// `(tick, flag, on)`.
    flags: Vec<(i64, u32, bool)>,
    /// `(tick, points)` the player lost.
    hits: Vec<(i64, f32)>,
    /// The places of the boom, and the player's pushes.
    boom: Vec<(i64, DVec3)>,
    pushes: Vec<(i64, DVec3)>,
    /// The ticks it took a vibration.
    hears: Vec<i64>,
    sounds: Vec<String>,
    gone: Option<i64>,
}

const SHOWN: [u32; 5] = [
    actor_flags::EMERGING,
    actor_flags::DIGGING,
    actor_flags::ROARING,
    actor_flags::SNIFFING,
    actor_flags::SONIC_BOOM,
];

impl Told {
    fn flagged(&self, flag: u32, on: bool) -> Vec<i64> {
        self.flags
            .iter()
            .filter(|row| row.1 == flag && row.2 == on)
            .map(|row| row.0)
            .collect()
    }
}

/// Play `ticks` ticks and note what the warden does. `before` is done ahead of
/// each, as BDS runs scripts ahead of its actors.
fn follow(
    a: &mut Arena,
    warden: Entity,
    ticks: i64,
    mut before: impl FnMut(&mut Arena, i64),
) -> Told {
    let mut told = Told::default();
    let (mut last, mut health) = (0, player_health(a));
    let mut shown = [false; SHOWN.len()];
    a.packets();
    for tick in 0..ticks {
        before(a, tick);
        a.ticks(1);
        if a.world().get_entity(warden).is_err() {
            told.gone = Some(tick);
            break;
        }
        let level = anger(a, warden);
        if level > last {
            told.anger.push((tick, level));
        }
        last = level;
        for (index, flag_id) in SHOWN.into_iter().enumerate() {
            let on = flag(a, warden, flag_id);
            if on != shown[index] {
                told.flags.push((tick, flag_id, on));
            }
            shown[index] = on;
        }
        let now = player_health(a);
        if now < health {
            told.hits.push((tick, health - now));
        }
        health = now;
        for packet in a.packets() {
            match packet {
                McpePacketData::LevelEventGenericPacket(event) if event.event_id == 2039 => {
                    told.boom.push((tick, place_of(&event.__ctd__.0)));
                }
                McpePacketData::SetActorMotionPacket(motion)
                    if motion.target_runtime_id.actor_runtime_id == 1 =>
                {
                    let Vec3 { x, y, z } = motion.motion;
                    told.pushes
                        .push((tick, DVec3::new(x.into(), y.into(), z.into())));
                }
                McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::VibrationDetected =>
                {
                    told.hears.push(tick);
                }
                McpePacketData::LevelSoundEventPacket(sound) => {
                    told.sounds.push(sound.sound_event.to_string());
                }
                _ => {}
            }
        }
    }
    told
}

/// `x`, `y` and `z` of a level event that carries a place.
fn place_of(body: &[u8]) -> DVec3 {
    let axis = |name: u8| {
        let head = [5, 1, name];
        let at = body.windows(3).position(|part| part == head);
        let from = at.expect("an axis") + head.len();
        f64::from(f32::from_le_bytes(body[from..from + 4].try_into().unwrap()))
    };
    DVec3::new(axis(b'x'), axis(b'y'), axis(b'z'))
}

/// It cannot walk, as the wardens of the table that stand still.
fn hold_still(a: &mut Arena, mob: Entity) {
    let slowness = EffectType::from_name("slowness").unwrap();
    let effect = ActiveEffect::new(255, 20_000);
    crate::entity::effects::give(a.world(), mob, slowness, effect);
}

/// Let the balls of `balls` (`[tick, x, z, 'nobody']`) that are due at `tick`
/// fall beside the warden, thrown by the player unless by nobody.
fn drop_balls(a: &mut Arena, balls: &[Value], tick: i64) {
    let player = a.player;
    for ball in balls.iter().filter(|ball| tick_of(ball) == tick) {
        let from = GROUND + DVec3::new(num(&ball[1]), 1.5, num(&ball[2]));
        let world = a.world();
        let thrown =
            spawn_mob(world, "minecraft:snowball", from, 0.0, SpawnCause::Spawned).unwrap();
        world.get_mut::<ProjectileFlight>(thrown).unwrap().owner =
            ball[3].is_null().then_some(player);
        world.get_mut::<Velocity>(thrown).unwrap().0 = DVec3::Y * -0.6;
    }
}

/// The balls a round's name lists.
fn balls_of(list: &str) -> Vec<Value> {
    serde_json::from_str(&list.replace('\'', "\"")).unwrap()
}

/// The first number after `word` in a round's name.
fn named(name: &str, word: &str) -> Option<f64> {
    let rest = &name[name.find(word)? + word.len()..];
    let end = rest.find([',', ' ']).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn assert_near(what: &str, ours: i64, bds: i64, slack: i64) {
    assert!(
        (ours - bds).abs() <= slack,
        "{what}: ours {ours}, BDS {bds}, at most {slack} apart"
    );
}

/// `behavior.sniff`, `anger_level`, `behavior.investigate_suspicious_location`,
/// `behavior.roar`, `behavior.melee_box_attack`: a player who does nothing at
/// all is smelled, walked into, roared at and struck, when BDS struck it. This
/// is the player ours never hit.
#[test]
fn a_player_who_does_nothing_is_struck_when_bds_struck_it() {
    for (name, runs) in measured("warden", "player-anger") {
        if !name.starts_with("still at") || name.contains("wall") || name.ends_with("26") {
            continue;
        }
        let bds = &runs[0];
        let away = named(&name, "at ").unwrap();
        let mut a = deep_dark(771, GameMode::Survival, away);
        let warden = a.adult(WARDEN, GROUND);
        let told = follow(&mut a, warden, 560, |_, _| {});

        // What came before the first blow; from then on BDS pushed it about.
        let struck = tick_of(&rows(bds, "hurts")[0]) - 1;
        let expected: Vec<_> = rows(bds, "anger")
            .iter()
            .filter(|row| tick_of(row) < struck)
            .take(4)
            .collect();
        assert_eq!(
            expected.len(),
            4,
            "{name}: smelled or touched thrice, roared"
        );
        assert!(told.anger.len() >= 4, "{name}: {:?}", told.anger);
        // It walks up to 23 blocks: a tick for every other block.
        let slack = 4 + (away / 2.0) as i64;
        for (ours, bds) in told.anger.iter().zip(&expected) {
            assert_near(&format!("{name}, angrier"), ours.0, tick_of(bds), slack);
            assert_near(
                &format!("{name}, anger"),
                ours.1.into(),
                num(&bds[1]) as i64,
                2,
            );
        }
        assert_eq!(told.flagged(actor_flags::SNIFFING, true)[0], 0, "{name}");
        assert_eq!(
            told.flagged(actor_flags::SNIFFING, false)[0],
            flagged(bds, "SNIFFING", false)[0],
            "{name}: the sniff"
        );
        let roar = told.flagged(actor_flags::ROARING, true)[0];
        let roared = told.flagged(actor_flags::ROARING, false)[0];
        let theirs = flagged(bds, "ROARING", false)[0];
        assert_eq!(
            roared - roar,
            theirs - flagged(bds, "ROARING", true)[0],
            "{name}"
        );
        // A blow is told a tick late on BDS.
        assert_near(
            &format!("{name}, from the roar to the blow"),
            told.hits[0].0 - roared,
            struck - theirs,
            2,
        );
        for (blow, next) in told.hits.iter().zip(&told.hits[1..]) {
            assert_eq!(next.0 - blow.0, 20, "{name}: a blow a second");
            assert!((blow.1 - 30.0).abs() < 1e-3, "{name}: {}", blow.1);
        }
        assert!(
            !told.sounds.iter().any(|sound| sound == "roar"),
            "clients sound the roar"
        );
    }
}

/// `heartbeat`: at the anger of the measured rounds its heart beats as often as
/// in the rounds with an unchanged warden, which went alike to the tick.
#[test]
fn its_heart_beats_to_its_anger_as_on_bds() {
    let plain = measured("warden", "player");
    let told = measured("warden", "player-anger");
    let mut a = deep_dark(772, GameMode::Creative, 12.0);
    let warden = listening_warden(&mut a);
    let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 14.0);
    let mut beats_at = |level: i32| {
        a.world().entity_mut(warden).insert(Suspicion::default());
        // It forgets a point in its first tick.
        provoke(a.world(), warden, cow, level + 1, Provocation::Combat);
        a.ticks(1);
        assert_eq!(anger(&mut a, warden), level);
        let metadata = a.world().get::<EntityMetadata>(warden).unwrap();
        match metadata.get(ids::HEARTBEAT_INTERVAL_TICKS) {
            Some(DataItemEntryPayload::DataItemIntPayload(ticks)) => i64::from(ticks.value),
            other => panic!("{other:?}"),
        }
    };
    // Half a tick goes to the even number: 29.5 at an anger of 28, which one
    // that came with 35 has 129 ticks into this round, and 14.5 at 68 below.
    let half = &measured("shrieker", "places")["a floor 6 up, 1"][0];
    let half = rows(half, "beats").iter().find(|beat| tick_of(beat) == 129);
    assert_eq!(beats_at(28), half.expect("a beat")[1].as_i64().unwrap());
    let mut compared = 0;
    for name in [
        "still at 4",
        "still at 6",
        "still at 8",
        "still at 20",
        "still at 23",
    ] {
        for row in rows(&told[name][0], "anger") {
            let (tick, level) = (tick_of(row), num(&row[1]) as i32);
            let beats = rows(&plain[name][0], "beats");
            let Some(beat) = beats.iter().find(|beat| tick_of(beat) == tick) else {
                // It beats no faster than at 80.
                assert!(level > 80, "{name}: {level}");
                continue;
            };
            assert_eq!(beats_at(level), beat[1].as_i64().unwrap(), "anger {level}");
            compared += 1;
        }
    }
    assert!(compared >= 15, "{compared}");
}

/// `behavior.sonic_boom`: who it can reach (the player's place is its eye's),
/// when the charge starts and strikes, and the next one, where it shows, what it hurts and how
/// it pushes, through a wall, a shield and netherite.
#[test]
fn a_boom_comes_where_when_and_as_hard_as_on_bds() {
    let (mut booms, mut again) = (0, 0);
    let rounds = measured("warden", "boom-anger").into_iter();
    for (name, runs) in rounds.chain(measured("warden", "edges-anger")) {
        if !name.starts_with("struck at") {
            continue;
        }
        let bds = &runs[0];
        let away = named(&name, "at ").unwrap();
        let up = named(&name, "up ").unwrap_or(0.0);
        let aside = named(&name, "aside ").unwrap_or(0.0);
        let mut a = deep_dark(773, GameMode::Survival, 0.0);
        let player = a.player;
        a.move_player(GROUND + DVec3::new(away, up, aside));
        if name.contains("wall") {
            for (x, y, z) in (2..5)
                .flat_map(|x| (64..70).map(move |y| (x, y)))
                .flat_map(|(x, y)| (-8..=8).map(move |z| (x, y, z)))
            {
                a.set_block(IVec3::new(x, y, z), "minecraft:stone");
            }
        }
        if name.contains("shield") {
            a.world().get_mut::<PlayerState>(player).unwrap().sneaking = true;
        }
        if name.contains("wear") {
            let mut armour = ArmourInventory::default();
            for (slot, piece) in ["helmet", "chestplate", "leggings", "boots"]
                .iter()
                .enumerate()
            {
                let item =
                    world_stack(a.world(), &format!("minecraft:netherite_{piece}"), 1).unwrap();
                armour.inventory_mut().set_item(slot, item).unwrap();
            }
            a.world().entity_mut(player).insert(armour);
        }
        // A player on the ground keeps half of the pull down.
        let input = PlayerInput {
            on_ground: true,
            velocity: DVec3::Y * -0.0784,
            ..PlayerInput::default()
        };
        a.world().entity_mut(player).insert(input);
        let warden = a.adult(WARDEN, GROUND);
        hold_still(&mut a, warden);
        // Until it could boom again; where BDS did, until that one struck. Ours
        // stands where BDS pushed the player away, some of them out of reach.
        let theirs = flagged(bds, "SONIC_BOOM", true);
        let ticks = if theirs.len() > 1 { 350 } else { 272 };
        let told = follow(&mut a, warden, ticks, |a, tick| {
            if tick == 10 {
                combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
            }
        });
        let ours = told.flagged(actor_flags::SONIC_BOOM, true);
        assert_eq!(ours.first(), theirs.first(), "{name}: the charge starts");
        let Some(first) = rows(bds, "boom").first().map(tick_of) else {
            assert!(told.boom.is_empty() && told.hits.is_empty(), "{name}");
            continue;
        };
        booms += 1;
        if let Some(charge) = theirs.get(1) {
            assert_eq!(ours.get(1), Some(charge), "{name}: the next charge");
            let next = rows(bds, "boom").iter().map(tick_of);
            let next = next.filter(|tick| *tick > first).min();
            let shown = told.boom.iter().map(|boom| boom.0);
            assert_eq!(shown.max(), next, "{name}: the next strike");
            again += 1;
        }
        let shown: Vec<_> = rows(bds, "boom")
            .iter()
            .filter(|row| tick_of(row) == first)
            .collect();
        let boom: Vec<_> = told.boom.iter().filter(|boom| boom.0 < 272).collect();
        assert_eq!(boom.len(), shown.len(), "{name}: how far it shows");
        for ((tick, at), bds) in boom.into_iter().zip(shown) {
            assert_eq!(*tick, first, "{name}: it strikes");
            // BDS had the player to the south, ours has it to the east.
            let there = GROUND + DVec3::new(num(&bds[3]), num(&bds[2]), num(&bds[1]));
            assert!(at.distance(there) < 0.02, "{name}: {at} for {there}");
        }
        assert_eq!(told.hits.len(), theirs.len().min(2), "{name}");
        let hurts = &rows(bds, "hurts")[0];
        assert!(
            (f64::from(told.hits[0].1) - num(&hurts[1])).abs() < 0.01,
            "{name}"
        );
        let pushes: Vec<_> = rows(bds, "pushes")
            .iter()
            .filter(|row| tick_of(row) == first)
            .collect();
        let bds = pushes.last().expect("a push");
        let there = DVec3::new(num(&bds[3]), num(&bds[2]), num(&bds[1]));
        let mut ours = told.pushes.iter().filter(|push| push.0 < 272);
        let push = ours.next_back().expect("a push").1;
        assert!(push.distance(there) < 1e-3, "{name}: {push} for {there}");
    }
    assert!(booms >= 12, "{booms} booms were compared");
    assert!(again >= 5, "{again} second booms were compared");
}

/// Struck once, it hunts the player, who is pushed ahead of it, and kills it.
/// The player comes back 12 blocks from where the warden began: it roars, hunts
/// it again and strikes. BDS charged no boom in all that time, though the player
/// was in reach for a while before that blow: it took it anew.
#[test]
fn a_player_who_comes_back_is_hunted_from_the_beginning() {
    for bds in measured("warden", "boom-anger")["hunt at 12"]
        .as_array()
        .unwrap()
    {
        let (roars, roared) = (
            flagged(bds, "ROARING", true),
            flagged(bds, "ROARING", false),
        );
        assert_eq!((roars.len(), roared.len()), (2, 2), "BDS killed it twice");
        let blows: Vec<i64> = rows(bds, "sounds")
            .iter()
            .filter(|row| row[1] == "attack")
            .map(tick_of)
            .collect();
        let last = |roar: i64| *blows.iter().rfind(|blow| **blow < roar).expect("a blow");
        let mut deaths = vec![last(roars[1]), last(roars[0])];
        // Where BDS's warden was, a step behind the player.
        let path = rows(bds, "path");
        let chased = |tick: i64| {
            let next = path.iter().position(|row| tick_of(row) >= tick)?;
            let (from, to) = (&path[next.checked_sub(1)?], &path[next]);
            let part = (tick - tick_of(from)) as f64 / (tick_of(to) - tick_of(from)) as f64;
            Some(num(&from[3]) + part * (num(&to[3]) - num(&from[3])) + 1.7)
        };

        let mut a = in_the_dark(
            arena_of(779, Difficulty::Normal, GameMode::Survival, 4, |_| None),
            12.0,
        );
        let player = a.player;
        let warden = a.adult(WARDEN, GROUND);
        let (mut health, mut dead) = (HEALTH, false);
        let told = follow(&mut a, warden, 620, |a, tick| {
            if tick == 10 {
                combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
            }
            if dead {
                respawn(a.world(), player);
                a.move_player(GROUND + DVec3::X * 12.0);
                dead = false;
            }
            let now = player_health(a);
            if now < health && deaths.last().is_some_and(|death| tick > death - 8) {
                deaths.pop();
                assert!(kill_player(a.world(), player));
                dead = true;
            } else if deaths.len() == 2
                && let Some(at) = chased(tick).filter(|at| *at > 12.0)
            {
                a.move_player(GROUND + DVec3::X * at);
            }
            health = if dead { HEALTH } else { now };
        });
        assert!(
            deaths.is_empty(),
            "it struck: {:?} {:?}",
            told.hits,
            told.flags
        );
        assert_eq!(
            told.flagged(actor_flags::SONIC_BOOM, true),
            flagged(bds, "SONIC_BOOM", true),
            "no charge"
        );
        let ours = told.flagged(actor_flags::ROARING, true);
        assert_eq!(ours.len(), 2, "{ours:?}");
        for (ours, bds) in ours.iter().zip(&roars) {
            assert_near("it roars", *ours, *bds, 8);
        }
        let hunts = told.flagged(actor_flags::ROARING, false)[0];
        assert_near("it hunts again", hunts, roared[0], 4);
        let blow = told.hits.iter().map(|hit| hit.0).find(|hit| *hit > hunts);
        assert_near("it strikes", blow.expect("a blow"), last(roars[1]), 8);
    }
}

/// The first boom waits 200 ticks also for somebody it had calmed down about and
/// who strikes it again.
#[test]
fn a_boom_waits_anew_for_who_it_had_let_go() {
    let mut a = deep_dark(780, GameMode::Survival, 8.0);
    let player = a.player;
    let warden = a.adult(WARDEN, GROUND);
    hold_still(&mut a, warden);
    let told = follow(&mut a, warden, 380, |a, tick| match tick {
        10 | 160 => {
            combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
        }
        150 => {
            a.world().entity_mut(warden).insert(Suspicion::default());
        }
        155 => assert!(target(a, warden).is_none(), "it let go"),
        _ => {}
    });
    assert_eq!(told.flagged(actor_flags::SONIC_BOOM, true), [360]);
}

/// `anger_level`, `vibration_listener`: balls that land near it, thrown by the
/// player or by nobody: which of them it hears, and how much each angers it.
#[test]
fn a_second_projectile_gives_the_shooter_away() {
    let mut compared = 0;
    for (name, runs) in measured("warden", "noise-anger-quiet") {
        let Some((head, balls)) = name.split_once(", balls ") else {
            continue;
        };
        if !head.starts_with("ball at") {
            continue;
        }
        let bds = &runs[0];
        let balls = balls_of(balls);
        let away = named(head, "at ").unwrap();
        let mut a = arena_of(774, Difficulty::Normal, GameMode::Survival, 3, |_| None);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let player = a.player;
        let sneaking = PlayerState {
            sneaking: true,
            ..PlayerState::default()
        };
        a.world().entity_mut(player).insert((
            sneaking,
            PlayerInput::default(),
            PlayerUniqueId(4711),
        ));
        a.move_player(GROUND + DVec3::X * away);
        let warden = a.adult(WARDEN, GROUND);
        a.world()
            .entity_mut(warden)
            .remove::<(SniffGoal, RandomStrollGoal)>();
        hold_still(&mut a, warden);
        let told = follow(&mut a, warden, 200, |a, tick| {
            drop_balls(a, &balls, tick);
        });
        let theirs = rows(bds, "anger");
        assert_eq!(told.anger.len(), theirs.len(), "{name}: {:?}", told.anger);
        for (ours, bds) in told.anger.iter().zip(theirs) {
            assert_near(&name, ours.0, tick_of(bds), 2);
            assert_near(&name, ours.1.into(), num(&bds[1]) as i64, 1);
        }
        compared += 1;
    }
    assert!(compared >= 18, "{compared}");
}

/// `behavior.emerge`, `behavior.dig`: left alone, a warden comes out of the
/// ground, walks about for a minute and digs in, each to the tick.
#[test]
fn it_emerges_and_digs_in_when_bds_ones_did() {
    for bds in measured("warden", "life-anger")["rise at 26"]
        .as_array()
        .unwrap()
    {
        let mut a = deep_dark(775, GameMode::Creative, 26.0);
        let warden = summon(&mut a, WARDEN, "minecraft:spawn_emerging", GROUND, 0.0);
        let told = follow(&mut a, warden, 1500, |_, _| {});
        for (flag, name) in [
            (actor_flags::EMERGING, "EMERGING"),
            (actor_flags::DIGGING, "DIGGING"),
        ] {
            for (ours, bds) in told
                .flagged(flag, true)
                .iter()
                .zip(flagged(bds, name, true))
            {
                assert_near(name, *ours, bds, 1);
            }
        }
        assert_near(
            "it is out",
            told.flagged(actor_flags::EMERGING, false)[0],
            flagged(bds, "EMERGING", false)[0],
            1,
        );
        // The script sees it gone a tick later.
        let gone = rows(bds, "gone")[0].as_i64().unwrap() - 1;
        assert_near("it is gone", told.gone.expect("it is gone"), gone, 1);
        assert!(
            told.sounds.iter().all(|sound| sound == "spawn"),
            "{:?}",
            told.sounds
        );
    }
}

/// `anger_level`: a cow beside it is smelled, walked into and killed like a
/// player; a creative player beside it is not.
#[test]
fn it_goes_for_a_cow_as_on_bds() {
    let bds = &measured("warden", "player-anger")["cownear at 14"][0];
    let mut a = deep_dark(776, GameMode::Creative, 14.0);
    let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 4.0);
    hold_still(&mut a, cow);
    let warden = a.adult(WARDEN, GROUND);
    // The third time BDS's cow was heard; ours is still and smelled again.
    let told = follow(&mut a, warden, 460, |_, _| {});
    // The cow came a tick after the warden there.
    for (ours, bds) in told.anger.iter().zip(rows(bds, "anger")).take(2) {
        assert_near("angrier", ours.0, tick_of(bds), 4);
        assert_near("anger", ours.1.into(), num(&bds[1]) as i64, 1);
    }
    assert!(
        !told.flagged(actor_flags::ROARING, true).is_empty(),
        "it roars"
    );
    assert!(a.world().get_entity(cow).is_err() || a.world().get::<state::Dead>(cow).is_some());
}

const SHRIEKER: IVec3 = IVec3::new(0, 64, 0);

/// A shrieker the world grew at [`SHRIEKER`], with a player beside it who can
/// take a lot and nobody else about.
fn grown_shrieker(seed: u64) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, GameMode::Survival, 4, |_| None);
    crate::world::clock::set_time(a.world(), 6_000);
    let player = a.player;
    let input = PlayerInput {
        on_ground: true,
        ..PlayerInput::default()
    };
    a.world().entity_mut(player).insert((
        Health::new(HEALTH),
        PlayerState::default(),
        input,
        PlayerUniqueId(4711),
    ));
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:sculk_shrieker")
        .unwrap();
    let grown = entry
        .with_state_value(entry.default_state_id, "can_summon", StateValue::Byte(1))
        .unwrap();
    set_block(a.world(), SHRIEKER, grown, false);
    a.move_player(GROUND + DVec3::X * 3.0);
    a.ticks(5);
    a
}

/// Step on the shrieker for `ticks` ticks; whether it shrieked.
fn step_on_it(a: &mut Arena, ticks: u32) -> bool {
    a.packets();
    for tick in 0..ticks {
        let side = if tick % 2 == 0 { -0.2 } else { 0.2 };
        a.move_player(GROUND + DVec3::new(side, 0.5, 0.0));
        a.ticks(1);
    }
    a.packets().iter().any(|packet| {
        matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
            if sound.sound_event == "block.sculk_shrieker.shriek")
    })
}

fn is_dark(a: &mut Arena) -> bool {
    let darkness = EffectType::from_name("darkness").unwrap();
    let player = a.player;
    a.world()
        .get::<Effects>(player)
        .is_some_and(|effects| effects.has(darkness))
}

/// A warden within 24 blocks on every axis keeps a shrieker silent, one farther
/// off does not; and its answer darkens whoever is less than 40 blocks away.
#[test]
fn shriekers_keep_silent_and_darken_as_far_as_on_bds() {
    let (mut silent, mut answered) = (0, 0);
    for (name, runs) in measured("shrieker", "near") {
        let shrieked = rows(&runs[0], "shrieks").iter().any(|row| row[1] == true);
        if let Some(at) = name.strip_prefix("a warden at ") {
            let [x, y, z]: [i32; 3] = serde_json::from_str(at).unwrap();
            let mut a = grown_shrieker(781);
            if y > 0 {
                let floor = SHRIEKER + IVec3::new(x, y - 1, z);
                for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
                    a.set_block(floor + IVec3::new(dx, 0, dz), "minecraft:glass");
                }
            }
            let feet = GROUND + IVec3::new(x, y, z).as_dvec3();
            let warden = a.adult(WARDEN, feet);
            hold_still(&mut a, warden);
            a.ticks(2);
            assert_eq!(step_on_it(&mut a, 20), shrieked, "{name}");
            silent += u32::from(!shrieked);
        } else if shrieked && let Some(away) = named(&name, "").filter(|away| *away > 24.0) {
            let mut a = grown_shrieker(782);
            assert!(step_on_it(&mut a, 4), "{name}");
            a.move_player(GROUND + DVec3::Z * away);
            a.ticks(95);
            let dark = !rows(&runs[0], "effects").is_empty();
            assert_eq!(is_dark(&mut a), dark, "{name}");
            answered += 1;
        }
    }
    assert!(silent >= 5 && answered >= 4, "{silent}, {answered}");
}

/// A warden that comes out within six blocks of whoever called it is angry at
/// once, as in all 67 calls of the table.
#[test]
fn a_called_warden_minds_who_stands_near_as_on_bds() {
    let mut a = grown_shrieker(783);
    a.move_player(GROUND + DVec3::Y * 0.5);
    let mut near = 0;
    let mut all = 0;
    for (name, runs) in measured("shrieker", "calls") {
        for row in rows(&runs[0], "wardens") {
            let mut beats = rows(&runs[0], "beats").iter();
            let beat = beats.rfind(|beat| (tick_of(beat) - tick_of(row)).abs() <= 1);
            let Some(beat) = beat else { continue };
            // The table counts these from the corner of the block.
            let feet = SHRIEKER.as_dvec3() + DVec3::new(num(&row[1]), num(&row[2]), num(&row[3]));
            let warden = summon(&mut a, WARDEN, "minecraft:spawn_emerging", feet, 0.0);
            suspicion::rouse(a.world(), warden);
            // 27 ticks between two beats is an anger of 35.
            let minds = beat[1] == 27;
            assert_eq!(
                anger(&mut a, warden),
                if minds { 35 } else { 0 },
                "{name}: {row}"
            );
            a.world().despawn(warden);
            near += u32::from(minds);
            all += 1;
        }
    }
    assert!(near >= 40 && all - near >= 5, "{near} of {all}");
}

/// Every call after the third warning brings a warden, not only the fourth.
#[test]
fn a_shrieker_goes_on_calling_wardens() {
    let bds = &measured("shrieker", "calls")["all the time 0"][0];
    let comes: Vec<i64> = rows(bds, "wardens").iter().map(tick_of).collect();
    assert!(comes[1] - comes[0] < 210, "BDS: {comes:?}");
    let mut a = grown_shrieker(784);
    let mut found = Vec::new();
    for tick in 0..960 {
        step_on_it(&mut a, 1);
        let world = a.world();
        let mut mobs = world.query::<(Entity, &MobKind)>();
        let warden = mobs
            .iter(world)
            .find(|(_, kind)| kind.0.identifier.as_ref() == WARDEN)
            .map(|(mob, _)| mob);
        if let Some(warden) = warden {
            found.push(tick);
            world.despawn(warden);
        }
    }
    assert_eq!(found.len(), 2, "{found:?}");
    assert_near("the first", found[0], 690, 5);
    assert_near("the next", found[1] - found[0], 200, 5);
}

/// `suspect_tracking`: held fast, a warden still goes to the noise when it is
/// let go, half a minute later as on BDS, and right up to it. Of two noises it
/// goes to the last, the other way.
#[test]
fn it_remembers_a_place_until_it_has_been_there() {
    let rounds = measured("warden", "edges-anger");
    let slowness = EffectType::from_name("slowness").unwrap();
    for (name, side) in [
        ("place at 20, free 600, balls [[20, 7, 0, 'nobody']]", 1.0),
        (
            "place at 20, free 150, balls [[20, 7, 0, 'nobody'], [70, -7, 0, 'nobody']]",
            -1.0,
        ),
    ] {
        let bds = &rounds[name][0];
        let balls = balls_of(name.split_once("balls ").unwrap().1);
        let free = named(name, "free ").unwrap() as i64;
        let mut a = deep_dark(777, GameMode::Creative, 20.0);
        let warden = a.adult(WARDEN, GROUND);
        a.world().entity_mut(warden).remove::<RandomStrollGoal>();
        hold_still(&mut a, warden);
        // Where it is ahead of each tick, as the script saw it.
        let mut path = Vec::new();
        let told = follow(&mut a, warden, bds["ticks"].as_i64().unwrap(), |a, tick| {
            drop_balls(a, &balls, tick);
            if tick == free {
                crate::entity::effects::take(a.world(), warden, slowness);
            }
            path.push(a.feet(warden).x - GROUND.x);
        });
        let theirs: Vec<i64> = rows(bds, "hears")
            .iter()
            .map(|tick| tick.as_i64().unwrap())
            .collect();
        assert_eq!(told.hears.len(), theirs.len(), "{name}: {:?}", told.hears);
        for (ours, bds) in told.hears.iter().zip(theirs) {
            assert_near(name, *ours, bds, 2);
        }
        let held = path[..=free as usize].iter().map(|x| x.abs());
        assert!(held.fold(0.0, f64::max) < 0.1, "{name}: it cannot walk");
        // Up to where it was farthest; there it looked, and strolls on BDS.
        let farthest = rows(bds, "path")
            .iter()
            .map(|row| num(&row[1]) * side)
            .fold(0.0, f64::max);
        assert!(farthest > 6.0, "BDS went there: {farthest}");
        for row in rows(bds, "path") {
            let (tick, there) = (tick_of(row), num(&row[1]));
            let ours = path[tick as usize];
            assert!(
                (ours - there).abs() < 0.8,
                "{name}, {tick}: {ours}, BDS {there}"
            );
            if there * side >= farthest - 1e-9 {
                break;
            }
        }
        let end = path.last().unwrap() * side;
        assert!(
            (end - farthest).abs() < 0.8,
            "{name}: {end}, BDS {farthest}"
        );
    }
}

/// A boom waits for a while after a blow: in a pen with the player it only
/// strikes; the player out of reach, the charge starts as long after the last
/// blow as on BDS.
#[test]
fn a_boom_waits_after_a_blow_as_long_as_on_bds() {
    let rounds = measured("warden", "more-anger");
    for name in ["torn at 2", "tornlater at 2"] {
        let bds = &rounds[name][0];
        let charge = flagged(bds, "SONIC_BOOM", true)[0];
        let blow = rows(bds, "sounds")
            .iter()
            .filter(|row| row[1] == "attack" && tick_of(row) < charge)
            .map(tick_of)
            .next_back()
            .expect("a blow");
        let mut a = deep_dark(778, GameMode::Survival, 1.3);
        let player = a.player;
        let warden = a.adult(WARDEN, GROUND);
        let told = follow(&mut a, warden, 330, |a, tick| {
            if tick == 10 {
                combat::hurt_mob(a.world(), warden, hit(1.0, Some(player)));
            } else if tick == 225 {
                hold_still(a, warden);
                a.move_player(GROUND + DVec3::X * 10.0);
            }
        });
        let ours = told.flagged(actor_flags::SONIC_BOOM, true)[0];
        let last = told.hits.iter().map(|hit| hit.0).filter(|hit| *hit < ours);
        let last = last.max().expect("a blow");
        assert_eq!(ours - last, charge - blow, "{name}");
    }
}

/// How near a player is to the warden fades by one in ten minutes, and players
/// about share it: the growl of the next call tells.
#[test]
fn warnings_fade_and_are_shared_as_on_bds() {
    let growl = |round: &Value| {
        let sounds = rows(round, "sounds").iter();
        let mut growls = sounds.filter(|row| row[1].as_str().unwrap().starts_with("nearby_"));
        growls.next_back().expect("a growl")[1]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let call = |a: &mut Arena| {
        assert!(step_on_it(a, 4), "it shrieks");
        a.move_player(GROUND + DVec3::X * 3.0);
        let mut last = None;
        for _ in 0..100 {
            a.ticks(1);
            for packet in a.packets() {
                if let McpePacketData::LevelSoundEventPacket(sound) = packet {
                    let name = sound.sound_event.to_string();
                    last = Some(name)
                        .filter(|name| name.starts_with("nearby_"))
                        .or(last);
                }
            }
        }
        last.expect("a growl")
    };
    for (name, runs) in measured("shrieker", "fade") {
        let warnings = named(&name, "").unwrap() as u32;
        let wait = named(&name, "again ").unwrap() as u64;
        let mut a = grown_shrieker(785);
        for warning in 1..=warnings {
            call(&mut a);
            if warning < warnings {
                a.ticks(150);
            }
        }
        // Nothing happens meanwhile: the clock goes on.
        a.world().resource_mut::<crate::ecs::TickCounter>().current += wait - 104;
        assert_eq!(call(&mut a), growl(&runs[0]), "{name}");
    }
    for (name, runs) in measured("shrieker", "share") {
        let Some(away) = name.strip_prefix("was ").and_then(|name| named(name, "")) else {
            continue;
        };
        for bds in runs.as_array().unwrap() {
            let mut a = grown_shrieker(786);
            // Another player calls while ours stands there.
            let above = DVec3::Y * (0.5 + crate::entity::PLAYER_EYE_HEIGHT);
            let input = PlayerInput {
                on_ground: true,
                ..PlayerInput::default()
            };
            let other = a
                .world()
                .spawn((
                    Player,
                    Position(GROUND + above),
                    GameMode::Survival,
                    Health::default(),
                    input,
                    PlayerState::default(),
                ))
                .id();
            a.move_player(GROUND + DVec3::Z * away);
            for tick in 0..4 {
                let side = DVec3::X * if tick % 2 == 0 { -0.2 } else { 0.2 };
                a.world().get_mut::<Position>(other).unwrap().0 = GROUND + side + above;
                a.ticks(1);
            }
            a.world().despawn(other);
            a.move_player(GROUND + DVec3::X * 3.0);
            a.ticks(290);
            assert_eq!(call(&mut a), growl(bds), "{name}");
        }
    }
}
