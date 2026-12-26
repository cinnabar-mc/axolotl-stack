//! Pillager patrols: when and where the pack's spawn rule sends one, who is in
//! it, how it moves and how its members turn on a target together. How a
//! pillager fights is in [`illagers`](super::illagers).

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;

use super::drowned::summon;
use super::facets::Arena;
use super::pets::{flag, wait};
use super::rabbit::field;
use super::raiders::{GROUND, target, tough_player, without};
use super::villager::{UNSKILLED, fire, look, put_bed, villager};
use crate::command::exec::MobEvents;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{GameMode, Position};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::patrol::{FollowCaptainGoal, HoldGroundGoal, RandomBlockGoal};
use crate::entity::mob::components::{
    NearestAttackableTargetGoal, RandomStrollGoal, RangedAttackGoal,
};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::mob::village::settlement::Villages;
use crate::entity::mob::*;
use crate::entity::spawning::delayed::{DelayClocks, spawn_delayed};
use crate::world::rules::{Difficulty, GameRules};

const PILLAGER: &str = "minecraft:pillager";
const CAPTAIN: &str = "minecraft:promote_to_patrol_captain";
const FOLLOWER: &str = "minecraft:spawn_as_patrol_follower";
const CALM: &str = "minecraft:calm";
const MIDNIGHT: i64 = 18_000;
const NOON: i64 = 6_000;
/// Older than the 6,000 seconds the rule asks for.
const OLD: u64 = 130_000;

fn pillagers(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    let mut mobs = world.query_filtered::<(Entity, &MobKind), Without<Dead>>();
    mobs.iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == PILLAGER)
        .map(|(mob, _)| mob)
        .collect()
}

/// Let the rule's clocks ring until a patrol comes, at most `attempts` times.
fn ring(a: &mut Arena, attempts: usize) -> Vec<Entity> {
    for _ in 0..attempts {
        // One for each difficulty.
        a.world().resource_mut::<DelayClocks>().0 = vec![Some(0); 3];
        a.world().run_system_once(spawn_delayed).unwrap();
        let patrol = pillagers(a);
        if !patrol.is_empty() {
            return patrol;
        }
    }
    Vec::new()
}

/// The vanilla rule `pillager_patrol`: in the dark of an old enough world a
/// captain and one to four followers come 24 to 48 blocks from a player, on
/// every difficulty but Peaceful, unless `/mobevent` or `doMobSpawning` is off.
#[test]
fn a_patrol_comes_where_its_spawn_rule_says() {
    let on = MobEvents::default();
    let off = MobEvents {
        pillager_patrols: false,
        ..on
    };
    let hard = Difficulty::Hard;
    let cases = [
        ("easy", Difficulty::Easy, MIDNIGHT, OLD, on, true),
        ("normal", Difficulty::Normal, MIDNIGHT, OLD, on, true),
        ("hard", hard, MIDNIGHT, OLD, on, true),
        ("peaceful", Difficulty::Peaceful, MIDNIGHT, OLD, on, false),
        ("noon", hard, NOON, OLD, on, false),
        ("a young world", hard, MIDNIGHT, 100_000, on, false),
        ("the switch is off", hard, MIDNIGHT, OLD, off, false),
    ];
    for (what, difficulty, time, age, events, comes) in cases {
        let mut a = field(61, GameMode::Survival, 3, |_| None);
        a.move_player(GROUND);
        let world = a.world();
        world.resource_mut::<GameRules>().do_mob_spawning = true;
        world.resource_mut::<TickCounter>().current = age;
        world.insert_resource(difficulty);
        world.insert_resource(events);
        crate::world::clock::set_time(world, time);
        let patrol = ring(&mut a, 300);
        assert_eq!(!patrol.is_empty(), comes, "{what}");
        if !comes {
            continue;
        }
        assert!((2..=5).contains(&patrol.len()), "{what}: {}", patrol.len());
        let captains = patrol
            .iter()
            .filter(|&&mob| flag(&mut a, mob, actor_flags::IS_ILLAGER_CAPTAIN))
            .count();
        assert_eq!(captains, 1, "{what}");
        for &mob in &patrol {
            let leads = flag(&mut a, mob, actor_flags::IS_ILLAGER_CAPTAIN);
            let member = a.world().entity(mob);
            assert_eq!(member.contains::<RandomBlockGoal>(), leads);
            assert_eq!(member.contains::<FollowCaptainGoal>(), !leads);
            let way = a.feet(mob).distance(GROUND);
            assert!((22.0..=50.0).contains(&way), "{what}: {way} blocks away");
        }
    }

    let mut a = field(62, GameMode::Survival, 3, |_| None);
    a.move_player(GROUND);
    a.world().resource_mut::<TickCounter>().current = OLD;
    assert!(ring(&mut a, 300).is_empty(), "doMobSpawning is off");
}

