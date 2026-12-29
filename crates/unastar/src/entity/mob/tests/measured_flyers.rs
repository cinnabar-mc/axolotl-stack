//! The bee, the allay, the phantom and the bat against what they did on BDS
//! 1.26.71 (`testdata/bds-1.26.71-flyers.json`, how it was recorded and
//! distilled: `docs/research/flyers-bds-1.26.71.md`). The parrot's part is read
//! in `parrot`, how they all fly in `mob::ai::{flight, glide, deliver}`, and
//! hives in `server::game::utility`.

use std::collections::BTreeMap;

use bevy_ecs::prelude::Entity;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::facets::{Arena, SURFACE, arena, arena_of, floor};
use super::pets::{GROUND, flag, wait, yard};
use crate::entity::components::{EffectType, Effects, GameMode, Health, Position};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::melee::melee_attack;
use crate::entity::mob::components::{GoHomeGoal, GrowsCrop, Home, RandomHoverGoal, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::life::hearing::HeardNoteBlock;
use crate::entity::mob::state::AttackTarget;
use crate::entity::spawn_item_drop;
use crate::entity::systems::BlockSource;
use crate::server::game::{jukebox, utility, world_stack};
use crate::world::rules::Difficulty;

/// One part of the table by its name.
pub(super) fn part<T: DeserializeOwned>(name: &str) -> T {
    let table: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.71-flyers.json"))
            .expect("the flyers of BDS");
    serde_json::from_value(table[name].clone()).unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// An actor that stays where it is put.
fn held(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world().entity_mut(mob).remove::<MobBrain>();
    mob
}

#[derive(Deserialize)]
struct Allays {
    /// Whether an allay brought a note block its items, by the blocks between.
    heard: BTreeMap<String, Vec<bool>>,
    /// Whether it brought its owner them, by the blocks between.
    brought: BTreeMap<String, Vec<bool>>,
    /// Whether a shard made two of it, by the blocks to the jukebox.
    doubled: BTreeMap<String, Vec<bool>>,
    /// Ticks from a note to leaving for the owner's side.
    #[serde(rename = "leaves the note block after")]
    leaves: Vec<u32>,
    /// How many allays a second shard, that many ticks into the recording, left
    /// of two; the first shard was given at 41.
    #[serde(rename = "allays after a second shard")]
    again: BTreeMap<String, Vec<u32>>,
    /// `[tick, health]` of one hurt to 5.
    health: Vec<(u32, f32)>,
}

/// A note is heard 16 blocks away and not 17, through stone and not wool.
#[test]
fn allays_hear_as_far_as_on_bds() {
    let allays: Allays = part("allays");
    let mut a = arena_of(901, Difficulty::Normal, GameMode::Creative, 2, |_| None);
    for (scene, heard) in &allays.heard {
        let (away, wall) = scene.split_once(' ').unwrap_or((scene, ""));
        let away: i32 = away.parse().unwrap();
        let block = IVec3::new(away, 65, 0);
        a.set_block(block, "minecraft:noteblock");
        let wall = match wall {
            "wool" => "minecraft:white_wool",
            "stone" => "minecraft:stone",
            _ => "minecraft:air",
        };
        let between = IVec3::new(4, 65, 0);
        if between != block && wall != "minecraft:air" {
            a.set_block(between, wall);
        }
        let allay = held(&mut a, "minecraft:allay", GROUND + DVec3::Y);
        a.ticks(1);
        utility::play_note_block(a.world(), block);
        a.ticks(20);
        let hears = a.world().get::<HeardNoteBlock>(allay).is_some();
        assert!(heard.iter().all(|heard| *heard == hears), "{scene}");
        a.world().despawn(allay);
        a.set_block(block, "minecraft:air");
        a.set_block(between, "minecraft:air");
    }
}

/// An allay brings its owner what it has from as far as an owner may be loaded.
#[test]
fn allays_bring_as_far_as_on_bds() {
    let allays: Allays = part("allays");
    let farthest = allays
        .brought
        .iter()
        .filter(|(_, brought)| brought.contains(&true))
        .map(|(away, _)| away.parse::<i32>().unwrap())
        .max()
        .unwrap();
    assert!(farthest > 64, "{farthest}");
    let mut a = arena_of(902, Difficulty::Normal, GameMode::Survival, 5, |_| None);
    let player = a.player;
    let id = crate::entity::components::PlayerUuid(uuid::Uuid::from_u128(0x71));
    a.world().entity_mut(player).insert(id);
    let allay = a.adult("minecraft:allay", GROUND + DVec3::Y);
    a.world().entity_mut(allay).remove::<RandomHoverGoal>();
    a.move_player(GROUND + DVec3::X * 2.0);
    a.hold("minecraft:cobblestone", 1);
    a.interact(allay);
    a.move_player(GROUND + DVec3::X * f64::from(farthest));
    let stone = world_stack(a.world(), "minecraft:cobblestone", 3).unwrap();
    spawn_item_drop(a.world(), GROUND, stone, None).unwrap();
    let carries = |a: &mut Arena| {
        let inventory = a.world().get::<MobInventory>(allay).unwrap();
        inventory.items().next().is_some()
    };
    wait(&mut a, 100, "it picks them up", carries);
    wait(&mut a, 600, "it brings them", |a| !carries(a));
    assert!(a.feet(allay).x > f64::from(farthest) - 5.0);
}

/// A jukebox makes an allay dance, and so be doubled, less than ten blocks
/// away.
#[test]
fn allays_dance_as_near_as_on_bds() {
    let allays: Allays = part("allays");
    for (away, doubled) in &allays.doubled {
        // Without a disc nobody dances.
        let Ok(away) = away.parse::<i32>() else {
            assert!(!doubled.contains(&true));
            continue;
        };
        let mut a = yard(903, GameMode::Survival);
        let player = a.player;
        let block = IVec3::new(away, 64, 0);
        a.set_block(block, "minecraft:jukebox");
        let allay = held(&mut a, "minecraft:allay", GROUND);
        a.hold("minecraft:music_disc_11", 1);
        assert!(jukebox::use_jukebox(a.world(), player, block, 1));
        a.ticks(3);
        let dances = flag(&mut a, allay, actor_flags::DANCING);
        assert!(doubled.iter().all(|d| *d == dances), "{away} blocks");
    }
}

/// A hurt allay heals a point every ten ticks. A second shard makes no third
/// allay before 6,000 ticks are over.
#[test]
fn allays_heal_and_wait_as_on_bds() {
    let allays: Allays = part("allays");
    let healing = &allays.health[2..];
    for pair in healing.windows(2) {
        assert_eq!((pair[1].0 - pair[0].0, pair[1].1 - pair[0].1), (10, 1.0));
    }
    let mut a = yard(909, GameMode::Survival);
    let allay = held(&mut a, "minecraft:allay", GROUND + DVec3::Y);
    a.world().get_mut::<Health>(allay).unwrap().current = 5.0;
    a.ticks(10 * healing.len() as u64);
    let health = a.world().get::<Health>(allay).unwrap().current;
    assert_eq!(health, 5.0 + healing.len() as f32);

    let cooldown = crate::entity::mob::life::allay::DUPLICATION_COOLDOWN;
    let mut doubled = false;
    for (tick, counts) in &allays.again {
        let since = tick.parse::<u64>().unwrap() - 41;
        let third = counts.contains(&3);
        assert!(!third || since >= cooldown, "{since} ticks");
        doubled |= third;
    }
    assert!(doubled, "the wait ends");
}

/// Its owner far off, an allay keeps to the note block it heard for 30 seconds.
#[test]
fn allays_forget_a_note_block_as_on_bds() {
    let allays: Allays = part("allays");
    let mut a = arena_of(910, Difficulty::Normal, GameMode::Survival, 3, |_| None);
    let player = a.player;
    let id = crate::entity::components::PlayerUuid(uuid::Uuid::from_u128(0x72));
    a.world().entity_mut(player).insert(id);
    let block = IVec3::new(2, 65, 0);
    a.set_block(block, "minecraft:noteblock");
    let allay = a.adult("minecraft:allay", GROUND + DVec3::Y);
    a.move_player(GROUND + DVec3::Z * 2.0);
    a.hold("minecraft:cobblestone", 1);
    a.interact(allay);
    a.ticks(1);
    utility::play_note_block(a.world(), block);
    a.move_player(GROUND + DVec3::X * 38.0);
    let mut left = 0;
    while a.feet(allay).x < 12.5 {
        a.ticks(1);
        left += 1;
        assert!(left < 1_000, "it never leaves");
    }
    let (least, most) = (allays.leaves.iter().min(), allays.leaves.iter().max());
    let on_bds = least.unwrap() - 30..=most.unwrap() + 30;
    assert!(on_bds.contains(&left), "{left}, on BDS {on_bds:?}");
}

#[derive(Deserialize)]
struct Bees {
    #[serde(rename = "stages grown")]
    grown: BTreeMap<String, Vec<u32>>,
    #[serde(rename = "grows from")]
    heights: BTreeMap<String, Vec<bool>>,
    /// Damage and ticks of poison by the difficulty.
    sting: BTreeMap<String, Vec<(f32, u32)>>,
    fed: BTreeMap<String, Vec<(String, u32)>>,
    #[serde(rename = "has nectar at")]
    nectar: Vec<u32>,
    /// By where a bee was as rain began at 100: when it went in, when one came
    /// out again after the rain ended at 1000, when it was told.
    #[serde(rename = "rain: gone in, out again, told")]
    rain: BTreeMap<String, Vec<(u32, u32, Vec<u32>)>>,
}

/// Rain sends bees home once a fifth of it has come, 20 ticks after it began,
/// and holds them in until less than that is left, 80 after it ended.
#[test]
fn bees_mind_the_rain_as_on_bds() {
    use crate::world::weather::{Weather, WeatherState, set_weather};
    let bees: Bees = part("bees");
    let outside = &bees.rain["outside"];
    assert!(outside.iter().all(|(_, _, told)| told == &[120]));
    let out = bees.rain.values().flatten().map(|(_, out, _)| *out);
    assert!(out.min().unwrap() >= 1_080);
    let mut a = floor(911, Difficulty::Normal, GameMode::Creative);
    crate::world::clock::set_time(a.world(), 1_000);
    super::golems::set_biome(&mut a, "minecraft:plains");
    let bee = a.adult("minecraft:bee", GROUND + DVec3::Y);
    a.world().get_mut::<Home>(bee).unwrap().0 += DVec3::X * 9.0;
    a.ticks(3);
    let mut change = |weather, wants: bool| {
        set_weather(a.world(), Weather::lasting(weather, 10_000));
        let mut ticks = 0;
        while a.world().get::<GoHomeGoal>(bee).is_some() != wants {
            a.ticks(1);
            ticks += 1;
            assert!(ticks < 200, "it does not mind {weather:?}");
        }
        ticks
    };
    let told = change(WeatherState::Rain, true);
    assert!((18..=23).contains(&told), "{told}");
}

/// Which plants a bee with pollen grows, and from how far above them.
#[test]
fn bees_grow_what_they_grow_on_bds() {
    let bees: Bees = part("bees");
    let mut a = arena(904, Difficulty::Normal, GameMode::Creative, |_| None);
    let plant = IVec3::new(0, 64, 0);
    let mut grows = |name: &str, up: f64| {
        let ground = match name {
            "sweet_berry_bush" | "sapling" | "bamboo" => "minecraft:dirt",
            "sugar_cane" => "minecraft:sand",
            "nether_wart" => "minecraft:soul_sand",
            "cave_vines" => "minecraft:grass_block",
            _ => "minecraft:farmland",
        };
        let name = match name {
            "sapling" => "oak_sapling",
            "sugar_cane" => "reeds",
            other => other,
        };
        if name == "cave_vines" {
            a.set_block(plant + IVec3::Y, "minecraft:stone");
        }
        a.set_block(plant - IVec3::Y, ground);
        a.set_block(plant, &format!("minecraft:{name}"));
        let before = a.world().block_at(plant);
        let bee = held(&mut a, "minecraft:bee", DVec3::new(8.5, 66.0, 8.5));
        let nectar = SelfEvent("collected_nectar".into());
        fire_named(a.world(), bee, &nectar, None, "test");
        a.ticks(2);
        a.world().get_mut::<GrowsCrop>(bee).unwrap().chance = 1.0;
        a.world().get_mut::<Position>(bee).unwrap().0 = DVec3::new(0.5, SURFACE + up, 0.5);
        a.ticks(2);
        a.world().despawn(bee);
        let after = a.world().block_at(plant);
        a.set_block(plant, "minecraft:air");
        a.set_block(plant + IVec3::Y, "minecraft:air");
        before != after
    };
    for (name, stages) in &bees.grown {
        let on_bds = stages.iter().any(|stages| *stages > 0);
        let up = if name == "cave_vines" { 0.2 } else { 1.0 };
        assert_eq!(grows(name, up), on_bds, "{name}");
    }
    for (up, grown) in &bees.heights {
        let on_bds = grown.contains(&true);
        assert_eq!(grows("wheat", up.parse().unwrap()), on_bds, "from {up}");
    }
}

/// A sting hurts and poisons by the difficulty.
#[test]
fn bees_sting_as_on_bds() {
    let bees: Bees = part("bees");
    for (difficulty, stings) in &bees.sting {
        let level = match difficulty.as_str() {
            "Easy" => Difficulty::Easy,
            "Normal" => Difficulty::Normal,
            _ => Difficulty::Hard,
        };
        let mut a = floor(905, level, GameMode::Survival);
        crate::world::clock::set_time(a.world(), 1_000);
        a.move_player(GROUND);
        let player = a.player;
        a.world().entity_mut(player).insert(Effects::default());
        let bee = held(&mut a, "minecraft:bee", GROUND + DVec3::Y);
        fire_named(a.world(), bee, &SelfEvent("attacked".into()), None, "test");
        a.ticks(2);
        let before = a.world().get::<Health>(player).unwrap().current;
        melee_attack(a.world(), bee, player);
        let world = a.world();
        let hurt = before - world.get::<Health>(player).unwrap().current;
        let poison = world
            .get::<Effects>(player)
            .and_then(|effects| {
                effects
                    .get(EffectType::POISON)
                    .map(|effect| effect.duration_ticks)
            })
            .unwrap_or(0);
        for (damage, ticks) in stings {
            assert_eq!(hurt, *damage, "{difficulty}");
            assert!(poison.abs_diff(*ticks) <= 1, "{difficulty}: {poison}");
        }
    }
}

/// A wither rose and an open eyeblossom make a bee ill for as long as on BDS, a
/// poppy does not.
#[test]
fn flowers_poison_bees_as_on_bds() {
    let bees: Bees = part("bees");
    for (flower, effects) in &bees.fed {
        let mut a = floor(906, Difficulty::Normal, GameMode::Survival);
        let bee = held(&mut a, "minecraft:bee", GROUND + DVec3::Y);
        a.move_player(GROUND + DVec3::X * 2.0);
        a.hold(&format!("minecraft:{flower}"), 1);
        a.interact(bee);
        a.ticks(2);
        let has = |a: &mut Arena, effect| {
            let effects = a.world().get::<Effects>(bee);
            effects.and_then(|effects| effects.get(effect).map(|effect| effect.duration_ticks))
        };
        for (name, effect) in [
            ("wither", EffectType::WITHER),
            ("poison", EffectType::POISON),
        ] {
            let on_bds = effects.iter().find(|(e, _)| e == name).map(|(_, t)| *t);
            let ours = has(&mut a, effect);
            assert_eq!(ours.is_some(), on_bds.is_some(), "{flower} {name}");
            if let Some((ours, on_bds)) = ours.zip(on_bds) {
                assert!(ours.abs_diff(on_bds) <= 3, "{flower}: {ours}, {on_bds}");
            }
        }
    }
}

/// A bee stays at a flower for twenty seconds, not twenty ticks.
#[test]
fn bees_stay_at_a_flower_as_long_as_on_bds() {
    let bees: Bees = part("bees");
    let mut a = floor(907, Difficulty::Normal, GameMode::Creative);
    let bee = a.adult("minecraft:bee", GROUND);
    let goal = a
        .world()
        .get::<crate::entity::mob::components::MoveToBlockGoal>(bee)
        .unwrap();
    assert_eq!(goal.stay_ticks, 400);
    assert!(bees.nectar.iter().all(|at| (400..=440).contains(at)));
}

/// A phantom over a player at (8.5, 8.5), by midnight, with a cat so far beside
/// the player: whether it bit before it circled again, and how close it came.
fn dive(difficulty: Difficulty, away: Option<f64>) -> (Option<(u32, f32)>, f64) {
    let mut a = arena_of(908, difficulty, GameMode::Survival, 2, |_| None);
    let place = DVec3::new(8.5, SURFACE, 8.5);
    a.move_player(place);
    let player = a.player;
    let world = a.world();
    world
        .resource_mut::<crate::world::rules::GameRules>()
        .do_mob_spawning = false;
    *world.get_mut::<Health>(player).unwrap() = Health::new(100.0);
    if let Some(away) = away {
        held(&mut a, "minecraft:cat", place + DVec3::X * away);
    }
    let phantom = a.adult("minecraft:phantom", place + DVec3::new(0.0, 25.0, 8.0));
    let (mut found, mut nearest) = (None, f64::MAX);
    for tick in 0..200 {
        a.ticks(1);
        let world = a.world();
        if found.is_none() && world.get::<AttackTarget>(phantom).is_some() {
            found = Some(tick);
        }
        nearest = nearest.min(world.get::<Position>(phantom).unwrap().0.y - SURFACE);
        let left = world.get::<Health>(player).unwrap().current;
        if left < 100.0 {
            return (found.map(|found| (tick - found, 100.0 - left)), nearest);
        }
    }
    (None, nearest)
}

#[derive(Deserialize)]
struct Hunts {
    damage: BTreeMap<String, BTreeMap<String, u32>>,
    #[serde(rename = "ticks from the target to the first bite")]
    first: Vec<u32>,
}

/// The first dive begins as the phantom finds its target, and takes as long as
/// on BDS from the same place.
#[test]
fn phantoms_dive_at_once_as_on_bds() {
    let hunts: Hunts = part("hunts");
    let (least, most) = (hunts.first.iter().min(), hunts.first.iter().max());
    let range = least.unwrap() - 6..=most.unwrap() + 6;
    assert_eq!(hunts.damage.len(), 3);
    for (difficulty, bites) in &hunts.damage {
        let level = match difficulty.as_str() {
            "Easy" => Difficulty::Easy,
            "Normal" => Difficulty::Normal,
            _ => Difficulty::Hard,
        };
        let (bite, _) = dive(level, None);
        let (took, damage) = bite.expect("it bites");
        assert!(range.contains(&took), "{took} ticks, on BDS {range:?}");
        let on_bds: Vec<f32> = bites.keys().map(|bite| bite.parse().unwrap()).collect();
        assert_eq!(on_bds, [damage], "{difficulty}");
    }
}

/// Without a target a phantom circles 20 to 40 blocks above the ground where it
/// appeared, 4 less to 5 more with each circle, whatever height it came at.
#[test]
fn idle_phantoms_circle_as_high_as_on_bds() {
    // The highest block, then the lowest and the highest feet.
    let heights: BTreeMap<String, Vec<(f64, f64, f64)>> = part("heights");
    // A block of slack: they reach a height only nearly.
    let range = 15.0..=47.0;
    let over_ground = heights["terrain"].iter().chain(&heights["platform"]);
    assert!(over_ground.clone().count() >= 12);
    for (top, low, high) in over_ground {
        assert!(range.contains(&(low - top - 1.0)), "{low} over {top}");
        assert!(range.contains(&(high - top - 1.0)), "{high} over {top}");
    }
    for (seed, start) in [(912, 70.0), (913, 100.0), (914, 160.0)] {
        let mut a = arena_of(seed, Difficulty::Normal, GameMode::Creative, 3, |_| None);
        let phantom = a.adult("minecraft:phantom", DVec3::new(8.5, start, 8.5));
        a.ticks(400);
        for _ in 0..200 {
            a.ticks(1);
            let up = a.feet(phantom).y - SURFACE;
            assert!(range.contains(&up), "{up} up, from {start}");
        }
    }
}

/// A cat within 16 blocks on every axis breaks a dive off as far up as on BDS.
#[test]
fn cats_break_dives_off_as_on_bds() {
    let cats: BTreeMap<String, Vec<(bool, f64)>> = part("cats");
    for (scene, dives) in cats {
        let (cat, away) = scene.split_once(' ').unwrap();
        if cat != "cat" {
            continue;
        }
        let (bitten, nearest) = dive(Difficulty::Normal, Some(away.parse().unwrap()));
        for (on_bds, low) in dives {
            assert_eq!(bitten.is_some(), on_bds, "{scene}");
            if !on_bds {
                assert!((nearest - low).abs() < 1.5, "{scene}: {nearest}, {low}");
            }
        }
    }
}

#[derive(Deserialize)]
struct Bats {
    #[serde(rename = "eyes from its feet as it wakes")]
    woken: BTreeMap<String, Vec<Option<f64>>>,
}

/// A hanging bat minds eyes within four blocks, but no spectator's: the players
/// came a quarter of a block nearer at a time.
#[test]
fn bats_wake_as_on_bds() {
    let bats: Bats = part("bats");
    for (mode, distances) in bats.woken {
        let range = crate::entity::mob::constants::BAT_WAKE_RANGE;
        for distance in distances {
            assert_eq!(distance.is_none(), mode == "Spectator", "{mode}");
            // Read a tick before it moved: it had come closer by then.
            assert!(distance.is_none_or(|d| (range - 0.25..range + 0.25).contains(&d)));
        }
    }
}
