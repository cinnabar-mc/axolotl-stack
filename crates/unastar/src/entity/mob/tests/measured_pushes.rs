//! Every actor pushed, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/pushed.json`, made by
//! `tools/bds-sweep/backlog_tables.py pushed`): by a piston's head and by slime,
//! by a cow that stands half in it, into the seat of a boat or a minecart, onto
//! another vehicle, and by a crowd.
//!
//! As in [`super::measured_census`] each test walks the whole table and collects
//! what differs; a difference that is known and not mended stands in [`OPEN`].

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use serde_json::Value;

use super::facets::{Arena, SURFACE, arena, block, floor};
use crate::entity::components::{GameMode, Health, Position, Projectile, Velocity};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{
    SpawnEntityConfig, SpawnEntityTimers, TeleportConfig, TrailConfig,
};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::projectile::Stuck;
use crate::entity::riding::mount_of;
use crate::entity::spawn_item_drop;
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::spawn_orb;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

/// `<actor>: <what>` of every difference that waits for its lane; each is told
/// in `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // Flyers and squids, which push off the air and the water, vehicles, and a trader's llamas.
    "allay: flung",
    "bat: flung",
    "bee: flung",
    "boat: flung",
    "chest_boat: flung",
    "ender_crystal: flung",
    "ghast: flung",
    "happy_ghast: flung",
    "parrot: flung",
    "shulker: flung",
    "tnt: flung",
    "wandering_trader: flung",
    // The head's edge just touches them: BDS leaves those that are 0.4 wide, and slides
    // an allay along.
    "allay: moved at its edge",
    "endermite: moved at its edge",
    "silverfish: moved at its edge",
    "snow_golem: moved at its edge",
    "happy_ghast: moved straight on",
    // BDS pushes these pairs once a tick when 0.2 blocks or less are left between them,
    // and the others twice, as long as before. Not by their width; why is not known.
    "axolotl: shoved",
    "breeze: shoved",
    "cat: shoved",
    "cave_spider: shoved",
    "chicken: shoved",
    "cod: shoved",
    "drowned: shoved",
    "enderman: shoved",
    "fox: shoved",
    "frog: shoved",
    "horse: shoved",
    "husk: shoved",
    "panda: shoved",
    "polar_bear: shoved",
    "rabbit: shoved",
    "skeleton: shoved",
    "spider: shoved",
    "stray: shoved",
    "turtle: shoved",
    "wolf: shoved",
    "zombie: shoved",
    "allay: shoved",
    "bee: shoved",
    "squid: shoved",
    "glow_squid: shoved",
    "wandering_trader: shoved",
    "chest_minecart: shoved",
    "hopper_minecart: shoved",
    "command_block_minecart: shoved",
    "tnt_minecart: shoved",
];

/// As [`OPEN`], of those that may agree: how these stand when the cow comes is
/// chance on BDS (one that hops, floats or burns down).
const MAY_DIFFER: &[&str] = &[
    "guardian: shoved",
    "phantom: shoved",
    "elder_guardian: shoved",
    "blaze: shoved",
    "vex: shoved",
    "ender_crystal: shoved",
    "ghast: shoved",
    "happy_ghast: shoved",
    "parrot: shoved",
];

const THROWN: [&str; 17] = [
    "arrow",
    "breeze_wind_charge_projectile",
    "dragon_fireball",
    "egg",
    "ender_pearl",
    "fireball",
    "fireworks_rocket",
    "lingering_potion",
    "llama_spit",
    "small_fireball",
    "snowball",
    "splash_potion",
    "thrown_trident",
    "wind_charge_projectile",
    "wither_skull",
    "wither_skull_dangerous",
    "xp_bottle",
];

/// Not made by a definition: tested where they are
/// (`pistons_entities.json`, `shared_facets::a_piston_pushes_an_experience_orb`).
const NO_MOBS: [&str; 2] = ["item", "xp_orb"];

#[derive(Deserialize)]
struct Pushed {
    pistons: BTreeMap<String, BTreeMap<String, Value>>,
    shoves: BTreeMap<String, BTreeMap<String, Value>>,
    seats: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    rests: BTreeMap<String, BTreeMap<String, Value>>,
    crowds: BTreeMap<String, BTreeMap<String, Crowd>>,
    /// Plate: `[tick, power]` of its changes as text: who does so.
    plates: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

#[derive(Deserialize)]
struct Crowd {
    left: usize,
    hurt: usize,
}

fn pushed() -> Pushed {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/pushed.json"
    )))
    .expect("the table reads")
}

