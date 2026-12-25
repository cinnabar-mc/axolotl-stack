//! Every mob against the census of BDS 1.26.51
//! (`unastar-data/data/measured/mobs/census.json`, made by
//! `tools/bds-sweep/backlog_tables.py mobs`): what it is made of, how it falls,
//! what a fall costs it, and what it leaves when it dies.
//!
//! Each test walks the whole table and collects what differs, so one run
//! shows every row at once. A difference that is known and not mended yet
//! stands in [`OPEN`]; the test fails on any other, and on an entry that no
//! longer differs.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use serde::Deserialize;
use serde_json::Value;

use super::facets::{Arena, SURFACE, arena, floor};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::definition::components::{MovementConfig, ScaleConfig};
use crate::entity::definition::families::ActorFamilies;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::archetype::MobRegistry;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::world::rules::Difficulty;

/// `<mob>: <what>` of every difference that waits for its lane; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[];

#[derive(Deserialize)]
struct Census {
    mobs: BTreeMap<String, BTreeMap<String, BTreeMap<String, Value>>>,
    falls: Vec<Fall>,
    hurt_by_falls: BTreeMap<String, BTreeMap<String, Value>>,
    spoils: BTreeMap<String, BTreeMap<String, Spoils>>,
}

/// The mobs that fall the same way, and their feet above the floor each tick
/// after they were let go 20 blocks up (`null` before the first).
#[derive(Deserialize)]
struct Fall {
    mobs: Vec<String>,
    height: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct Spoils {
    kills: u32,
    /// What each kill paid, sorted.
    experience: Vec<u32>,
    /// Item: how many stacks of it lay there, the least and the most in one.
    items: BTreeMap<String, (u32, u32, u32)>,
    /// What stood there afterwards, over all kills.
    #[serde(default)]
    leaves: BTreeMap<String, u32>,
}

fn census() -> Census {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/census.json"
    )))
    .expect("the census reads")
}

/// The differences of one test against the part of [`OPEN`] about `what`.
fn settle(found: Vec<String>, what: &str) {
    let found: BTreeSet<String> = found.into_iter().collect();
    let known: BTreeSet<String> = OPEN
        .iter()
        .filter(|line| line.contains(what))
        .map(ToString::to_string)
        .collect();
    let new: Vec<_> = found.difference(&known).collect();
    let mended: Vec<_> = known.difference(&found).collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
    assert!(
        mended.is_empty(),
        "no longer differ, take them out: {mended:#?}"
    );
}

/// `identifier` as `/summon` makes it, or `None` while ours cannot spawn it.
fn summoned(a: &mut Arena, identifier: &str, feet: DVec3) -> Option<Entity> {
    let world = a.world();
    let mob = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Spawned).ok()?;
    apply_pending_definitions(world);
    Some(mob)
}

/// What a slime leaves behind is not the next kill's.
fn despawn_mobs(a: &mut Arena) {
    let world = a.world();
    let mobs: Vec<Entity> = world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .collect();
    for mob in mobs {
        world.despawn(mob);
    }
}

