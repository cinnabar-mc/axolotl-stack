//! Spawn rules with a `minecraft:delay_filter`: the pillager patrols.
//!
//! Such an entry is not drawn for a chunk. It has a clock: every `min` to `max`
//! seconds of play one attempt is made, which goes on with the `spawn_chance`.
//! The attempt picks a player and tries columns around it within the entry's
//! `distance_filter`; the first whose surface, light and biome suit the entry
//! gets the herd. A patrol is a captain with one to four followers
//! (`mob::ai::patrol`): the herd's events make them that.
//!
//! `mob_event_filter` names the `/mobevent` switch that must be on. A player in
//! or near a village (`player_in_village_filter`) keeps the entry farther away.
//!
//! The clocks are not saved: no record of the 34 worlds of BDS 1.26.51 looked through is
//! one for them.
//!
//! Provisional, no capture has a patrol: the clocks run only while somebody
//! plays, and how the place is found. That a village pushes
//! the ring outwards by as much as it asks for is the Minecraft Wiki's account
//! ("more than 48 blocks away if the player is in a village"), and so is that
//! no patrol comes on Peaceful, which the rule for easy worlds does not say.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::cycle::{
    Tick, biome_at, can_spawn_in_conditions, draw_herd, draw_size, dry_surface, hosts, random_int,
    spawn_herd,
};
use super::rules::{Category, Delay, NaturalSpawnRules, SpawnEntry};
use crate::command::exec::MobEvents;
use crate::entity::mob::village::settlement::Villages;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::world::rules::{Difficulty, GameRules};

/// Random columns tried in one attempt.
const COLUMNS: usize = 10;

/// Ticks until the next attempt of each entry of
/// [`NaturalSpawnRules::delayed`]; the first comes after the shortest delay.
#[derive(Resource, Debug, Default)]
pub struct DelayClocks(pub Vec<Option<u32>>);

/// System (exclusive, `EntityLogicSet`): run the clocks and the attempts that
/// are due.
pub fn spawn_delayed(world: &mut World) {
    if !world.contains_resource::<NaturalSpawnRules>()
        || !world.resource::<GameRules>().do_mob_spawning
    {
        return;
    }
    world.resource_scope(|world, rules: Mut<NaturalSpawnRules>| {
        let mut clocks = std::mem::take(&mut world.get_resource_or_init::<DelayClocks>().0);
        clocks.resize(rules.delayed.len(), None);
        let players = hosts(world);
        if !players.is_empty() {
            run(world, &rules, &mut clocks, &players);
        }
        world.resource_mut::<DelayClocks>().0 = clocks;
    });
}

fn run(
    world: &mut World,
    rules: &NaturalSpawnRules,
    clocks: &mut [Option<u32>],
    players: &[DVec3],
) {
    for (index, clock) in clocks.iter_mut().enumerate() {
        let entry = &rules.entries[rules.delayed[index].0];
        let Some(delay) = entry.delay else {
            continue;
        };
        let Delay {
            ticks: (least, most),
            chance,
        } = delay;
        let left = clock.get_or_insert(least);
        if *left > 0 {
            *left -= 1;
            continue;
        }
        let random = &mut world.resource_mut::<EntityRandom>().0;
        *left = random.gen_range(least..=most);
        if random.gen_range(0..100) < chance {
            attempt(world, rules, index, players);
        }
    }
}

/// Whether the player whose eyes are at `eyes` counts as in a village for
/// `entry`; then the blocks it is kept away.
fn kept_away(world: &World, entry: &SpawnEntry, eyes: DVec3) -> Option<i32> {
    let filter = entry.in_village?;
    let feet = (eyes - DVec3::Y * PLAYER_EYE_HEIGHT).floor().as_ivec3();
    let near = world
        .get_resource::<Villages>()
        .is_some_and(|villages| villages.is_near(feet, filter.tolerance));
    near.then_some(filter.distance)
}

fn attempt(world: &mut World, rules: &NaturalSpawnRules, index: usize, players: &[DVec3]) {
    let (entry, biomes) = &rules.delayed[index];
    let entry = &rules.entries[*entry];
    let events = world
        .get_resource::<MobEvents>()
        .copied()
        .unwrap_or_default();
    let peaceful = world.resource::<Difficulty>() == &Difficulty::Peaceful;
    if entry.blocked.is_some()
        || (peaceful && entry.category == Some(Category::Pillager))
        || entry
            .mob_event
            .as_ref()
            .is_some_and(|event| !events.allows(event))
    {
        return;
    }
    let mut tick = Tick::new(world, players.to_vec());
    let host = players[random_int(world, players.len() as i32) as usize];
    let (mut least, mut most) = entry.distance;
    if let Some(distance) = kept_away(world, entry, host) {
        most += (distance - least).max(0);
        least = least.max(distance);
    }
    for _ in 0..COLUMNS {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let angle = random.gen_range(0.0..std::f64::consts::TAU);
        let distance = random.gen_range(f64::from(least)..=f64::from(most.max(least)));
        let at = host + DVec3::new(angle.cos(), 0.0, angle.sin()) * distance;
        let (x, z) = (at.x.floor() as i32, at.z.floor() as i32);
        let Some(conditions) = dry_surface(world, &tick, x, z) else {
            continue;
        };
        let suits = can_spawn_in_conditions(entry, &conditions, &tick)
            && biome_at(world, conditions.pos).is_some_and(|biome| biomes.contains(&biome));
        let place = conditions.pos.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
        let crowded = tick
            .players
            .iter()
            .any(|player| player.distance(place) < f64::from(entry.distance.0));
        if !suits || crowded {
            continue;
        }
        let herd = draw_herd(world, entry);
        let count = draw_size(world, &herd);
        if spawn_herd(world, rules, &mut tick, entry, (&herd, count), &conditions) {
            return;
        }
    }
}
