//! Behaviour many actors share, run for every one that has the component:
//! the baby a spawn egg makes, pistons against projectiles and orbs, mobs that
//! stay, and what a few mobs left open in the other tables.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::facets::{Arena, SURFACE, block, floor};
use super::pets::wait;
use super::rabbit::{adult_with_variant, field, others};
use super::riding::{assert_seated, spawn};
use super::spawnable_facets::{assert_moves, piston_moves, power_piston};
use crate::entity::components::{GameMode, Health, Position, Velocity};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::panda::RandomSittingGoal;
use crate::entity::mob::components::{
    DespawnConfig, HurtByTargetGoal, LookAroundAndSitGoal, OffspringConfig, Pushable,
    RandomLookAroundGoal, RandomStrollGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::life::despawn::Inactivity;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::*;
use crate::entity::projectile::Stuck;
use crate::entity::riding::{Boarding, mount};
use crate::entity::xp_orb::{XP_ORB_BODY, spawn_orb};
use crate::world::rules::Difficulty;

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// `spawn_egg_interaction` and `offspring`: the egg of every mob with both
/// makes, used on a grown one, the baby its definition pairs it with its own
/// kind for: a tadpole for the frog, its own kind for the others, and another
/// mob once the pair names that one.
#[test]
fn a_spawn_egg_makes_the_baby_of_the_mobs_offspring_pair() {
    let identifiers: Vec<String> = {
        let mut a = floor(600, Difficulty::Easy, GameMode::Survival);
        let registry = a.world().resource::<MobRegistry>();
        registry.identifiers().map(str::to_owned).collect()
    };
    let mut tried = Vec::new();
    for identifier in identifiers {
        // The villagers trade with whoever uses something on them.
        let Some(definition) = unastar_data::actor_definitions::get(&identifier)
            .filter(|_| !identifier.contains("villager"))
        else {
            continue;
        };
        let components = &definition.components;
        let Some(baby) = components
            .get("minecraft:offspring")
            .filter(|_| components.contains_key("minecraft:spawn_egg_interaction"))
            .and_then(|offspring| offspring["offspring_pairs"][&identifier].as_str())
        else {
            continue;
        };
        let other = if identifier == "minecraft:cow" {
            "minecraft:pig"
        } else {
            "minecraft:cow"
        };
        for (swapped, baby) in [(false, baby), (true, other)] {
            let mut a = floor(600, Difficulty::Easy, GameMode::Survival);
            let grown = a.adult(&identifier, GROUND);
            if swapped {
                let mut offspring = a.world().get_mut::<OffspringConfig>(grown).unwrap();
                offspring.pairs = vec![(identifier.as_str().into(), baby.into())].into();
            }
            a.move_player(GROUND + DVec3::X * 2.0);
            a.hold(&format!("{identifier}_spawn_egg"), 1);
            a.interact(grown);
            let born: Vec<String> = others(&mut a, &[grown])
                .into_iter()
                .map(|mob| {
                    let kind = a.world().get::<MobKind>(mob).unwrap();
                    kind.0.identifier.to_string()
                })
                .collect();
            assert_eq!(born, [baby], "{identifier}, swapped: {swapped}");
        }
        tried.push(identifier);
    }
    for expected in [
        "minecraft:bee",
        "minecraft:dolphin",
        "minecraft:frog",
        "minecraft:glow_squid",
        "minecraft:happy_ghast",
        "minecraft:mule",
        "minecraft:skeleton_horse",
        "minecraft:sniffer",
        "minecraft:squid",
        "minecraft:turtle",
        "minecraft:zombie_horse",
    ] {
        assert!(tried.iter().any(|name| name == expected), "{expected}");
    }
}

/// `pushable_by_block`: a piston pushes a projectile that rests in front of it
/// ahead of its head, as it pushes a mob. It hangs on nothing then: an arrow
/// or a trident falls and sticks in the floor.
#[test]
fn a_piston_pushes_resting_projectiles() {
    for identifier in [
        "minecraft:arrow",
        "minecraft:breeze_wind_charge_projectile",
        "minecraft:dragon_fireball",
        "minecraft:egg",
        "minecraft:ender_pearl",
        "minecraft:fireball",
        "minecraft:fishing_hook",
        "minecraft:lingering_potion",
        "minecraft:llama_spit",
        "minecraft:small_fireball",
        "minecraft:snowball",
        "minecraft:splash_potion",
        "minecraft:thrown_trident",
        "minecraft:wind_charge_projectile",
        "minecraft:wither_skull",
        "minecraft:wither_skull_dangerous",
        "minecraft:xp_bottle",
    ] {
        let mut a = floor(601, Difficulty::Normal, GameMode::Creative);
        let feet = DVec3::new(8.5, SURFACE + 0.25, 0.5);
        let world = a.world();
        let actor = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Spawned)
            .unwrap_or_else(|error| panic!("{identifier}: {error}"));
        world.entity_mut(actor).insert(Stuck { since: 0 });
        assert!(
            world.get::<Pushable>(actor).is_some_and(|p| p.by_block),
            "{identifier} has the component"
        );
        let half = f64::from(world.get::<RawCollisionBox>(actor).unwrap().width) / 2.0;
        let start = 2.05 + half;
        world.get_mut::<Position>(actor).unwrap().0.x = start;
        power_piston(&mut a, "minecraft:piston");
        // Once pushed out it flies on, and most break on the floor.
        let mut ours = vec![start];
        for _ in 0..12 {
            a.ticks(1);
            let x = a.feet(actor).x;
            if (x - ours.last().unwrap()).abs() > 1e-9 {
                ours.push(x);
            }
            if ours.len() == 3 {
                break;
            }
        }
        assert_moves(identifier, &ours, &[start, 2.5 + half, 3.0 + half], 1e-6);
        if ["minecraft:arrow", "minecraft:thrown_trident"].contains(&identifier) {
            a.ticks(40);
            let feet = a.feet(actor);
            assert!((feet.y - SURFACE).abs() < 1e-3, "{identifier} at {feet}");
            assert!(a.world().get::<Stuck>(actor).is_some(), "{identifier}");
        }
    }
}

