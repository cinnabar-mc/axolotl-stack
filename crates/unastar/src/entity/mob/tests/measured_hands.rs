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
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use serde::Deserialize;

use super::facets::block;
use super::leads::{LEAD, NAME_TAG, adult, empty_hand, hit, hold, holder, interact};
use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    GameMode, Health, MainInventory, PlayerState, PlayerUuid, Position, Tags, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::color::{ActorColor, color_of, set_color};
use crate::entity::mob::components::tame::TameableConfig;
use crate::entity::mob::components::{TransformationConfig, TransformationDue};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::interaction::naming::{CustomName, set_custom_name};
use crate::entity::mob::leash;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::life::pets;
use crate::entity::mob::state::{InLove, LastHurt};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::riding::mount_of;
use crate::item::enchant::with_custom_name;
use crate::server::game::blocks::set_block;
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::world_stack;
use crate::world::chunk::blocks::AIR;

/// `<what>: <mob> …` of every difference that waits for its lane; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // Two fed ones have no young within six seconds on BDS; why is not known.
    "pair: camel brings camel baby, BDS nothing",
    "pair: fox brings fox baby, BDS nothing",
    // Without bamboo about, a panda goes on eating.
    "food: panda hurt, meal 2: Some(15.0) and bamboo*7, BDS Some(15.0) and bamboo*6",
    // At 12.1 blocks it breaks on BDS too: that one walked.
    "break: snow_golem at 12.5 holds false, BDS true",
];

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
    /// How many ticks after the mob it came, in each session.
    after: Vec<Option<i64>>,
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
    // BDS's cube held no block, ours does: only such a one takes a lead.
    let blockless = |kind: &str| kind == "sulfur_cube";
    for (kind, bds) in table.leads {
        if blockless(&kind) {
            assert!(!bds, "a cube without a block");
            continue;
        }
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
        if blockless(&kind) {
            assert!(!bds, "a cube without a block");
            continue;
        }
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

/// How far a player's eye may be from what it clicks or hits, in survival and
/// creative, in the open and behind glass and stone: each row is the click or
/// the blow itself, and what came of it.
#[test]
fn clicks_reach_as_far_as_on_bds() {
    let mut h = Replay::new();
    let player = h.player;
    let mut found = Vec::new();
    let mut compared = 0;
    for (name, bds) in hands().reach {
        let parts: Vec<&str> = name.split(", ").collect();
        let by_place = parts.contains(&"its place");
        let far: f64 = parts.last().expect("a distance").parse().expect("a number");
        // BDS's own answers waver on the limit itself.
        if by_place && (far - 6.7).abs() < 0.03 {
            continue;
        }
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
        let wall = parts
            .iter()
            .find_map(|part| part.strip_prefix("behind "))
            .map(|name| block(&format!("minecraft:{name}")));
        let world = h.world();
        world.entity_mut(player).insert(mode);
        // A ride moved it.
        world.get_mut::<Position>(player).expect("a player").0 =
            FEET + DVec3::Y * PLAYER_EYE_HEIGHT;
        if kind == "sheep" {
            set_color(&mut world.entity_mut(mob), ActorColor(0));
        }
        let cells = (-1..=1).flat_map(|x| (-60..=-57).map(move |y| IVec3::new(x, y, 2)));
        for cell in cells.clone().filter(|_| wall.is_some()) {
            set_block(world, cell, wall.expect("a wall"), false);
        }
        let ours = use_reaches(&mut h, parts[0], mob);
        let world = h.world();
        for cell in cells.filter(|_| wall.is_some()) {
            set_block(world, cell, *AIR, false);
        }
        compared += 1;
        if ours != bds {
            found.push(format!("reach: {name} {ours}, BDS {bds}"));
        }
        world.despawn(mob);
        h.tick();
    }
    assert!(compared > 300, "{compared} clicks");
    settle(found, "reach:");
}

/// Whether `mob` shows what the click or the blow `what` does to it.
fn use_reaches(h: &mut Replay, what: &str, mob: Entity) -> bool {
    let player = h.player;
    // The milk of the click before is not this one's.
    h.world()
        .entity_mut(player)
        .insert(MainInventory::default());
    let (tool, _) = what.split_once(" for a ").unwrap_or_else(|| {
        what.split_once(" on a ")
            .unwrap_or_else(|| what.split_once(" at a ").expect("a use of something"))
    });
    match tool {
        "a blow" | "a hand" => empty_hand(h),
        "a name tag" => {
            let tag = world_stack(h.world(), NAME_TAG, 1).expect("a name tag");
            h.put(0, with_custom_name(&tag, Some("Reach")));
            h.select(0);
        }
        "a lead" => hold(h, LEAD, 1),
        "a bucket" => hold(h, "minecraft:bucket", 1),
        "dye" => hold(h, "minecraft:blue_dye", 1),
        "shears" => hold(h, "minecraft:shears", 1),
        "wheat" => hold(h, "minecraft:wheat", 1),
        other => panic!("{other}"),
    }
    if tool == "a blow" {
        hit(h, mob);
    } else {
        interact(h, mob);
    }
    let world = h.world();
    match tool {
        "a blow" => world
            .get::<LastHurt>(mob)
            .is_some_and(|hurt| hurt.by_player),
        "a hand" => mount_of(world, player) == Some(mob),
        "a name tag" => world
            .get::<CustomName>(mob)
            .is_some_and(|name| name.0 == "Reach"),
        "a lead" => holder(h, mob) == Some(player),
        // In creative the bucket stays, and the milk lies beside it.
        "a bucket" => {
            let carried = &world.get::<MainInventory>(player).expect("one").0;
            (0..36)
                .filter_map(|slot| carried.item(slot))
                .any(|stack| stack.item_id() == "minecraft:milk_bucket")
        }
        "dye" => color_of(world, mob) == Some(11),
        "shears" => world
            .get::<ActorFlags>(mob)
            .expect("flags")
            .get(actor_flags::SHEARED)
            .expect("a known flag"),
        _ => world.get::<InLove>(mob).is_some(),
    }
}

/// A named, tagged mob with a helmet and a sword that turns into another keeps
/// its name and loses its tags, and what it wore goes with it or not
/// (`transformation`, `nameable`). The nether's mobs are left in the Overworld
/// until they turn, as BDS had them, and have to turn on the same tick; the
/// others, whose reasons other tests drive, are given the group that turns
/// them.
#[test]
fn a_mob_that_turns_into_another_keeps_what_it_keeps_on_bds() {
    let mut h = Replay::new();
    let mut found = Vec::new();
    let (mut compared, mut waited) = (0, 0);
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
        let waits = name.contains("in the Overworld");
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
            assert!(!waits, "{name}: nothing turns it");
            world.despawn(mob);
            continue;
        };
        if !called.is_empty() {
            set_custom_name(&mut world.entity_mut(mob), called);
        }
        let [helmet, sword] = [HELMET, SWORD].map(|item| {
            world_stack(world, &format!("minecraft:{item}"), 1).unwrap_or_else(|| panic!("{item}"))
        });
        let mut gear = world.get::<MobEquipment>(mob).cloned().unwrap_or_default();
        gear.set(GearSlot::Head, helmet, true);
        gear.set(GearSlot::Mainhand, sword, true);
        world
            .entity_mut(mob)
            .insert((Tags(vec![tags.clone()]), gear));
        let limit = if waits {
            waited += 1;
            400
        } else {
            queue_group_change(world, mob, GroupChange::Add(group.clone())).expect("its own group");
            apply_pending_definitions(world);
            assert!(world.get::<TransformationConfig>(mob).is_some(), "{name}");
            world.entity_mut(mob).insert(TransformationDue(0));
            1
        };
        let turned = (1..=limit).find_map(|tick| {
            h.tick();
            let other = mobs(h.world()).into_iter().find(|one| *one != mob)?;
            Some((tick, other))
        });
        let world = h.world();
        let Some((tick, become_)) = turned else {
            found.push(format!("turn: {name}, nothing came"));
            world.despawn(mob);
            continue;
        };
        compared += 1;
        let gear = world.get::<MobEquipment>(become_);
        let has = |slot, item: &&str| {
            gear.is_some_and(|gear| gear.get(slot).item_id() == format!("minecraft:{item}"))
        };
        let worn: Vec<&str> = [(GearSlot::Head, HELMET), (GearSlot::Mainhand, SWORD)]
            .into_iter()
            .filter(|(slot, item)| has(*slot, item))
            .map(|(_, item)| item)
            .collect();
        let ours = [
            kind_of(world, become_),
            world
                .get::<CustomName>(become_)
                .map_or(String::new(), |name| name.0.clone()),
            world
                .get::<Tags>(become_)
                .map_or(String::new(), |tags| tags.0.join(" ")),
            worn.join(" "),
        ];
        if ours[..] != into[..] {
            found.push(format!("turn: {name}, {ours:?}, BDS {into:?}"));
        }
        // BDS's script saw the mob one tick after it came.
        if waits
            && change
                .after
                .iter()
                .flatten()
                .any(|bds| (tick - bds - 1).abs() > 1)
        {
            found.push(format!("turn: {name} after {tick}, BDS {:?}", change.after));
        }
        for mob in mobs(world) {
            world.despawn(mob);
        }
    }
    assert!(compared > 12, "{compared} changes");
    assert_eq!(waited, 6, "hoglins, piglins and brutes");
    settle(found, "turn:");
}