/// The differences of one test against the part of [`OPEN`] about `what`. A
/// line of [`OPEN`] stands for every difference that starts with it.
fn settle(found: Vec<String>, what: &str) {
    let known: Vec<&str> = OPEN
        .iter()
        .copied()
        .filter(|line| line.contains(what))
        .collect();
    let new: Vec<_> = found
        .iter()
        .filter(|line| {
            let mut listed = known.iter().chain(MAY_DIFFER);
            !listed.any(|open| line.starts_with(open))
        })
        .collect();
    let mended: BTreeSet<_> = known
        .iter()
        .filter(|open| !found.iter().any(|line| line.starts_with(**open)))
        .collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
    assert!(
        mended.is_empty(),
        "no longer differ, take them out: {mended:#?}"
    );
}

/// A grown `kind` that only moves when something moves it.
fn still(a: &mut Arena, kind: &str, feet: DVec3) -> Option<Entity> {
    let identifier = format!("minecraft:{kind}");
    let known = {
        let world = a.world();
        let one = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Spawned).ok()?;
        apply_pending_definitions(world);
        let thrown = world.get::<Projectile>(one).is_some();
        if !thrown {
            world.despawn(one);
        }
        thrown.then_some(one)
    };
    if let Some(thrown) = known {
        let world = a.world();
        world.entity_mut(thrown).insert(Stuck { since: 0 });
        world.get_mut::<Velocity>(thrown)?.0 = DVec3::ZERO;
        return Some(thrown);
    }
    // A shell or a crystal has no baby to be told from.
    let one = a.like_bds(&identifier, feet);
    a.world().entity_mut(one).remove::<(
        MobBrain,
        TeleportConfig,
        TrailConfig,
        SpawnEntityConfig,
        SpawnEntityTimers,
    )>();
    Some(one)
}

fn numbers(value: Option<&Value>) -> Vec<f64> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map_while(Value::as_f64)
        .collect()
}

/// A piston at `at` whose head comes out to `facing_direction`'s side, and the
/// power that lets it.
fn piston(a: &mut Arena, at: IVec3, facing: i32, power: IVec3) {
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:piston")
        .unwrap();
    let state = entry
        .with_state_value(
            entry.default_state_id,
            "facing_direction",
            StateValue::Int(facing),
        )
        .unwrap();
    set_block(a.world(), at, state, false);
    a.ticks(4);
    set_block(a.world(), power, block("minecraft:redstone_block"), false);
}

/// Where `actor` is on one axis each time it has moved.
fn moves(a: &mut Arena, actor: Entity, axis: usize, most: usize) -> Vec<f64> {
    let mut places = vec![a.feet(actor)[axis]];
    for _ in 0..16 {
        a.ticks(1);
        let Some(at) = a.world().get::<Position>(actor).map(|at| at.0[axis]) else {
            break;
        };
        if (at - places.last().unwrap()).abs() > 1e-6 {
            places.push(at);
        }
        if places.len() > most {
            break;
        }
    }
    places
}

fn same(ours: &[f64], bds: &[f64], near: f64) -> bool {
    ours.len() >= bds.len()
        && ours
            .iter()
            .zip(bds)
            .all(|(ours, bds)| (ours - bds).abs() < near)
}