/// `player_in_village_filter`: a player in or near a village is kept 48 blocks
/// clear of patrols.
#[test]
fn a_patrol_keeps_its_distance_from_a_village() {
    let mut a = field(63, GameMode::Survival, 5, |_| None);
    a.move_player(GROUND);
    put_bed(&mut a, IVec3::new(2, 64, 2));
    let resident = villager(&mut a, UNSKILLED, GROUND + DVec3::Z);
    look(&mut a, resident);
    assert_eq!(a.world().resource::<Villages>().len().0, 1);
    let world = a.world();
    world.resource_mut::<GameRules>().do_mob_spawning = true;
    world.resource_mut::<TickCounter>().current = OLD;
    crate::world::clock::set_time(world, MIDNIGHT);
    let patrol = ring(&mut a, 300);
    assert!(!patrol.is_empty(), "it comes");
    for mob in patrol {
        let way = a.feet(mob).distance(GROUND);
        assert!(way > 46.0, "{way} blocks away");
    }
}

/// `behavior.move_to_random_block`, `behavior.follow_target_captain`: the
/// captain walks off, and a follower goes after it and keeps near.
#[test]
fn a_captain_leads_its_followers_away() {
    // A vindicator is in no patrol any more, but still can be.
    for kind in [PILLAGER, "minecraft:vindicator"] {
        let mut a = field(64, GameMode::Creative, 3, |_| None);
        a.move_player(GROUND - DVec3::Z * 30.0);
        let captain = summon(&mut a, kind, CAPTAIN, GROUND, 0.0);
        let follower = summon(&mut a, kind, FOLLOWER, GROUND + DVec3::X * 18.0, 0.0);
        for mob in [captain, follower] {
            a.world().entity_mut(mob).insert(Persistent);
        }
        let brain = a.world().entity_mut(captain).take::<MobBrain>().unwrap();
        wait(&mut a, 900, "the follower comes", |a| {
            a.feet(follower).distance(GROUND) < 6.0
        });
        a.ticks(100);
        let way = a.feet(follower).distance(GROUND);
        assert!(way < 7.0, "it stays, {way} blocks away");

        a.world().entity_mut(captain).insert(brain);
        wait(&mut a, 2_400, "the captain walks off", |a| {
            a.feet(captain).distance(GROUND) > 14.0
        });
        // It keeps about the captain, but may walk well past it.
        wait(&mut a, 900, "the follower is with it", |a| {
            a.feet(captain).distance(a.feet(follower)) < 6.0
        });
    }
}

/// `behavior.hold_ground`: a calm member stands and faces a player 14 blocks
/// off. At 10 it can shoot again, and so can one 6 blocks from it that had not
/// noticed the player; one farther away than 8 has not heard.
#[test]
fn a_patrol_turns_on_a_player_who_comes_near() {
    let mut a = field(65, GameMode::Survival, 2, |_| None);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 14.0);
    let mut member = |z: f64| {
        let mob = summon(&mut a, PILLAGER, FOLLOWER, GROUND + DVec3::Z * z, 0.0);
        fire(&mut a, mob, CALM);
        without::<RandomStrollGoal>(&mut a, mob);
        mob
    };
    let [first, near, far] = [0.0, 6.0, 11.0].map(&mut member);
    for unaware in [near, far] {
        without::<NearestAttackableTargetGoal>(&mut a, unaware);
        without::<HoldGroundGoal>(&mut a, unaware);
    }
    let shoots = |a: &mut Arena, mob| a.world().get::<RangedAttackGoal>(mob).is_some();
    wait(&mut a, 60, "it notices the player", |a| {
        target(a, first) == Some(player)
    });
    let place = a.feet(first);
    a.ticks(60);
    assert!(a.feet(first).distance(place) < 0.1, "it holds its ground");
    assert!(
        ![first, near, far]
            .map(|mob| shoots(&mut a, mob))
            .contains(&true)
    );

    a.world().get_mut::<Position>(player).unwrap().0.x = place.x + 8.0;
    wait(&mut a, 20, "it attacks", |a| shoots(a, first));
    a.ticks(3);
    assert!(shoots(&mut a, near));
    assert_eq!(target(&mut a, near), Some(player));
    assert!(!shoots(&mut a, far));
    assert_eq!(target(&mut a, far), None);
}