const HELMET: &str = "golden_helmet";
const SWORD: &str = "iron_sword";

#[derive(Deserialize)]
struct Meals {
    food: String,
    #[serde(rename = "grown and hurt")]
    grown: Option<Meal>,
    young: Option<Meal>,
}

/// Before the first click and after each: its health and what is in the hand.
#[derive(Deserialize)]
struct Meal {
    health: Vec<Option<f32>>,
    left: Vec<String>,
}

/// Food for a hurt grown mob and a young one, ten ticks apart (`healable`,
/// `breedable`, `ageable`): what heals, by how much, and what is taken.
#[test]
fn food_heals_and_is_taken_as_on_bds() {
    #[derive(Deserialize)]
    struct Fed {
        fed: BTreeMap<String, Meals>,
    }
    let table: Fed = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/hands.json"
    )))
    .expect("the meals read");
    let mut h = Replay::new();
    let player = h.player;
    let mut found = Vec::new();
    for (kind, meals) in table.fed {
        for (age, meal) in [("hurt", meals.grown), ("young", meals.young)] {
            let Some(meal) = meal else { continue };
            let identifier = format!("minecraft:{kind}");
            let mob = if age == "young" {
                let world = h.world();
                let born = spawn_mob(world, &identifier, BESIDE, 0.0, SpawnCause::Born);
                let mob = born.unwrap_or_else(|error| panic!("{kind}: {error}"));
                apply_pending_definitions(world);
                world.entity_mut(mob).remove::<MobBrain>();
                mob
            } else {
                adult(&mut h, &identifier, BESIDE)
            };
            // What it has before the first meal it has here too.
            if let Some(Some(health)) = meal.health.first()
                && let Some(mut own) = h.world().get_mut::<Health>(mob)
            {
                // A young one was whole.
                own.max = if age == "young" {
                    *health
                } else {
                    own.max.max(*health)
                };
                own.current = *health;
            }
            let amount = if meals.food.contains("bucket") { 1 } else { 8 };
            hold(&mut h, &format!("minecraft:{}", meals.food), amount);
            for (n, (health, left)) in meal.health.iter().zip(&meal.left).enumerate().skip(1) {
                if h.world().get_entity(mob).is_err() {
                    break;
                }
                interact(&mut h, mob);
                for _ in 0..10 {
                    h.tick();
                }
                let world = h.world();
                let ours = world.get::<Health>(mob).map(|health| health.current);
                let stack = world
                    .get::<MainInventory>(player)
                    .and_then(|inventory| inventory.0.item(0))
                    .filter(|stack| !stack.is_empty())
                    .map_or("nothing".to_owned(), |stack| {
                        let item = stack.item_id().trim_start_matches("minecraft:");
                        format!("{item}*{}", stack.count)
                    });
                let same = match (ours, health) {
                    (Some(ours), Some(bds)) => (ours - bds).abs() < 0.5,
                    (ours, bds) => ours.is_none() == bds.is_none(),
                };
                if !same || stack != *left {
                    found.push(format!(
                        "food: {kind} {age}, meal {n}: {ours:?} and {stack}, BDS {health:?} and {left}"
                    ));
                    break;
                }
            }
            let world = h.world();
            for mob in mobs(world) {
                world.despawn(mob);
            }
        }
    }
    settle(found, "food:");
}