/// `pushable_by_block`: how a piston moves every actor in front of its head,
/// beside its middle, on top of it, and with slime on the head.
#[test]
fn a_piston_moves_every_actor_as_on_bds() {
    // The table's head comes out over x 0, ours over x 2.
    const EAST: f64 = 2.0;
    let mut found = Vec::new();
    for (kind, ways) in pushed().pistons {
        if NO_MOBS.contains(&kind.as_str()) {
            continue;
        }
        for (way, axis) in [("straight on", 0), ("at its edge", 0), ("from below", 1)] {
            let bds = numbers(ways.get(way));
            // What is thrown falls on BDS while the piston lifts it, ours sticks.
            if way == "from below" && THROWN.contains(&kind.as_str()) {
                continue;
            }
            // Broken by it, or gone its own way between the two ticks.
            let [start, half, full] = bds[..] else {
                continue;
            };
            let mut a = floor(401, Difficulty::Normal, GameMode::Creative);
            let (base, feet) = match way {
                "from below" => (SURFACE, DVec3::new(EAST + 0.5, SURFACE + start, 0.5)),
                "at its edge" => (EAST, DVec3::new(EAST + start, SURFACE, 1.2)),
                _ => (EAST, DVec3::new(EAST + start, SURFACE, 0.5)),
            };
            let Some(actor) = still(&mut a, &kind, feet) else {
                found.push(format!("{kind}: moved {way}: ours cannot be made"));
                break;
            };
            let thrown = a.world().get::<Projectile>(actor).is_some();
            if way == "from below" {
                piston(&mut a, IVec3::new(2, 64, 0), 1, IVec3::new(1, 64, 0));
            } else {
                piston(&mut a, IVec3::new(1, 64, 0), 4, IVec3::new(0, 64, 0));
            }
            let world = a.world();
            let Some(mut at) = world.get_mut::<Position>(actor) else {
                // What is thrown may break before the piston comes: not compared then.
                if !thrown {
                    found.push(format!("{kind}: moved {way}: gone before the piston came"));
                }
                continue;
            };
            at.0 = feet;
            world.get_mut::<Velocity>(actor).unwrap().0 = DVec3::ZERO;
            let ours: Vec<f64> = moves(&mut a, actor, axis, 2)
                .into_iter()
                .map(|at| at - base)
                .collect();
            let mut expected = vec![start];
            for at in [half, full] {
                if (at - expected.last().unwrap()).abs() > 2e-3 {
                    expected.push(at);
                }
            }
            // A flyer or a ghast adds a little of its own.
            if !same(&ours, &expected, 3e-2) || (expected.len() == 1 && ours.len() > 1) {
                found.push(format!(
                    "{kind}: moved {way} through {ours:?}, BDS {expected:?}"
                ));
            }
        }
    }
    settle(found, "moved");
}

/// A slime block that lands in an actor flings it: BDS moves it out and lets it
/// go at a speed of 1, a boat and a cart by what is left of that after their own
/// friction, a crystal not at all.
#[test]
fn slime_flings_every_actor_as_on_bds() {
    let mut found = Vec::new();
    for (kind, ways) in pushed().pistons {
        if NO_MOBS.contains(&kind.as_str()) {
            continue;
        }
        // Still in the first tick, then where it is after the push and its own
        // first step, and the steps after.
        let bds = numbers(ways.get("by slime"));
        let [start, first, second, third, ..] = bds[..] else {
            continue;
        };
        let mut a = floor(402, Difficulty::Normal, GameMode::Creative);
        let feet = DVec3::new(2.0 + start, SURFACE, 0.5);
        let Some(actor) = still(&mut a, &kind, feet) else {
            continue;
        };
        // One in the air falls or drives on, and one that sticks is not flung.
        if a.world().get::<Projectile>(actor).is_some() {
            continue;
        }
        a.set_block(IVec3::new(1, 63, 0), "minecraft:air");
        set_block(
            a.world(),
            IVec3::new(1, 64, 0),
            block("minecraft:slime"),
            false,
        );
        piston(&mut a, IVec3::new(0, 64, 0), 4, IVec3::new(-1, 64, 0));
        let world = a.world();
        world.get_mut::<Position>(actor).unwrap().0 = feet;
        world.get_mut::<Velocity>(actor).unwrap().0 = DVec3::ZERO;
        // Ours pushes at the end of a tick and moves at the start of the next.
        let ours: Vec<f64> = moves(&mut a, actor, 0, 4)
            .into_iter()
            .map(|at| at - 2.0)
            .collect();
        let after = &ours[2.min(ours.len())..];
        let mut expected = vec![first];
        for at in [second, third] {
            if (at - expected.last().unwrap()).abs() > 2e-3 {
                expected.push(at);
            }
        }
        // A crystal's push is its last move.
        let after = if expected.len() == 1 && ours.len() == 2 {
            &ours[1..]
        } else {
            after
        };
        if !same(after, &expected, 3e-3) {
            found.push(format!("{kind}: flung through {ours:?}, BDS {expected:?}"));
        }
    }
    settle(found, "flung");
}

