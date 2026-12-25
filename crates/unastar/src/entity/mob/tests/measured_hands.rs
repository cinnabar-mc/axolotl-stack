//! What a player's hand does to every mob, against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/{touches,hands}.json`, made by
//! `tools/bds-sweep/census_tables.py`): name tags, leads, ties, spawn eggs,
//! pairs that are fed, how far a click reaches and what a mob keeps when it
//! turns into another.
//!
//! Each test walks the whole table and collects what differs. A difference
//! that is known and not mended yet stands in [`OPEN`].

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use serde::Deserialize;

use super::leads::{LEAD, NAME_TAG, adult, empty_hand, hold, holder, interact};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, PlayerState, Position, Tags, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::components::{TransformationConfig, TransformationDue};
use crate::entity::mob::interaction::interact::within_reach;
use crate::entity::mob::interaction::naming::CustomName;
use crate::entity::mob::leash;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::item::enchant::with_custom_name;
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::world_stack;

/// `<what>: <mob> …` of every difference that waits for its lane; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[];

/// Where a mob is clicked, two blocks from the player.
const BESIDE: DVec3 = DVec3::new(2.5, -60.0, 0.5);

#[derive(Deserialize)]
struct Touches {
    /// Whether it took the name of a renamed tag.
    names: BTreeMap<String, bool>,
    /// Whether the player leads it after a click with a lead.
    leads: BTreeMap<String, bool>,
    /// Whether the led cow hangs on it after a sneaking player's click.
    ties: BTreeMap<String, bool>,
    /// What came of its own spawn egg: `[kind, baby or grown]`.
    eggs: BTreeMap<String, Option<Vec<(String, String)>>>,
    /// Whether its lead holds with the player so many blocks off.
    breaks: BTreeMap<String, BTreeMap<String, bool>>,
}

#[derive(Deserialize)]
struct Hands {
    /// `<use>, <mode>[, behind <block>], <distance>`: whether it counted.
    reach: BTreeMap<String, bool>,
    conversions: BTreeMap<String, Conversion>,
}

/// `[kind, name, command tags, worn helmet and sword]` before and after.
#[derive(Deserialize)]
struct Conversion {
    from: Vec<String>,
    into: Vec<Vec<String>>,
}

fn touches() -> Touches {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/touches.json"
    )))
    .expect("the touches read")
}

fn hands() -> Hands {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/hands.json"
    )))
    .expect("the hands read")
}

