//! Turtle eggs and frog spawn (`server::game::eggs`) hatching and breaking in
//! a real world: random ticks through the rule table, steps and stomps through
//! whole server ticks.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use rand::SeedableRng;
use rand::rngs::StdRng;

use super::facets::{Arena, SURFACE, block};
use super::rabbit::field;
use crate::entity::components::{GameMode, OnGround, Position};
use crate::entity::mob::components::{Home, RandomStrollGoal, StompTurtleEggGoal};
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::registry::collision::block_collision_boxes;
use crate::server::game::blocks::set_block;
use crate::server::game::eggs::{land, random_tick_at};
use crate::world::chunk::blocks::AIR;
use crate::world::rules::GameRules;

const NEST: IVec3 = IVec3::new(0, 64, 0);
const NOON: i64 = 6_000;
const BEFORE_DAWN: i64 = 21_500;

/// A field of `ground` with a clutch of `eggs` on it at `time`.
pub(super) fn nest(ground: &str, eggs: &'static str, time: i64) -> Arena {
    let ground = block(ground);
    let mut a = field(1, GameMode::Creative, 1, move |pos| {
        (60..=63).contains(&pos.y).then_some(ground)
    });
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let world = a.world();
    crate::world::clock::set_time(world, time);
    let fresh = block("minecraft:turtle_egg");
    let entry = BlockRegistry::vanilla().get_by_runtime_id(fresh).unwrap();
    let clutch = entry
        .with_state_value(fresh, "turtle_egg_count", StateValue::Str(eggs))
        .unwrap();
    set_block(world, NEST, clutch, false);
    a.packets();
    a
}

/// The stage and the eggs of the clutch, `None` once it is gone.
pub(super) fn clutch(a: &mut Arena) -> Option<(&'static str, &'static str)> {
    let state = a.world().block_at(NEST).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    let text = |property| match entry.state_value(state, property) {
        Some(StateValue::Str(value)) => Some(value),
        _ => None,
    };
    Some((text("cracked_state")?, text("turtle_egg_count")?))
}

/// The feet of a mob standing on the clutch.
fn on_nest(a: &mut Arena) -> DVec3 {
    let mut boxes = Vec::new();
    block_collision_boxes(a.world().block_at(NEST).unwrap(), &mut boxes);
    DVec3::new(0.5, f64::from(NEST.y) + boxes[0].max.y, 0.5)
}

fn mobs(a: &mut Arena, name: &str) -> Vec<(Entity, DVec3)> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind, &Position)>()
        .iter(world)
        .filter(|(_, kind, _)| &*kind.0.identifier == name)
        .map(|(mob, _, position)| (mob, position.0))
        .collect()
}

fn sounds(a: &mut Arena) -> Vec<String> {
    a.packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .filter(|sound| sound.starts_with("block."))
        .collect()
}

/// Before dawn every random tick brings a clutch on sand a stage further, and
/// the third lets one baby turtle out per egg, whose home is there.
#[test]
fn a_clutch_on_sand_cracks_twice_and_hatches_before_dawn() {
    let mut a = nest("minecraft:sand", "three_egg", BEFORE_DAWN);
    let mut rng = StdRng::seed_from_u64(1);
    for stage in ["cracked", "max_cracked"] {
        random_tick_at(a.world(), NEST, &mut rng);
        assert_eq!(clutch(&mut a), Some((stage, "three_egg")));
    }
    assert!(mobs(&mut a, "minecraft:turtle").is_empty());
    random_tick_at(a.world(), NEST, &mut rng);
    assert_eq!(clutch(&mut a), None);
    let turtles = mobs(&mut a, "minecraft:turtle");
    assert_eq!(turtles.len(), 3);
    for (turtle, feet) in turtles {
        let world = a.world();
        assert!(world.get::<BabyAge>(turtle).is_some(), "a grown turtle");
        assert_eq!(world.get::<Home>(turtle).unwrap().0, feet);
        assert_eq!(feet.floor().as_ivec3(), NEST);
    }
    assert_eq!(
        sounds(&mut a),
        [
            "block.turtle_egg.crack",
            "block.turtle_egg.crack",
            "block.turtle_egg.hatch"
        ]
    );
}

/// By day a clutch rarely cracks, and off sand never.
#[test]
fn a_clutch_waits_for_the_night_and_for_sand() {
    let cracks = |ground: &str, time: i64, ticks: u32| {
        let mut a = nest(ground, "one_egg", time);
        let mut rng = StdRng::seed_from_u64(2);
        let fresh = a.world().block_at(NEST).unwrap();
        (0..ticks)
            .filter(|_| {
                random_tick_at(a.world(), NEST, &mut rng);
                let cracked = a.world().block_at(NEST) != Some(fresh);
                if cracked {
                    set_block(a.world(), NEST, fresh, false);
                }
                cracked
            })
            .count()
    };
    let by_day = cracks("minecraft:sand", NOON, 10_000);
    assert!((8..=36).contains(&by_day), "{by_day} of 10,000, not 20");
    assert_eq!(cracks("minecraft:stone", BEFORE_DAWN, 100), 0);
}