fn resting_orb(a: &mut Arena, feet: DVec3) -> Entity {
    let world = a.world();
    let orb = spawn_orb(world, feet, 1);
    world.get_mut::<Velocity>(orb).unwrap().0 = DVec3::ZERO;
    orb
}

/// `pushable` (`is_pushable_by_piston`) of the experience orb.
#[test]
fn a_piston_pushes_an_experience_orb() {
    let mut a = floor(602, Difficulty::Normal, GameMode::Creative);
    let half = XP_ORB_BODY.width / 2.0;
    let start = 2.05 + half;
    let orb = resting_orb(&mut a, DVec3::new(start, SURFACE, 0.5));
    let ours = piston_moves(&mut a, "minecraft:piston", orb);
    assert_moves("orb", &ours, &[start, 2.5 + half, 3.0 + half], 1e-6);
}

/// `type_family` of the experience orb.
#[test]
fn an_experience_orb_is_inanimate() {
    let mut a = floor(603, Difficulty::Normal, GameMode::Creative);
    let orb = resting_orb(&mut a, GROUND);
    assert!(is_family(a.world(), orb, "inanimate"));
    assert!(!is_family(a.world(), orb, "mob"));
}

/// `jump.static`: a skeleton horse, which no food tempts, strolls up onto ground
/// a block higher.
#[test]
fn a_skeleton_horse_jumps_up_a_block() {
    let stone = block("minecraft:stone");
    let mut a = field(607, GameMode::Creative, 2, move |pos| {
        (pos.y == 64 && pos.x >= 3).then_some(stone)
    });
    a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
    let horse = a.adult("minecraft:skeleton_horse", GROUND);
    let climbed = (0..8000).any(|_| {
        a.ticks(1);
        a.feet(horse).y == SURFACE + 1.0
    });
    assert!(climbed, "it is at {}", a.feet(horse));
}

/// `persistent`: a copper golem and an ender dragon stay however far the players
/// are, even with a zombie's `despawn` rules (they have none of their own);
/// without the component those take them.
#[test]
fn persistent_mobs_never_despawn() {
    for identifier in ["minecraft:copper_golem", "minecraft:ender_dragon"] {
        let mut a = field(604, GameMode::Creative, 1, |_| None);
        let kept = a.adult(identifier, GROUND);
        let zombie = a.adult("minecraft:zombie", GROUND + DVec3::Z * 4.0);
        let mortal = a.adult(identifier, GROUND - DVec3::Z * 4.0);
        let world = a.world();
        let rules = world.get::<DespawnConfig>(zombie).unwrap().clone();
        let inactivity = Inactivity::starting_now(world);
        for mob in [kept, mortal] {
            world.entity_mut(mob).insert((rules.clone(), inactivity));
        }
        world.entity_mut(mortal).remove::<Persistent>();
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(2);
        assert!(a.world().get_entity(zombie).is_err(), "a zombie goes");
        assert!(a.world().get_entity(mortal).is_err(), "so does this one");
        assert!(a.world().get_entity(kept).is_ok(), "{identifier}");
    }
}

/// `behavior.avoid_mob_type`: each illager backs off from a creaking.
#[test]
fn illagers_run_from_a_creaking() {
    for identifier in [
        "minecraft:pillager",
        "minecraft:vindicator",
        "minecraft:evocation_illager",
    ] {
        let mut a = field(605, GameMode::Creative, 2, |_| None);
        a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
        let creaking = a.adult("minecraft:creaking", GROUND);
        a.world().entity_mut(creaking).remove::<MobBrain>();
        let illager = a.adult(identifier, GROUND + DVec3::X * 4.0);
        a.world()
            .entity_mut(illager)
            .remove::<(RandomStrollGoal, HurtByTargetGoal)>();
        wait(&mut a, 400, identifier, |a| {
            a.feet(illager).distance(GROUND) > 8.0
        });
    }
}

/// `rideable` and `behavior.mount_pathing`: a baby zombie rides a panda, which
/// takes it to the player it is after.
#[test]
fn a_panda_takes_a_baby_zombie_to_its_target() {
    let mut a = field(606, GameMode::Survival, 1, |_| None);
    let start = DVec3::new(1.5, SURFACE, 12.5);
    // One without a personality.
    let panda = adult_with_variant(&mut a, "minecraft:panda", start, 0);
    a.world().entity_mut(panda).remove::<(
        HurtByTargetGoal,
        LookAroundAndSitGoal,
        RandomLookAroundGoal,
        RandomSittingGoal,
        RandomStrollGoal,
    )>();
    let baby = spawn(&mut a, "minecraft:zombie<minecraft:as_baby>", start);
    mount(a.world(), baby, panda, Boarding::Placed).unwrap();
    let player = a.player;
    let mut nearest = f64::MAX;
    for _ in 0..600 {
        a.ticks(1);
        // The player only has to live through the bites.
        if let Some(mut health) = a.world().get_mut::<Health>(player) {
            health.current = health.max;
        }
        assert_seated(&mut a, baby, panda);
        nearest = nearest.min(a.feet(panda).distance(DVec3::new(12.5, SURFACE, 12.5)));
        if nearest < 2.0 {
            return;
        }
    }
    panic!("the panda came within {nearest}");
}
