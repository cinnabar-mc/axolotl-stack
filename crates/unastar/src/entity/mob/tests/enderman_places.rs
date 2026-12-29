//! Where the enderman stands decides how often it teleports by itself and
//! whether the weather hurts it, replayed against BDS 1.26.51
//! (`testdata/bds-1.26.51-enderman-more.json`).

use bevy_ecs::prelude::Entity;
use glam::{DVec3, IVec3};
use serde::Deserialize;

use super::enderman::{ENDERMAN, freeze, same_poisson_rate};
use super::facets::{Arena, floor};
use crate::entity::components::{GameMode, Position};
use crate::entity::mob::state::LastHurt;
use crate::world::ecs::ChunkData;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::weather::{Weather, WeatherState, set_weather};

#[derive(Deserialize)]
struct Fixture {
    rows: Vec<Row>,
}

/// The rows these tests use; the others are replayed by `enderman`'s rules.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Row {
    /// Teleports over the ticks it stood on its spot.
    Rate {
        time: String,
        roof: bool,
        lit: bool,
        ticks: u32,
        teleports: usize,
    },
    /// Hurts over the ticks it stood on its spot, `/weather rain`.
    Climate { case: String, hurts: u32 },
    #[serde(other)]
    Other,
}

fn rows() -> Vec<Row> {
    let fixture: Fixture =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-enderman-more.json")).unwrap();
    fixture.rows
}

/// Ticks per case: more than BDS's, so that the comparison is as sharp as its
/// counts allow.
const TICKS: u32 = 6_000;

/// How often a frozen enderman leaves its spot on the capture's platform.
fn teleports(noon: bool, roof: bool, lit: bool) -> usize {
    let mut a = floor(61, Difficulty::Normal, GameMode::Creative);
    // The platform, the lamps three over its feet and the roof six over them.
    for (y, name, there) in [
        (79, "minecraft:stone", true),
        (83, "minecraft:light_block_15", lit),
        (86, "minecraft:stone", roof),
    ] {
        for x in (-8..=24).filter(|_| there) {
            for z in -8..=24 {
                a.set_block(IVec3::new(x, y, z), name);
            }
        }
    }
    let mut rules = a.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.do_daylight_cycle = false;
    crate::world::clock::set_time(a.world(), if noon { 6_000 } else { 18_000 });
    let home = DVec3::new(8.5, 80.0, 8.5);
    a.move_player(DVec3::new(8.5, 64.0, -0.5));
    let mob = a.adult(ENDERMAN, home);
    freeze(&mut a, mob);
    let mut count = 0;
    for _ in 0..TICKS {
        a.world().get_mut::<Position>(mob).unwrap().0 = home;
        a.ticks(1);
        a.packets();
        count += usize::from(a.feet(mob).distance(home) > 1.0);
    }
    count
}

fn compare_rates(noon: bool) {
    let mut cases = 0;
    for row in rows() {
        let Row::Rate {
            time,
            roof,
            lit,
            ticks,
            teleports: bds,
        } = row
        else {
            continue;
        };
        if (time == "noon") != noon {
            continue;
        }
        let ours = teleports(noon, roof, lit);
        assert!(
            same_poisson_rate((ours, TICKS), (bds, ticks), 3.0),
            "{time}, roof {roof}, lit {lit}: ours {ours} in {TICKS} ticks, BDS {bds} in {ticks}"
        );
        cases += 1;
    }
    assert_eq!(cases, 4);
}

#[test]
fn at_noon_an_enderman_teleports_as_often_as_on_bds() {
    compare_rates(true);
}

/// Light blocks count at midnight, and a bright room stops the roll.
#[test]
fn at_midnight_an_enderman_teleports_as_often_as_on_bds() {
    compare_rates(false);
}

/// Every loaded column gets `biome`, and it rains.
fn rain_in(biome: &str) -> (Arena, Entity) {
    let mut a = floor(62, Difficulty::Normal, GameMode::Creative);
    let id = unastar_data::biomes::get(biome).expect(biome).id;
    let world = a.world();
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        chunk.inner.set_biome(id);
    }
    set_weather(world, Weather::lasting(WeatherState::Rain, 10_000));
    a.ticks(20);
    let mob = a.adult(ENDERMAN, DVec3::new(8.5, 64.0, 8.5));
    freeze(&mut a, mob);
    (a, mob)
}

/// Rain hurts the enderman; a desert keeps it dry. That snowfall did on BDS
/// 1.26.51 is over with 1.26.71 (`super::measured_golems`).
#[test]
fn rain_hurts_an_enderman_and_a_desert_does_not_as_on_bds() {
    let mut cases = 0;
    for row in rows() {
        let Row::Climate { case, hurts } = row else {
            continue;
        };
        let (mut a, mob) = rain_in(&format!("minecraft:{case}"));
        a.ticks(40);
        let hurt = a.world().get::<LastHurt>(mob).is_some();
        assert_eq!(hurt, hurts > 0 && case != "ice_plains", "{case}");
        cases += 1;
    }
    assert_eq!(cases, 3);
}