/// Frog spawn turns into two to five tadpoles in the water under it.
#[test]
fn frog_spawn_hatches_into_tadpoles() {
    for seed in 0..8 {
        let mut a = nest("minecraft:sand", "one_egg", NOON);
        let world = a.world();
        for x in -1..=1 {
            for z in -1..=1 {
                let pos = IVec3::new(x, 63, z);
                set_block(world, pos, block("minecraft:water"), false);
            }
        }
        set_block(world, NEST, block("minecraft:frog_spawn"), false);
        let mut rng = StdRng::seed_from_u64(seed);
        let ticks = (1..=200).find(|_| {
            random_tick_at(a.world(), NEST, &mut rng);
            a.world().block_at(NEST) == Some(*AIR)
        });
        assert!(ticks.is_some(), "it never hatched");
        let tadpoles = mobs(&mut a, "minecraft:tadpole");
        assert!((2..=5).contains(&tadpoles.len()), "{}", tadpoles.len());
        for (_, feet) in tadpoles {
            assert_eq!(feet.floor().as_ivec3(), IVec3::new(0, 63, 0));
        }
        assert!(sounds(&mut a).contains(&"block.frog_spawn.hatch".to_owned()));
    }
}

/// The eggs left after `actor` stood on them for `ticks` ticks.
fn stood_on(a: &mut Arena, actor: Entity, ticks: u32) -> Option<&'static str> {
    let feet = on_nest(a);
    for _ in 0..ticks {
        // Its fall stays: a body at rest in the air is not on the ground.
        a.world().get_mut::<Position>(actor).unwrap().0 = feet;
        a.ticks(1);
        clutch(a)?;
    }
    clutch(a).map(|(_, eggs)| eggs)
}

/// A cow standing on a clutch breaks one egg after the other; a turtle never
/// does, and no mob does with `mobGriefing` off.
#[test]
fn mobs_trample_eggs_but_turtles_do_not() {
    for (treader, griefing, survives) in [
        ("minecraft:cow", true, false),
        ("minecraft:cow", false, true),
        ("minecraft:turtle", true, true),
    ] {
        let mut a = nest("minecraft:sand", "four_egg", NOON);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let feet = on_nest(&mut a);
        let mob = a.adult(treader, feet);
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        let left = stood_on(&mut a, mob, 2_000);
        assert!(a.world().get::<OnGround>(mob).unwrap().0, "{treader}");
        let expected = survives.then_some("four_egg");
        assert_eq!(left, expected, "{treader}, griefing {griefing}");
    }
}

/// Landing on a clutch breaks an egg one time in three, a zombie's landing
/// never.
#[test]
fn landing_on_eggs_may_break_one() {
    for (faller, breaks) in [("minecraft:cow", true), ("minecraft:zombie", false)] {
        let mut a = nest("minecraft:sand", "four_egg", NOON);
        let feet = on_nest(&mut a);
        let mob = a.adult(faller, feet);
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        for _ in 0..60 {
            land(a.world(), mob, feet);
        }
        assert_eq!(clutch(&mut a).is_none(), breaks, "{faller}");
        assert!(a.world().get_entity(mob).is_ok());
    }
}

/// A player that lands on eggs may break one, in creative too; a spectator does not.
#[test]
fn a_player_landing_on_eggs_may_break_one() {
    use crate::entity::player_life::environment::PlayerFall;
    for (mode, breaks) in [
        (GameMode::Survival, true),
        (GameMode::Creative, true),
        (GameMode::Spectator, false),
    ] {
        let mut a = nest("minecraft:sand", "four_egg", NOON);
        let feet = on_nest(&mut a);
        let player = a.player;
        a.world()
            .entity_mut(player)
            .insert((mode, PlayerFall::default()));
        let broken = (0..60).any(|_| {
            // Back again: trodden ones may have gone from under it.
            a.move_player(feet);
            a.world().get_mut::<PlayerFall>(player).unwrap().landing = Some(1.0);
            a.ticks(1);
            clutch(&mut a).is_none()
        });
        assert_eq!(broken, breaks, "{mode:?}");
    }
}

/// `stomp_turtle_egg`: every zombie that has the goal walks to a clutch and
/// stomps it; not with `mobGriefing` off, and not without the goal.
#[test]
fn zombies_seek_and_stomp_a_clutch() {
    for (stomper, griefing, seeks) in [
        ("minecraft:zombie", true, true),
        ("minecraft:husk", true, true),
        ("minecraft:drowned", true, true),
        ("minecraft:zombie_pigman", true, true),
        ("minecraft:zombie_villager_v2", true, true),
        ("minecraft:zombie", false, true),
        ("minecraft:zombie", true, false),
    ] {
        // Midnight: by day it would burn.
        let mut a = nest("minecraft:sand", "four_egg", 18_000);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let zombie = a.adult(stomper, DVec3::new(6.5, SURFACE, 0.5));
        a.world().entity_mut(zombie).remove::<RandomStrollGoal>();
        if !seeks {
            a.world().entity_mut(zombie).remove::<StompTurtleEggGoal>();
        }
        let stomped = griefing && seeks;
        let ticks = if stomped { 1_500 } else { 400 };
        let gone = (0..ticks).any(|_| {
            a.ticks(1);
            clutch(&mut a).is_none()
        });
        assert_eq!(gone, stomped, "{stomper}: {griefing}, {seeks}");
        if stomped {
            let heard = sounds(&mut a);
            assert!(heard.contains(&"block.turtle_egg.attack".to_owned()));
            assert_eq!(heard.last().unwrap(), "block.turtle_egg.break");
        }
    }
}