fn recorded() -> serde_json::Value {
    serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-pillager.json")).unwrap()
}

/// `behavior.follow_target_captain`: a follower walks 47 blocks toward where its captain
/// stood, whatever the captain does meanwhile. The walks are those of BDS that led past
/// none of its captains.
#[test]
fn a_follower_walks_as_far_as_on_bds() {
    let recording = recorded();
    let walks: Vec<([f64; 2], [f64; 2], u64)> =
        serde_json::from_value(recording["walks"].clone()).unwrap();
    // One that took longer turned on its way, more gently than the recording shows.
    let walks: Vec<_> = walks.into_iter().filter(|walk| walk.2 <= 300).collect();
    assert!(walks.len() >= 4);
    for (captain_at, end, ticks) in walks {
        let captain_at = DVec3::new(captain_at[0], 0.0, captain_at[1]);
        let end = DVec3::new(end[0], 0.0, end[1]);
        // From near a captain the way is too short to be told from a turn beside it.
        if captain_at.length() < 6.0 {
            continue;
        }
        let mut a = field(66, GameMode::Creative, 5, |_| None);
        a.move_player(GROUND + DVec3::Z * 4.0);
        let captain = summon(&mut a, PILLAGER, CAPTAIN, GROUND + captain_at, 0.0);
        let follower = summon(&mut a, PILLAGER, FOLLOWER, GROUND, 0.0);
        for mob in [captain, follower] {
            a.world().entity_mut(mob).insert(Persistent);
        }
        without::<RandomStrollGoal>(&mut a, follower);
        a.world().entity_mut(captain).take::<MobBrain>().unwrap();
        wait(&mut a, 60, "it sets out", |a| {
            a.feet(follower).distance(GROUND) > 0.5
        });
        // Out of its way, but not out of its reach.
        let way = end.normalize();
        let aside = DVec3::new(-way.z, 0.0, way.x) * 24.0;
        a.world().get_mut::<Position>(captain).unwrap().0 = GROUND + aside;
        let (mut far, mut at, mut when) = (0.0, DVec3::ZERO, 0);
        for tick in 0..ticks + 60 {
            a.ticks(1);
            let feet = a.feet(follower) - GROUND;
            let along = feet.dot(way);
            if along > far {
                (far, at, when) = (along, feet, tick);
            }
        }
        let case = format!("BDS {end} in {ticks}, ours {at} in {when}");
        assert!((far - end.length()).abs() < 3.0, "{case}");
        assert!((at - end).with_y(0.0).length() < 5.0, "{case}");
        assert!(when.abs_diff(ticks) < 25, "{case}");
    }
}

/// `behavior.move_to_random_block`: nine of ten captains of BDS set out diagonally; one
/// went along an axis. How they go on is not that regular, and is not compared.
#[test]
fn captains_set_out_diagonally_as_on_bds() {
    let about = |way: [f64; 2]| {
        let (x, z) = (way[0].abs(), way[1].abs());
        x.min(z) > 0.8 * x.max(z) && x.max(z) > 6.0
    };
    let recording = recorded();
    let captains = recording["captains"].as_array().unwrap();
    assert_eq!(captains.len(), 10);
    let first = |captain: &serde_json::Value| serde_json::from_value(captain[0].clone()).unwrap();
    assert_eq!(captains.iter().filter(|way| about(first(way))).count(), 9);
    let mut ways = Vec::new();
    for seed in 0..10 {
        let mut a = field(70 + seed, GameMode::Creative, 3, |_| None);
        a.move_player(GROUND + DVec3::Z * 4.0);
        let captain = summon(&mut a, PILLAGER, CAPTAIN, GROUND, 0.0);
        a.world().entity_mut(captain).insert(Persistent);
        without::<RandomStrollGoal>(&mut a, captain);
        a.ticks(160);
        let way = a.feet(captain) - GROUND;
        ways.push([way.x, way.z]);
    }
    // A captain that heads straight for a place drawn evenly is about a diagonal once in
    // five times: seven of ten would come by that once in 1,000.
    assert!(
        ways.iter().filter(|way| about(**way)).count() >= 7,
        "{ways:?}"
    );
}

