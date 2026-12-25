//! Where crops grow and grass spreads by the light there, replayed against
//! BDS 1.26.51 (`crates/unastar-data/data/measured/light/`) in the live world:
//! by block light in sealed cells, and under the open sky by the hour.

use bevy_ecs::prelude::World;
use glam::IVec3;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;

use super::{Live, random_tick};
use crate::command::exec::test_support::Harness;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::blocks::write_block;
use crate::world::rules::GameRules;

/// Random ticks a block gets: at one try in 45 a cell, four tries a tick,
/// some 35 for each cell beside a grass block.
const TICKS: u32 = 400;
const GRASS: IVec3 = IVec3::new(8, 64, 8);

fn id(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(&format!("minecraft:{name}"))
        .expect(name)
}

fn put(world: &mut World, pos: IVec3, name: &str) {
    write_block(world, pos, id(name), false);
}

fn is(world: &World, pos: IVec3, name: &str) -> bool {
    world.block_at(pos) == Some(id(name))
}

fn tick(world: &mut World, pos: IVec3) {
    let mut rng = StdRng::seed_from_u64(9);
    for _ in 0..TICKS {
        let state = world.block_at(pos).expect("a loaded chunk");
        random_tick(&mut Live(world), pos, state, &mut rng);
    }
}

#[derive(Deserialize)]
struct Table<R> {
    rows: Vec<R>,
}

/// The cell with the light block, its level, the grass blocks at the end, the
/// dirt blocks at the end.
type GrassRow = (String, u8, Vec<String>, Vec<String>);

/// Two cells sealed in stone, one over a grass block and one over the dirt
/// beside it: the dirt turns when the grass's cell has a light of 9, however
/// dark its own is, and the grass never dies.
#[test]
fn grass_spreads_by_the_light_over_it_like_bds() {
    let table: Table<GrassRow> = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/light/grass.json"
    ))
    .unwrap();
    assert_eq!(table.rows.len(), 15);
    let dirt = GRASS + IVec3::X;
    for (holder, level, grass, turned) in table.rows {
        let mut h = Harness::new();
        let world = h.world();
        for x in -2..=3 {
            for y in -4..=3 {
                for z in -2..=2 {
                    put(world, GRASS + IVec3::new(x, y, z), "stone");
                }
            }
        }
        put(world, GRASS, "grass_block");
        put(world, dirt, "dirt");
        let (lit, other) = match holder.as_str() {
            "grass" => (GRASS, dirt),
            "dirt" => (dirt, GRASS),
            other => panic!("{other}"),
        };
        put(world, other + IVec3::Y, "air");
        put(world, lit + IVec3::Y, &format!("light_block_{level}"));
        tick(world, GRASS);
        assert!(grass.iter().all(|block| block == "grass_block"));
        assert!(is(world, GRASS, "grass_block"), "{holder} {level}");
        let bds = turned.iter().all(|block| block == "grass_block");
        assert_eq!(is(world, dirt, "grass_block"), bds, "{holder} {level}");
    }
}

/// The time of day, a light block near or not, the growth of each wheat, how
/// many of the three dirt blocks beside each grass block turned.
type OpenRow = (i64, String, Vec<u8>, Vec<usize>);

/// Under the open sky wheat grows and grass spreads until dusk, and at night
/// only beside a light.
#[test]
fn dusk_stops_crops_and_grass_like_bds() {
    let table: Table<OpenRow> = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/light/open.json"
    ))
    .unwrap();
    assert_eq!(table.rows.len(), 6);
    let wheat = GRASS + IVec3::new(4, 1, 0);
    let beside = [IVec3::X, IVec3::Z, IVec3::NEG_X];
    for (time, light, growth, spread) in table.rows {
        let mut h = Harness::new();
        let world = h.world();
        world.resource_mut::<GameRules>().do_daylight_cycle = false;
        crate::world::clock::set_time(world, time);
        put(world, GRASS, "grass_block");
        for side in beside {
            put(world, GRASS + side, "dirt");
        }
        put(world, wheat - IVec3::Y, "farmland");
        put(world, wheat, "wheat");
        if light == "lit" {
            put(world, GRASS + IVec3::Y * 2, "light_block_15");
            put(world, wheat + IVec3::Y, "light_block_15");
        }
        tick(world, GRASS);
        tick(world, wheat);
        let turned = beside
            .iter()
            .filter(|&&side| is(world, GRASS + side, "grass_block"))
            .count();
        assert!(
            spread.iter().all(|&n| n == turned),
            "{time} {light}: {turned}"
        );
        let grew = !is(world, wheat, "wheat");
        assert!(
            growth.iter().all(|&n| (n > 0) == grew),
            "{time} {light}: {grew}"
        );
    }
}