/// A blue dye on the collar of the player's own pet and of another player's
/// (`is_dyeable`).
#[test]
fn collars_take_a_dye_from_whom_they_do_on_bds() {
    #[derive(Deserialize)]
    struct Collars {
        collars: BTreeMap<String, bool>,
    }
    let table: Collars = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/hands.json"
    )))
    .expect("the collars read");
    assert_eq!(table.collars.len(), 4);
    let mut h = Replay::new();
    let player = h.player;
    let own = uuid::Uuid::from_u128(1);
    h.world().entity_mut(player).insert(PlayerUuid(own));
    let stranger = h.world().spawn(PlayerUuid(uuid::Uuid::from_u128(2))).id();
    let mut found = Vec::new();
    for (whose, bds) in table.collars {
        let kind = whose.rsplit(' ').next().expect("a pet");
        let pet = adult(&mut h, &format!("minecraft:{kind}"), BESIDE);
        let owner = if whose.starts_with("its own") {
            player
        } else {
            stranger
        };
        let world = h.world();
        let event = world
            .get::<TameableConfig>(pet)
            .and_then(|config| config.0.event.clone());
        assert!(pets::own(world, pet, owner, event.as_ref()), "{whose}");
        apply_pending_definitions(world);
        hold(&mut h, "minecraft:blue_dye", 2);
        interact(&mut h, pet);
        let world = h.world();
        let dyed = color_of(world, pet) == Some(11);
        if dyed != bds {
            found.push(format!("collar: {whose} {dyed}, BDS {bds}"));
        }
        world.despawn(pet);
    }
    settle(found, "collar:");
}

