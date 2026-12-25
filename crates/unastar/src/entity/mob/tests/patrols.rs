//! Pillager patrols: when and where the pack's spawn rule sends one, who is in
//! it, how it moves and how its members turn on a target together. How a
//! pillager fights is in [`illagers`](super::illagers).

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;

use super::drowned::summon;
use super::facets::{Arena, SURFACE};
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
        a.ticks(40);
        let apart = a.feet(captain).distance(a.feet(follower));
        assert!(apart < 14.0, "{apart} blocks apart");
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