/// `pushable_by_entity`: a cow half in every actor, tick by tick, for both.
#[test]
fn a_cow_and_every_actor_push_each_other_as_on_bds() {
    let mut found = Vec::new();
    for (kind, bds) in pushed().shoves {
        // Thrown things are not mobs: `shooters::nobody_pushes_a_projectile`.
        // A boat, a cart and a shulker do more than push: they seat the cow or
        // are solid.
        if NO_MOBS.contains(&kind.as_str())
            || ["boat", "chest_boat", "minecart", "shulker"].contains(&kind.as_str())
        {
            continue;
        }
        let mut a = floor(403, Difficulty::Normal, GameMode::Creative);
        let at = |x: f64| DVec3::new(8.0 + x, SURFACE, 8.5);
        let Some(one) = still(&mut a, &kind, at(0.5)) else {
            continue;
        };
        if a.world().get::<Projectile>(one).is_some() {
            continue;
        }
        let cow = still(&mut a, "cow", at(4.0)).expect("a cow");
        // Both had stood there for a while: one that has just come slides as in
        // the air for a tick.
        a.ticks(3);
        for (x, actor) in [(0.5, one), (0.0, cow)] {
            let world = a.world();
            let Some(mut place) = world.get_mut::<Position>(actor) else {
                continue;
            };
            place.0 = at(x);
            // It stands: gravity presses it down, or it would be in the air for a tick.
            world.get_mut::<Velocity>(actor).unwrap().0 = DVec3::Y * -0.0784;
        }
        if a.world().get::<Position>(one).is_none() {
            found.push(format!("{kind}: shoved: gone before the cow came"));
            continue;
        }
        let (theirs, cows) = (numbers(bds.get("it")), numbers(bds.get("cow")));
        for tick in 1..theirs.len().max(cows.len()) {
            a.ticks(1);
            let ours = [one, cow].map(|actor| a.feet(actor).x - 8.0);
            let off = [(ours[0], theirs.get(tick)), (ours[1], cows.get(tick))]
                .iter()
                .any(|(ours, bds)| bds.is_some_and(|bds| (ours - bds).abs() > 2.5e-3));
            if off {
                found.push(format!(
                    "{kind}: shoved to {ours:.3?} in tick {tick}, BDS {:?} and {:?}",
                    theirs.get(tick),
                    cows.get(tick)
                ));
                break;
            }
        }
    }
    settle(found, "shoved");
}

/// `rideable.pull_in_entities`: whom an empty minecart and an empty boat take
/// in, and whom they leave.
#[test]
fn vehicles_seat_whom_they_seat_on_bds() {
    let mut found = Vec::new();
    for (vehicle, table) in pushed().seats {
        for (what, kinds) in table {
            for kind in kinds {
                let mut a = floor(404, Difficulty::Normal, GameMode::Creative);
                let feet = DVec3::new(8.5, SURFACE, 8.5);
                let cart = a.like_bds(&format!("minecraft:{vehicle}"), feet);
                let identifier = format!("minecraft:{kind}");
                let world = a.world();
                let Ok(one) = spawn_mob(
                    world,
                    &identifier,
                    feet + DVec3::X * 0.6,
                    0.0,
                    SpawnCause::Spawned,
                ) else {
                    continue;
                };
                apply_pending_definitions(world);
                world
                    .entity_mut(one)
                    .remove::<(SpawnEntityConfig, SpawnEntityTimers)>();
                // A tadpole hops over the cart first, for a dozen ticks.
                let rides = (0..40).any(|_| {
                    a.ticks(1);
                    mount_of(a.world(), one) == Some(cart)
                });
                if rides != (what == "takes") {
                    found.push(format!("{kind}: seated in a {vehicle}: {rides}"));
                }
            }
        }
    }
    settle(found, "seated");
}

/// `is_stackable`: how high each vehicle dropped on another comes to lie, and
/// that nothing else holds one up.
#[test]
fn vehicles_rest_on_what_they_rest_on_on_bds() {
    let vehicles = ["boat", "chest_boat", "minecart", "chest_minecart"];
    let mut found = Vec::new();
    for (below, table) in pushed().rests {
        for (above, bds) in table {
            let Some(bds) = bds.as_f64() else { continue };
            if !vehicles.contains(&above.as_str()) {
                continue;
            }
            let mut a = floor(405, Difficulty::Normal, GameMode::Creative);
            let feet = DVec3::new(8.5, SURFACE, 8.5);
            let up = if below == "happy_ghast" { 4.6 } else { 2.2 };
            if still(&mut a, &below, feet).is_none() {
                continue;
            }
            let upper = still(&mut a, &above, feet + DVec3::Y * up).expect("a vehicle");
            a.ticks(68);
            let ours = a.feet(upper).y - SURFACE;
            if (ours - bds).abs() > 6e-3 {
                found.push(format!(
                    "{above}: rests on a {below} at {ours:.3}, BDS {bds}"
                ));
            }
        }
    }
    settle(found, "rests");
}