/// Two grown mobs of a kind, a block apart, fed one after the other
/// (`breedable`, `behavior.breed`, `offspring`): what is born within six
/// seconds, as in most of BDS's trials.
#[test]
fn fed_pairs_bring_forth_what_they_do_on_bds() {
    #[derive(Deserialize)]
    struct Pairs {
        pairs: BTreeMap<String, BTreeMap<String, u32>>,
    }
    let table: Pairs = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/touches.json"
    )))
    .expect("the pairs read");
    let mut found = Vec::new();
    for (kind, trials) in table.pairs {
        // BDS's were spawned tame: `super::horses` and `super::pack_animals`.
        if matches!(kind.as_str(), "horse" | "donkey" | "llama" | "nautilus") {
            continue;
        }
        let all: u32 = trials.values().sum();
        let Some((bds, _)) = trials.iter().find(|(_, times)| **times * 4 >= all * 3) else {
            // BDS's own trials differ (one ocelot in seven comes with kittens).
            continue;
        };
        let mut h = Replay::new();
        let player = h.player;
        h.world()
            .entity_mut(player)
            .insert(PlayerUuid(uuid::Uuid::from_u128(1)));
        let identifier = format!("minecraft:{kind}");
        let food = meal_of(&kind);
        let mut parents = Vec::new();
        for z in [-0.6, 0.6] {
            let world = h.world();
            let mut parent = None;
            for _ in 0..400 {
                let feet = BESIDE + DVec3::Z * z;
                let mob = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Spawned)
                    .unwrap_or_else(|error| panic!("{kind}: {error}"));
                apply_pending_definitions(world);
                let flags = world.get::<ActorFlags>(mob).expect("flags");
                if !flags.get(actor_flags::BABY).expect("a known flag") {
                    parent = Some(mob);
                    break;
                }
                world.despawn(mob);
            }
            let mob = parent.expect("a grown one in 400");
            let event = world
                .get::<TameableConfig>(mob)
                .and_then(|config| config.0.event.clone());
            if world.get::<TameableConfig>(mob).is_some() {
                // It sits down, as on BDS.
                pets::tame(world, mob, player, event.as_ref());
                apply_pending_definitions(world);
            }
            parents.push(mob);
        }
        for parent in &parents {
            hold(&mut h, &format!("minecraft:{food}"), 1);
            interact(&mut h, *parent);
            for _ in 0..5 {
                h.tick();
            }
        }
        for _ in 0..115 {
            h.tick();
        }
        let world = h.world();
        let mut ours: Vec<String> = Vec::new();
        for mob in mobs(world) {
            if parents.contains(&mob) {
                continue;
            }
            let flags = world.get::<ActorFlags>(mob).expect("flags");
            let baby = flags.get(actor_flags::BABY).expect("a known flag");
            let age = if baby { "baby" } else { "grown" };
            ours.push(format!("{} {age}", kind_of(world, mob)));
        }
        // One strider in four brings a rider of its own kind along.
        ours.sort();
        ours.dedup();
        let ours = if ours.is_empty() {
            "nothing".to_owned()
        } else {
            ours.join(" and ")
        };
        if ours != *bds {
            found.push(format!("pair: {kind} brings {ours}, BDS {bds}"));
        }
    }
    settle(found, "pair:");
}

