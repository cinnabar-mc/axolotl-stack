//! What a piston moves out of its way in the running server, against BDS
//! 1.26.51 (`measured/pistons/pistons_fliers.json`): a pig, to the head's edge,
//! and never a vex, which passes through blocks. The table's bats fly off on
//! their own and are not compared.

use glam::{DVec3, IVec3};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::entity::components::{PhysicsBody, Position};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::{GameServer, ServerConfig};
use crate::world::chunk::{Chunk, blocks};
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition};

#[derive(Deserialize)]
struct Table {
    rows: Vec<Row>,
}

/// `[[actor, "free" or "pushed", trial], witness, steps, trace, items, actors]`.
type Row = (
    (String, String, u32),
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    Vec<(u64, Vec<Actor>)>,
);

/// `[id, type, dx, dy, dz, vx, vy, vz, health]`, relative to the cell.
type Actor = (
    IgnoredAny,
    IgnoredAny,
    f64,
    f64,
    f64,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
);

/// The read by which the piston set off at tick 10 stands extended.
const EXTENDED: u64 = 14;
/// The piston at x 1 extends its head over x 2 to 3, where the actor stands.
const CELL: IVec3 = IVec3::new(4, 64, 8);
const ACTOR: DVec3 = DVec3::new(2.5, 0.0, 0.5);

/// How far along x BDS left `kind` in each of its trials.
fn bds(rows: &[Row], kind: &str) -> Vec<f64> {
    rows.iter()
        .filter(|(name, ..)| name.0 == kind && name.1 == "pushed")
        .map(|(.., actors)| {
            let (_, seen) = actors
                .iter()
                .rfind(|(tick, seen)| *tick <= EXTENDED && !seen.is_empty())
                .expect("the actor was seen");
            seen[0].2
        })
        .collect()
}

/// How far along x ours leaves `kind`, which does nothing of its own.
fn ours(kind: &str) -> f64 {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    let mut column = Chunk::new(0, 0);
    for x in 0..16 {
        for z in 0..16 {
            column.set_block(x, 63, z, *blocks::STONE);
        }
    }
    let chunk = world.spawn(ChunkData::new(column)).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(0, 0), chunk);
    let registry = BlockRegistry::vanilla();
    let piston = registry.get_by_name("minecraft:piston").unwrap();
    let piston = piston
        .with_state_value(
            piston.default_state_id,
            "facing_direction",
            StateValue::Int(4),
        )
        .unwrap();
    set_block(world, CELL + IVec3::X, piston, false);
    for _ in 0..10 {
        server.tick();
    }
    let world = server.ecs.world_mut();
    let identifier = format!("minecraft:{kind}");
    let actor = loop {
        let feet = CELL.as_dvec3() + ACTOR;
        let actor = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Spawned).unwrap();
        crate::entity::definition::apply_pending_definitions(world);
        // No baby pig: it is half as wide.
        if kind != "pig" || world.get::<PhysicsBody>(actor).unwrap().width > 0.8 {
            break actor;
        }
        world.despawn(actor);
    };
    world.entity_mut(actor).remove::<MobBrain>();
    let power = registry
        .default_state_id_by_name("minecraft:redstone_block")
        .unwrap();
    set_block(world, CELL, power, false);
    for _ in 0..12 {
        server.tick();
    }
    server.ecs.world().get::<Position>(actor).unwrap().0.x - f64::from(CELL.x)
}

#[test]
fn a_piston_moves_a_pig_and_never_a_vex_like_bds() {
    let table: Table = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/pistons/pistons_fliers.json"
    )))
    .unwrap();
    let pigs = bds(&table.rows, "pig");
    assert_eq!(pigs.len(), 8);
    let pig = ours("pig");
    assert!(
        pigs.iter().all(|bds| (bds - pig).abs() < 0.01),
        "BDS {pigs:?}, ours {pig}"
    );
    // A pushed vex would stand at 3.2; BDS's only fly about, within 0.2.
    let vexes = bds(&table.rows, "vex");
    assert_eq!(vexes.len(), 8);
    assert!(vexes.iter().all(|x| (x - ACTOR.x).abs() < 0.2), "{vexes:?}");
    let vex = ours("vex");
    assert!((vex - ACTOR.x).abs() < 0.2, "ours was moved to {vex}");
}