/// No crowd hurts anybody: fifty in one block lose nothing in a minute, where
/// Java Edition's rule would have killed them. Ours is asked for 200 ticks.
#[test]
fn a_crowd_in_one_block_hurts_nobody() {
    let glass = block("minecraft:glass");
    for (kind, counts) in pushed().crowds {
        if NO_MOBS.contains(&kind.as_str()) || kind == "minecart" {
            continue;
        }
        let (count, bds) = counts
            .iter()
            .map(|(count, crowd)| (count.parse::<usize>().expect("a count"), crowd))
            .max_by_key(|(count, _)| *count)
            .expect("a crowd");
        assert_eq!((bds.left, bds.hurt), (count, 0), "{kind} on BDS");
        let mut a = arena(406, Difficulty::Normal, GameMode::Creative, |pos| {
            let ring = (pos.x - 8).abs().max((pos.z - 8).abs()) == 1;
            (ring && (64..68).contains(&pos.y)).then_some(glass)
        });
        let crowd: Vec<Entity> = (0..count)
            .map(|_| a.like_bds(&format!("minecraft:{kind}"), DVec3::new(8.5, SURFACE, 8.5)))
            .collect();
        a.ticks(200);
        for mob in crowd {
            let health = a.world().get::<Health>(mob).expect("alive");
            assert!(health.current >= health.max, "{kind}: {}", health.current);
        }
    }
}

/// Each kind of plate and string under every actor BDS put on it that stayed for
/// the 36 ticks, or that did not press it at all.
#[test]
fn plates_feel_whom_they_feel_on_bds() {
    let spot = IVec3::new(8, 64, 8);
    let mut found = Vec::new();
    for (plate, table) in pushed().plates {
        if plate.ends_with("_button") {
            continue;
        }
        for (power, kinds) in table {
            let presses = match power.as_str() {
                "[[5,1],[45,0]]" => true,
                "[]" => false,
                _ => continue,
            };
            for kind in kinds {
                // What flew off in both runs was never on it.
                if !presses
                    && [
                        "cod",
                        "salmon",
                        "pufferfish",
                        "tropicalfish",
                        "dolphin",
                        "guardian",
                        "elder_guardian",
                        "ghast",
                        "happy_ghast",
                        "ravager",
                        "egg",
                        "snowball",
                        "splash_potion",
                        "xp_bottle",
                        "fireworks_rocket",
                        "wind_charge_projectile",
                    ]
                    .contains(&kind.as_str())
                {
                    continue;
                }
                let mut a = floor(407, Difficulty::Normal, GameMode::Creative);
                let feet = DVec3::new(8.5, SURFACE + 0.1, 8.5);
                set_block(a.world(), spot, block(&format!("minecraft:{plate}")), false);
                let world = a.world();
                match kind.as_str() {
                    "xp_orb" => {
                        let orb = spawn_orb(world, feet, 1);
                        world.get_mut::<Velocity>(orb).unwrap().0 = DVec3::ZERO;
                    }
                    "item" => {
                        let stack = world_stack(world, "minecraft:cobblestone", 1).unwrap();
                        let item = spawn_item_drop(world, feet, stack, None).unwrap();
                        world.get_mut::<Velocity>(item).unwrap().0 = DVec3::ZERO;
                    }
                    _ => {
                        if still(&mut a, &kind, feet).is_none() {
                            continue;
                        }
                    }
                }
                let idle = block(&format!("minecraft:{plate}"));
                let pressed = (0..4).any(|_| {
                    a.ticks(1);
                    a.world().block_at(spot) != Some(idle)
                });
                if pressed != presses {
                    found.push(format!(
                        "{kind}: on {plate}: pressed {pressed}, BDS {presses}"
                    ));
                }
            }
        }
    }
    settle(found, "on ");
}