/// What `technical/scenarios/touch.py` fed them.
fn meal_of(kind: &str) -> &'static str {
    match kind {
        "pig" | "rabbit" => "carrot",
        "chicken" => "wheat_seeds",
        "turtle" => "seagrass",
        "hoglin" => "crimson_fungus",
        "strider" => "warped_fungus",
        "camel" => "cactus",
        "fox" => "sweet_berries",
        "bee" => "poppy",
        "axolotl" => "tropical_fish_bucket",
        "frog" => "slime_ball",
        "sniffer" => "torchflower_seeds",
        "armadillo" => "spider_eye",
        "wolf" => "beef",
        "cat" | "ocelot" => "cod",
        "llama" => "hay_block",
        "horse" | "donkey" => "golden_carrot",
        "panda" => "bamboo",
        "nautilus" => "pufferfish_bucket",
        _ => "wheat",
    }
}

/// A lamb of two sheep the player dyed (`offspring`): the colour the two dyes
/// mix into where BDS's lambs always had one that is neither parent's, else one
/// of the parents', and never one BDS did not show.
#[test]
fn lambs_have_the_colours_they_have_on_bds() {
    const DYES: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    #[derive(Deserialize)]
    struct Lambs {
        lambs: BTreeMap<String, BTreeMap<String, u32>>,
    }
    let table: Lambs = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/touches.json"
    )))
    .expect("the lambs read");
    let mut found = Vec::new();
    for (dyes, bds) in table.lambs {
        let colours: Vec<u8> = dyes
            .split(" and ")
            .map(|dye| DYES.iter().position(|name| *name == dye).expect("a dye") as u8)
            .collect();
        let mut allowed: BTreeSet<u8> = bds.keys().map(|n| n.parse().expect("a colour")).collect();
        // Seven or eight lambs do not always show both parents.
        if allowed.iter().all(|colour| colours.contains(colour)) {
            allowed.extend(&colours);
        }
        for _ in 0..4 {
            let mut h = Replay::new();
            let mut parents = Vec::new();
            for (colour, z) in colours.iter().zip([-0.6, 0.6]) {
                let world = h.world();
                let feet = BESIDE + DVec3::Z * z;
                let sheep = loop {
                    let sheep = spawn_mob(world, "minecraft:sheep", feet, 0.0, SpawnCause::Spawned)
                        .unwrap();
                    apply_pending_definitions(world);
                    let flags = world.get::<ActorFlags>(sheep).expect("flags");
                    if !flags.get(actor_flags::BABY).expect("a known flag") {
                        break sheep;
                    }
                    world.despawn(sheep);
                };
                set_color(&mut world.entity_mut(sheep), ActorColor(*colour));
                parents.push(sheep);
            }
            for parent in &parents {
                hold(&mut h, "minecraft:wheat", 1);
                interact(&mut h, *parent);
            }
            for _ in 0..120 {
                h.tick();
            }
            let world = h.world();
            let lamb = mobs(world).into_iter().find(|mob| !parents.contains(mob));
            let colour = lamb.and_then(|lamb| color_of(world, lamb));
            if colour.is_none_or(|colour| !allowed.contains(&colour)) {
                found.push(format!("lamb: {dyes} have {colour:?}, BDS {bds:?}"));
            }
        }
    }
    settle(found, "lamb:");
}