/// `behavior.hold_ground`, `on_hurt_by_player`: which members of a patrol take their
/// weapon up, and how near the villager was then, scene by scene: a target that crosses
/// 10 blocks, one that was nearer from the start, others of the patrol 3 to 9 blocks off,
/// and a player's blow.
#[test]
fn calm_members_take_up_their_weapon_when_they_do_on_bds() {
    const COMING: [f64; 6] = [14.0, 12.0, 10.2, 9.8, 9.0, 6.0];
    let recording = recorded();
    let mut compared = 0;
    for run in recording["holding"].as_array().unwrap() {
        for (scene, members) in run.as_object().unwrap() {
            let steps: &[f64] = match scene.as_str() {
                "alone"
                | "two"
                | "two, 7.9 apart"
                | "two, 8.1 apart"
                | "two, 9 apart"
                | "alone, free"
                | "a captain alone"
                | "a captain and a follower" => &COMING,
                "alone, near from the start" | "two, near from the start" => &[6.0; 3],
                "struck: by a player" => &[13.0; 3],
                // What else strikes one: the parity row of `on_hurt` tells.
                _ => continue,
            };
            let members = members.as_object().unwrap();
            // Without its first member a scene says nothing: the client was not told of it.
            let Some(first) = members.get("0.0") else {
                continue;
            };
            let mut a = field(67, GameMode::Creative, 3, |_| None);
            a.move_player(GROUND - DVec3::Z * 12.0);
            let villager = super::raiders::still(
                &mut a,
                "minecraft:villager_v2",
                GROUND + DVec3::X * steps[0],
            );
            let mobs: Vec<(Entity, DVec3, &serde_json::Value)> = members
                .iter()
                .map(|(aside, bds)| {
                    let at = GROUND + DVec3::Z * aside.parse::<f64>().unwrap();
                    let event = if scene.starts_with("a captain") && aside == "0.0" {
                        CAPTAIN
                    } else {
                        FOLLOWER
                    };
                    let mob = summon(&mut a, PILLAGER, event, at, 0.0);
                    fire(&mut a, mob, CALM);
                    (mob, at, bds)
                })
                .collect();
            let mut took: Vec<Option<String>> = vec![None; mobs.len()];
            for (step, far) in steps.iter().enumerate() {
                for tick in 0..80 {
                    a.world().get_mut::<Position>(villager).unwrap().0 = GROUND + DVec3::X * *far;
                    for (mob, at, _) in &mobs {
                        a.world().get_mut::<Position>(*mob).unwrap().0 = *at;
                    }
                    let struck = scene.starts_with("struck") && step == 1 && tick == 40;
                    if struck {
                        let player = a.player;
                        let blow = super::raiders::hit(
                            1.0,
                            unastar_data::actor_components::body::ActorDamageCause::EntityAttack,
                            Some(player),
                        );
                        let blow = combat::Hit {
                            by_player: true,
                            ..blow
                        };
                        combat::hurt_mob(a.world(), mobs[0].0, blow);
                    }
                    a.ticks(1);
                    for (index, (mob, ..)) in mobs.iter().enumerate() {
                        if took[index].is_none()
                            && a.world().get::<RangedAttackGoal>(*mob).is_some()
                        {
                            took[index] = Some(if scene.starts_with("struck") {
                                "struck".to_owned()
                            } else {
                                far.to_string()
                            });
                        }
                    }
                }
            }
            for ((_, at, bds), ours) in mobs.iter().zip(&took) {
                assert_eq!(ours.as_deref(), bds.as_str(), "{scene}, the one at {at}");
            }
            compared += usize::from(!first.is_null());
        }
    }
    assert!(compared >= 6, "{compared}");
}