/// The differences of one test against the part of [`OPEN`] about `what`.
fn settle(found: Vec<String>, what: &str) {
    let found: BTreeSet<String> = found.into_iter().collect();
    let known: BTreeSet<String> = OPEN
        .iter()
        .filter(|line| line.starts_with(what))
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

fn sneak(h: &mut Replay, sneaks: bool) {
    let player = h.player;
    h.world()
        .get_mut::<PlayerState>(player)
        .expect("a player")
        .sneaking = sneaks;
}

fn mobs(world: &mut World) -> Vec<Entity> {
    world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .collect()
}

fn kind_of(world: &World, mob: Entity) -> String {
    let kind = &world.get::<MobKind>(mob).expect("a mob").0.identifier;
    kind.trim_start_matches("minecraft:").to_owned()
}

/// A click of a renamed name tag on every nameable mob (`nameable`).
#[test]
fn a_name_tag_names_whom_it_names_on_bds() {
    let mut h = Replay::new();
    let tag = world_stack(h.world(), NAME_TAG, 1).expect("a name tag");
    let tag = with_custom_name(&tag, Some("Tagged"));
    let mut found = Vec::new();
    for (kind, bds) in touches().names {
        let mob = adult(&mut h, &format!("minecraft:{kind}"), BESIDE);
        h.put(0, tag.clone());
        h.select(0);
        interact(&mut h, mob);
        let world = h.world();
        let named = world
            .get::<CustomName>(mob)
            .is_some_and(|name| name.0 == "Tagged");
        if named != bds {
            found.push(format!("name: {kind} takes it {named}, BDS {bds}"));
        }
        world.despawn(mob);
    }
    settle(found, "name:");
}

/// A click of a lead on every mob that can be led (`leashable`), and of a
/// sneaking player that leads a cow on every mob that can hold one
/// (`leashable_to`).
#[test]
fn leads_take_and_tie_whom_they_do_on_bds() {
    let mut h = Replay::new();
    let player = h.player;
    let mut found = Vec::new();
    let table = touches();
    for (kind, bds) in table.leads {
        let mob = adult(&mut h, &format!("minecraft:{kind}"), BESIDE);
        hold(&mut h, LEAD, 2);
        interact(&mut h, mob);
        let led = holder(&mut h, mob) == Some(player);
        if led != bds {
            found.push(format!("lead: {kind} is led {led}, BDS {bds}"));
        }
        h.world().despawn(mob);
    }
    for (kind, bds) in table.ties {
        let cow = adult(&mut h, "minecraft:cow", DVec3::new(-1.5, -60.0, 1.5));
        let mob = adult(&mut h, &format!("minecraft:{kind}"), BESIDE);
        assert!(leash::attach(h.world(), cow, player));
        empty_hand(&mut h);
        sneak(&mut h, true);
        interact(&mut h, mob);
        sneak(&mut h, false);
        let tied = holder(&mut h, cow) == Some(mob);
        if tied != bds {
            found.push(format!("lead: a cow is tied to {kind} {tied}, BDS {bds}"));
        }
        h.world().despawn(mob);
        h.world().despawn(cow);
    }
    settle(found, "lead:");
}

/// The distance at which the lead of each kind gives way (`leashable`).
#[test]
fn leads_break_as_far_off_as_on_bds() {
    let mut h = Replay::new();
    let player = h.player;
    let mut found = Vec::new();
    for (kind, distances) in touches().breaks {
        for (far, bds) in distances {
            let blocks: f64 = far.parse().expect("a distance");
            let mob = adult(&mut h, &format!("minecraft:{kind}"), BESIDE);
            assert!(leash::attach(h.world(), mob, player), "{kind}");
            let world = h.world();
            let feet = world.get::<Position>(mob).expect("a place").0;
            world.get_mut::<Velocity>(mob).expect("a body").0 = DVec3::ZERO;
            world.get_mut::<Position>(player).expect("a player").0 =
                feet + DVec3::new(-blocks, PLAYER_EYE_HEIGHT, 0.0);
            h.tick();
            let holds = holder(&mut h, mob) == Some(player);
            if holds != bds {
                found.push(format!("break: {kind} at {far} holds {holds}, BDS {bds}"));
            }
            let world = h.world();
            world.despawn(mob);
            world.get_mut::<Position>(player).expect("a player").0 =
                FEET + DVec3::Y * PLAYER_EYE_HEIGHT;
        }
    }
    settle(found, "break:");
}

/// Its own spawn egg on a grown mob of every kind (`spawn_egg_interaction`,
/// `offspring`, `ageable`).
#[test]
fn spawn_eggs_on_a_mob_bring_what_they_bring_on_bds() {
    let mut h = Replay::new();
    let mut found = Vec::new();
    for (kind, bds) in touches().eggs {
        let identifier = format!("minecraft:{kind}");
        let egg = match kind.as_str() {
            "evocation_illager" => "evoker",
            "villager_v2" => "villager",
            "zombie_villager_v2" => "zombie_villager",
            "tropicalfish" => "tropical_fish",
            other => other,
        };
        let mob = adult(&mut h, &identifier, BESIDE);
        let before = mobs(h.world());
        hold(&mut h, &format!("minecraft:{egg}_spawn_egg"), 2);
        interact(&mut h, mob);
        let world = h.world();
        apply_pending_definitions(world);
        let mut ours: Vec<(String, String)> = Vec::new();
        for born in mobs(world) {
            if before.contains(&born) {
                continue;
            }
            let flags = world.get::<ActorFlags>(born).expect("flags");
            let baby = flags.get(actor_flags::BABY).expect("a known flag");
            let age = if baby { "baby" } else { "grown" };
            ours.push((kind_of(world, born), age.to_owned()));
        }
        ours.sort();
        let mut bds = bds.unwrap_or_default();
        bds.sort();
        if ours != bds {
            found.push(format!("egg: {kind} brings {ours:?}, BDS {bds:?}"));
        }
        for mob in mobs(world) {
            world.despawn(mob);
        }
    }
    settle(found, "egg:");
}

/// How far a player's eye may be from what it clicks, in survival and
/// creative (`interact`, `nameable`, `spawn_egg_interaction`, `mobs.leads`):
/// walls do not count.
#[test]
fn clicks_reach_as_far_as_on_bds() {
    let mut h = Replay::new();
    let player = h.player;
    let mut found = Vec::new();
    for (name, bds) in hands().reach {
        let parts: Vec<&str> = name.split(", ").collect();
        let by_place = parts.contains(&"its place");
        let far: f64 = parts.last().expect("a distance").parse().expect("a number");
        let (kind, width, height) = match parts[0].rsplit(' ').next().expect("a mob") {
            "sheep" => ("sheep", 0.9, 1.3),
            "minecart" => ("minecart", 0.98, 0.7),
            "ravager" => ("ravager", 1.95, 2.2),
            "ghast" => ("happy_ghast", 4.0, 4.0),
            "rabbit" => ("rabbit", 0.49, 0.6),
            "warden" => ("warden", 0.9, 2.9),
            _ => ("cow", 0.9, 1.3),
        };
        let down: f64 = if by_place {
            PLAYER_EYE_HEIGHT
        } else {
            (PLAYER_EYE_HEIGHT - height).max(0.0)
        };
        let level = (far * far - down * down).sqrt() + if by_place { 0.0 } else { width / 2.0 };
        let mode = if parts.contains(&"creative") {
            GameMode::Creative
        } else {
            GameMode::Survival
        };
        let mob = adult(
            &mut h,
            &format!("minecraft:{kind}"),
            FEET + DVec3::Z * level,
        );
        let world = h.world();
        world.entity_mut(player).insert(mode);
        let ours = within_reach(world, player, mob);
        if ours != bds {
            found.push(format!("reach: {name} {ours}, BDS {bds}"));
        }
        world.despawn(mob);
    }
    settle(found, "reach:");
}

/// A named, tagged mob that turns into another keeps its name and loses its
/// tags (`transformation`, `nameable`).
#[test]
fn a_mob_that_turns_into_another_keeps_what_it_keeps_on_bds() {
    let mut h = Replay::new();
    let mut found = Vec::new();
    let mut compared = 0;
    for (name, change) in hands().conversions {
        let [from, called, tags, _] = &change.from[..] else {
            panic!("{name}: {:?}", change.from);
        };
        let into = &change.into[0];
        let identifier = format!("minecraft:{from}");
        let Ok(mob) = spawn_mob(h.world(), &identifier, BESIDE, 0.0, SpawnCause::Spawned) else {
            continue;
        };
        let world = h.world();
        apply_pending_definitions(world);
        // The group that turns it into what it became; a slime splits and a
        // villager dies, which other tests drive.
        let archetype = world.get::<MobKind>(mob).expect("a mob").0.clone();
        let wanted = format!("minecraft:{}", into[0]);
        let groups = archetype.source.component_groups.iter();
        let Some(group) = groups
            .filter(|(_, group)| {
                group
                    .get("minecraft:transformation")
                    .and_then(|body| body.get("into"))
                    .is_some_and(|target| {
                        let target = target.as_str().or_else(|| target["identifier"].as_str());
                        target.is_some_and(|target| target.split('<').next() == Some(&wanted))
                    })
            })
            .find_map(|(name, _)| archetype.definition.group(name))
        else {
            world.despawn(mob);
            continue;
        };
        if !called.is_empty() {
            world.entity_mut(mob).insert(CustomName(called.clone()));
        }
        world.entity_mut(mob).insert(Tags(vec![tags.clone()]));
        queue_group_change(world, mob, GroupChange::Add(group.clone())).expect("its own group");
        apply_pending_definitions(world);
        assert!(world.get::<TransformationConfig>(mob).is_some(), "{name}");
        world.entity_mut(mob).insert(TransformationDue(0));
        h.tick();
        let world = h.world();
        let Some(become_) = mobs(world).into_iter().find(|one| *one != mob) else {
            found.push(format!("turn: {name}, nothing came"));
            continue;
        };
        compared += 1;
        let ours = (
            kind_of(world, become_),
            world
                .get::<CustomName>(become_)
                .map_or(String::new(), |name| name.0.clone()),
            world
                .get::<Tags>(become_)
                .map_or(String::new(), |tags| tags.0.join(" ")),
        );
        let bds = (into[0].clone(), into[1].clone(), into[2].clone());
        if ours != bds {
            found.push(format!("turn: {name}, {ours:?}, BDS {bds:?}"));
        }
        for mob in mobs(world) {
            world.despawn(mob);
        }
    }
    assert!(compared > 12, "{compared} changes");
    settle(found, "turn:");
}