/// What a young mob eats (`ageable`): each food BDS's component lists is taken
/// by a click and brings the day it is grown nearer, and a stick is not.
#[test]
fn the_young_eat_what_they_eat_on_bds() {
    #[derive(Deserialize)]
    struct Census {
        mobs: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    }
    let census: Census = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/census.json"
    )))
    .expect("the census reads");
    // Who gets the click first was not asked: a wild kitten's fish tames it, and
    // a wither rose hurts a bee.
    const NOT_ASKED: [(&str, &str); 3] = [
        ("cat", "minecraft:fish"),
        ("cat", "minecraft:salmon"),
        ("bee", "minecraft:wither_rose"),
    ];
    let mut h = Replay::new();
    // Who builds keeps what they feed.
    let player = h.player;
    h.world().entity_mut(player).insert(GameMode::Survival);
    let mut found = Vec::new();
    let mut kinds = 0;
    for (kind, how) in census.mobs {
        let Some(foods) = how
            .get("born")
            .and_then(|born| born.get("ageable")?.get("getFeedItems")?.as_array())
        else {
            continue;
        };
        kinds += usize::from(!foods.is_empty());
        let foods = foods.iter().filter_map(serde_json::Value::as_str);
        for food in foods.chain(["minecraft:stick"]) {
            if NOT_ASKED.contains(&(&*kind, food)) {
                continue;
            }
            // The definitions name some by what they were once called.
            let item = match food {
                "minecraft:fish" => "minecraft:cod",
                "minecraft:cooked_fish" => "minecraft:cooked_cod",
                "minecraft:clownfish" => "minecraft:tropical_fish",
                "minecraft:muttonRaw" => "minecraft:mutton",
                "minecraft:muttonCooked" => "minecraft:cooked_mutton",
                "minecraft:appleenchanted" => "minecraft:enchanted_golden_apple",
                food => food,
            };
            let world = h.world();
            let identifier = format!("minecraft:{kind}");
            let Ok(mob) = spawn_mob(world, &identifier, BESIDE, 0.0, SpawnCause::Born) else {
                // Villagers eat nothing, and are named otherwise here.
                assert!(kind.contains("villager"), "{kind}");
                continue;
            };
            apply_pending_definitions(world);
            world.entity_mut(mob).remove::<MobBrain>();
            if world_stack(world, item, 1).is_none() {
                found.push(format!("grow: no item {item}"));
                world.despawn(mob);
                continue;
            }
            let left = |h: &mut Replay| {
                let now = h.world().resource::<TickCounter>().current;
                h.world()
                    .get::<BabyAge>(mob)
                    .and_then(|age| age.remaining(now))
            };
            hold(&mut h, item, 1);
            let before = left(&mut h);
            interact(&mut h, mob);
            let after = left(&mut h);
            let nearer = match (before, after) {
                // The tick of the click goes by too.
                (Some(before), Some(after)) => before > after + 1,
                (before, _) => {
                    found.push(format!("grow: {kind} is not growing, {before:?}"));
                    false
                }
            };
            let world = h.world();
            let kept = world
                .get::<MainInventory>(player)
                .expect("an inventory")
                .0
                .item(0)
                .is_some_and(|stack| stack.item_id() == item);
            let eats = food != "minecraft:stick";
            if nearer != eats || kept == eats {
                found.push(format!(
                    "grow: {kind} and {food}: nearer {nearer}, kept {kept}, BDS eats {eats}"
                ));
            }
            world.despawn(mob);
        }
    }
    assert!(kinds >= 26, "{kinds} kinds");
    settle(found, "grow:");
}