/// The swimmers whose class hops and falls in a way of its own out of the
/// water; that is in their AI, which the other mobs lose for these tests.
fn is_swimmer(kind: &str) -> bool {
    matches!(
        kind,
        "cod"
            | "dolphin"
            | "elder_guardian"
            | "glow_squid"
            | "guardian"
            | "pufferfish"
            | "salmon"
            | "squid"
            | "tadpole"
            | "tropicalfish"
    )
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

/// `health`, `movement`, `type_family` and `scale` of every mob BDS gives the
/// same in two runs. What a spawn draws (a slime's size, a baby) is not in the
/// table.
#[test]
fn mobs_are_made_of_what_bds_says() {
    let mut a = floor(301, Difficulty::Normal, GameMode::Creative);
    let families = a.world().resource::<MobRegistry>().families().clone();
    let mut found = Vec::new();
    for (kind, how) in &census().mobs {
        let identifier = format!("minecraft:{kind}");
        let plain = &how["plain"];
        // Some spawns draw a baby or a breed: one of a few tries is the plain one.
        let mut best: Option<Vec<String>> = None;
        for _ in 0..40 {
            let Some(mob) = summoned(&mut a, &identifier, DVec3::new(0.5, SURFACE, 0.5)) else {
                break;
            };
            let world = a.world();
            let mut wrong = Vec::new();
            let mut check = |what: &str, ours: Option<f64>, bds: Option<f64>| {
                let same = match (ours, bds) {
                    (Some(ours), Some(bds)) => (ours - bds).abs() < 1e-4 * bds.abs().max(1.0),
                    // The table leaves out what differs between two spawns.
                    (_, None) => true,
                    (None, Some(_)) => false,
                };
                if !same {
                    wrong.push(format!("{kind}: made with {what} {ours:?}, BDS {bds:?}"));
                }
            };
            check(
                "health",
                world.get::<Health>(mob).map(|health| f64::from(health.max)),
                number(plain.get("health")),
            );
            check(
                "movement",
                world
                    .get::<MovementConfig>(mob)
                    .map(|movement| f64::from(movement.value))
                    .or_else(|| {
                        // The class's own: an armor stand's attribute.
                        let id = world.get::<MobKind>(mob)?.0.movement_attribute.as_ref()?;
                        let value = world.get::<ActorAttributes>(mob)?.get(id).ok()?;
                        Some(f64::from(value.current))
                    }),
                number(plain.get("movement")),
            );
            check(
                "scale",
                world
                    .get::<ScaleConfig>(mob)
                    .map(|scale| f64::from(scale.value)),
                number(plain.get("scale").and_then(|scale| scale.get("value"))),
            );
            if let Some(Value::Array(names)) = plain.get("families") {
                let bds: BTreeSet<&str> = names.iter().filter_map(Value::as_str).collect();
                let ours: BTreeSet<&str> = world
                    .get::<ActorFamilies>(mob)
                    .map(|own| {
                        families
                            .names()
                            .filter(|name| {
                                let id = families.resolve(name).expect("a registered family");
                                own.contains(&id).expect("the same registry")
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if ours != bds {
                    wrong.push(format!("{kind}: made with families {ours:?}, BDS {bds:?}"));
                }
            }
            world.despawn(mob);
            if best.as_ref().is_none_or(|least| wrong.len() < least.len()) {
                best = Some(wrong);
            }
            if best.as_ref().is_some_and(Vec::is_empty) {
                break;
            }
        }
        found.extend(best.unwrap_or_default());
    }
    settle(found, "made with");
}

/// `scale` of the young: what `minecraft:entity_born` brings is as large as BDS
/// says of every kind that has young; the grown ones are in the test above.
#[test]
fn the_young_are_as_small_as_bds_says() {
    let mut a = floor(302, Difficulty::Normal, GameMode::Creative);
    let mut found = Vec::new();
    let mut compared = 0;
    for (kind, how) in &census().mobs {
        let born = how.get("born").and_then(|born| born.get("scale"));
        let Some(bds) = number(born.and_then(|scale| scale.get("value"))) else {
            continue;
        };
        let world = a.world();
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        // `/summon` turns the old names into these.
        let kind = match kind.as_str() {
            "villager" => "villager_v2",
            "zombie_villager" => "zombie_villager_v2",
            kind => kind,
        };
        let mob = spawn_mob(
            world,
            &format!("minecraft:{kind}"),
            feet,
            0.0,
            SpawnCause::Born,
        )
        .unwrap_or_else(|error| panic!("{kind}: {error}"));
        apply_pending_definitions(world);
        let ours = world
            .get::<ScaleConfig>(mob)
            .map(|scale| f64::from(scale.value));
        if ours.is_none_or(|ours| (ours - bds).abs() > 1e-4) {
            found.push(format!("{kind}: born with scale {ours:?}, BDS {bds}"));
        }
        compared += 1;
        despawn_mobs(&mut a);
    }
    assert!(compared >= 36, "{compared} kinds");
    settle(found, "born with");
}

/// `ageable`: a young one is grown on the tick its `duration` is over and not
/// before.
#[test]
fn the_young_grow_up_when_bds_says() {
    let mut a = floor(303, Difficulty::Normal, GameMode::Creative);
    let mut found = Vec::new();
    let mut compared = 0;
    for (kind, how) in &census().mobs {
        let ageable = how.get("born").and_then(|born| born.get("ageable"));
        let Some(seconds) = number(ageable.and_then(|ageable| ageable.get("duration"))) else {
            continue;
        };
        // The small cube is no baby here (`docs/research/differences-found.md`).
        if kind == "sulfur_cube" {
            continue;
        }
        let kind = if kind == "villager" {
            "villager_v2"
        } else {
            kind
        };
        let world = a.world();
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        let identifier = format!("minecraft:{kind}");
        let mob = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Born)
            .unwrap_or_else(|error| panic!("{kind}: {error}"));
        apply_pending_definitions(world);
        world.entity_mut(mob).remove::<MobBrain>();
        let baby = |a: &mut Arena| {
            let flags = a.world().get::<ActorFlags>(mob).expect("it stands there");
            flags.get(actor_flags::BABY).expect("a known flag")
        };
        assert!(baby(&mut a), "{kind} is born young");
        // Nothing but its age changes in the time between.
        let last = (seconds * 20.0) as u64;
        a.world().resource_mut::<TickCounter>().current += last - 3;
        let mut grown = None;
        for tick in last - 2..=last + 3 {
            a.ticks(1);
            let mut health = a.world().get_mut::<Health>(mob).expect("it lives");
            health.current = health.max;
            if grown.is_none() && !baby(&mut a) {
                grown = Some(tick);
            }
        }
        if grown.is_none_or(|grown| grown.abs_diff(last) > 1) {
            found.push(format!(
                "{kind}: grows up after {grown:?} ticks, BDS {last}"
            ));
        }
        compared += 1;
        despawn_mobs(&mut a);
    }
    assert!(compared >= 28, "{compared} kinds");
    settle(found, "grows up");
}

/// Gravity and drag: a mob without its AI, let go 20 blocks up, is where BDS's
/// is on every tick until it lands (`physics`).
#[test]
fn mobs_fall_like_on_bds() {
    let mut found = Vec::new();
    for fall in census().falls {
        // Those that rise on their own are not falling, but for the hop of a
        // swimmer.
        let steady = fall
            .height
            .windows(2)
            .all(|pair| !matches!(pair, [Some(before), Some(after)] if after > before));
        if !steady && !fall.mobs.iter().any(|kind| is_swimmer(kind)) {
            continue;
        }
        for kind in &fall.mobs {
            let mut a = arena(302, Difficulty::Normal, GameMode::Creative, |_| None);
            let identifier = format!("minecraft:{kind}");
            // `/summon` puts a boat's origin where it was asked for, not its feet.
            let boat = matches!(kind.as_str(), "boat" | "chest_boat");
            let top = SURFACE + if boat { 20.0 - 0.375 } else { 20.0 };
            let Some(mob) = summoned(&mut a, &identifier, DVec3::new(0.5, top, 0.5)) else {
                continue;
            };
            if !is_swimmer(kind) {
                a.world().entity_mut(mob).remove::<MobBrain>();
            }
            // The table's first height is a tick after the summon.
            for (tick, height) in fall.height.iter().enumerate().skip(1) {
                a.ticks(1);
                let Some(bds) = height else { break };
                // What the fall killed lies there on BDS until it is gone.
                let world = a.world();
                if world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some() {
                    break;
                }
                let ours = a.feet(mob).y - SURFACE;
                if (ours - bds).abs() > 1e-3 {
                    found.push(format!(
                        "{kind}: falls to {ours:.3} at tick {tick}, BDS {bds}"
                    ));
                    break;
                }
            }
        }
    }
    settle(found, "falls to");
}

/// The health a fall of 4, 8, 23 and 24 blocks costs (`damage_sensor`,
/// `health`, the fall rules).
#[test]
fn falls_cost_what_they_cost_on_bds() {
    let mut found = Vec::new();
    for (kind, heights) in census().hurt_by_falls {
        let identifier = format!("minecraft:{kind}");
        for (height, lost) in heights {
            // Two numbers: the runs differ, the mob flew or drew its size.
            if lost.is_array() {
                continue;
            }
            let mut a = floor(303, Difficulty::Normal, GameMode::Creative);
            let up: f64 = height.parse().expect("a height");
            let feet = DVec3::new(0.5, SURFACE + up, 0.5);
            let Some(mob) = summoned(&mut a, &identifier, feet) else {
                break;
            };
            if !is_swimmer(&kind) {
                a.world().entity_mut(mob).remove::<MobBrain>();
            }
            let before = a
                .world()
                .get::<Health>(mob)
                .map_or(0.0, |health| health.current);
            let mut least = before;
            let mut dead = false;
            for _ in 0..160 {
                a.ticks(1);
                let world = a.world();
                if world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some() {
                    dead = true;
                    break;
                }
                least = least.min(
                    world
                        .get::<Health>(mob)
                        .map_or(least, |health| health.current),
                );
            }
            // BDS tells the whole damage, also of a blow that kills.
            let points = lost.as_f64().expect("the damage");
            let same = if points >= f64::from(before) {
                dead
            } else {
                !dead && (f64::from(before - least) - points).abs() < 1e-3
            };
            if !same {
                let ours = if dead {
                    "dead".to_owned()
                } else {
                    (before - least).to_string()
                };
                found.push(format!(
                    "{kind}: a fall of {height} costs {ours}, BDS {lost}"
                ));
            }
        }
    }
    settle(found, "a fall of");
}

/// `loot` and `experience_reward` of what `super::measured_spoils` has no better
/// recording of, the young of sixteen kinds: twenty of each killed by the player.
/// What one side gives in more than a third of its kills and the other never
/// is a difference, and so is experience outside of what BDS paid in more than a
/// third of the kills: two dozen kills do not show the rarest pay.
///
/// A player's one blow left the boats, minecarts, cushions and the wither of BDS
/// standing: nothing of them was measured, and vehicles have no health to take.
#[test]
fn killed_mobs_leave_what_they_leave_on_bds() {
    const KILLS: u32 = 20;
    let mut found = Vec::new();
    let compared = super::measured_spoils::kinds();
    let mut kinds = 0;
    for (kind, ways) in census().spoils {
        let Some(bds) = ways.get("player") else {
            continue;
        };
        if bds.leaves.get(&kind) == Some(&bds.kills) || compared.contains(&kind) {
            continue;
        }
        // `/summon` turns the old names into these.
        let (name, cause) = match kind.strip_suffix(" young") {
            Some(name) => (name, SpawnCause::Born),
            None => (&*kind, SpawnCause::Spawned),
        };
        let name = match name {
            "villager" => "villager_v2",
            "zombie_villager" => "zombie_villager_v2",
            name => name,
        };
        let identifier = format!("minecraft:{name}");
        let mut a = floor(304, Difficulty::Normal, GameMode::Survival);
        let mut ours: BTreeMap<String, (u32, u32, u32)> = BTreeMap::new();
        let mut paid = Vec::new();
        let mut killed = 0;
        for _ in 0..KILLS {
            let world = a.world();
            let feet = DVec3::new(0.5, SURFACE, 0.5);
            let mob = spawn_mob(world, &identifier, feet, 0.0, cause)
                .unwrap_or_else(|error| panic!("{kind}: {error}"));
            apply_pending_definitions(world);
            if kind == "wandering_trader" {
                // Its llamas come a tick after it.
                a.ticks(3);
            }
            a.world().entity_mut(mob).remove::<MobBrain>();
            // The spikes of twenty guardians would kill it.
            let player = a.player;
            if let Some(mut health) = a.world().get_mut::<Health>(player) {
                health.current = health.max;
            }
            // An armor stand breaks at the second of two quick blows.
            if !a.last_blow_by_player(mob) && !a.last_blow_by_player(mob) {
                found.push(format!("{kind}: killed, survives the last blow"));
                break;
            }
            // Out of the way of the orbs, which would fly to it.
            a.move_player(DVec3::new(-10.5, SURFACE, -10.5));
            a.ticks(25);
            killed += 1;
            // Stack by stack, as the table has them.
            for (item, count) in a.take_drops() {
                let item = item.trim_start_matches("minecraft:").to_owned();
                let seen = ours.entry(item).or_insert((0, count, count));
                *seen = (seen.0 + 1, seen.1.min(count), seen.2.max(count));
            }
            paid.push(a.take_orbs().into_iter().sum::<u32>());
            despawn_mobs(&mut a);
        }
        kinds += 1;
        if killed == 0 {
            continue;
        }
        for (item, (kills, _, _)) in &bds.items {
            if kills * 3 > bds.kills && !ours.contains_key(item) {
                found.push(format!(
                    "{kind}: killed, never leaves {item}, BDS in {kills} of {}",
                    bds.kills
                ));
            }
        }
        for (item, (kills, _, most)) in &ours {
            match bds.items.get(item) {
                None if kills * 3 > killed => {
                    found.push(format!(
                        "{kind}: killed, leaves {item} in {kills} of {killed}, BDS never"
                    ));
                }
                Some((_, _, bds_most)) if *most > bds_most * 2 => {
                    found.push(format!(
                        "{kind}: killed, leaves up to {most} {item}, BDS {bds_most}"
                    ));
                }
                _ => {}
            }
        }
        let (least, most) = (bds.experience[0], bds.experience[bds.experience.len() - 1]);
        // The player of BDS did not get every orb: a breeze, which has 10, paid
        // 0 to 10. Two dozen camel husks never paid the 3 of their formula.
        let missed = u32::from(kind == "camel_husk");
        paid.retain(|paid| !(least..=most + missed).contains(paid));
        if paid.len() * 3 > killed as usize {
            found.push(format!(
                "{kind}: killed, pays {paid:?}, BDS {least} to {most}"
            ));
        }
    }
    assert_eq!(kinds, 16, "the young of sixteen kinds");
    settle(found, "killed,");
}
