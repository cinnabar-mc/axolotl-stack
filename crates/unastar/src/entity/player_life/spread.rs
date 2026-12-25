//! The world spawn is a place, not a point: who comes back there without a
//! point of its own stands anywhere up to `spawnRadius` blocks from it.
//!
//! BDS 1.26.51 names the place in the ready-to-spawn `Respawn`: the middle of a
//! block, on the ground (`testdata/bds-1.26.51-respawn.json`, the deaths
//! without a point). How it draws it is not measured. Here each of some draws
//! takes a column of the square around the spawn, and the first that has solid
//! ground on top with room for a player is the place; without one it is the
//! spawn itself, which is also where `spawnRadius` 0 puts everybody.
//!
//! A respawn does not wait for the columns: they are asked for at the death, so
//! that they are there when the player has read the respawn screen, and draws in
//! others are lost.
//!
//! Nobody comes in on a border block or beyond one, seen straight from the spawn.
//!
//! Who joins for the first time stands around the spawn too. Its connection asks
//! before `StartGame` names the place, and [`answer_first_joins`] answers once the
//! columns are there. That BDS draws both alike is not measured; in a flat world it
//! draws no first place (`server::connect`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::game_rules::GameRuleValue;

use super::respawn::{PlayerSpawnPoint, WorldSpawn, feet_block, standing_in};
use crate::dimension::{Dimension, home};
use crate::entity::EntityRandom;
use crate::entity::systems::BlockSource;
use crate::server::game::nature::zones::border_between;
use crate::server::game::placement::placed_boxes;
use crate::world::ecs::{
    ChunkData, ChunkLoadConfig, ChunkManager, ColumnRequest, request_column, world_to_chunk_coords,
    world_to_local_coords,
};
use crate::world::rules::{FirstJoin, GameRules, StartGameWorldState};

/// The farthest a rule spreads players: 3 x 3 columns or so to load (a safety
/// limit; BDS's default is 10).
const MAX_RADIUS: i32 = 16;
const DRAWS: u32 = 32;
/// Ticks a first join waits for the columns at most; then it is drawn in those
/// that are there.
const MAX_WAIT: u32 = 40;

/// Where a dead player without a point of its own comes back, once drawn.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub(crate) struct SpreadSpawn(pub DVec3);

fn radius(world: &World) -> i32 {
    let rule = world
        .get_resource::<GameRules>()
        .and_then(|rules| rules.value("spawnRadius"));
    match rule {
        Some((_, GameRuleValue::Int(radius))) => radius.clamp(0, MAX_RADIUS),
        _ => 0,
    }
}

/// `player` died: ask for the columns it may come back in.
pub(super) fn prepare(world: &mut World, player: Entity) {
    let radius = radius(world);
    if radius == 0
        || world.get::<PlayerSpawnPoint>(player).is_some()
        || !world.contains_resource::<ChunkLoadConfig>()
    {
        return;
    }
    request_columns(world, radius);
}

/// Asks for the columns `radius` blocks around the world spawn; whether any is still on
/// its way. One that cannot be read is not waited for, nor does it end the wait.
fn request_columns(world: &mut World, radius: i32) -> bool {
    let spawn = feet_block(world.resource::<WorldSpawn>().0);
    let (low, high) = (
        world_to_chunk_coords(spawn.x - radius, spawn.z - radius),
        world_to_chunk_coords(spawn.x + radius, spawn.z + radius),
    );
    let mut loading = false;
    for x in low.0..=high.0 {
        for z in low.1..=high.1 {
            loading |= request_column(world, (x, z)) == ColumnRequest::Loading;
        }
    }
    loading
}

/// System (exclusive): tells those who join for the first time where they stand.
/// Without one it is a look at an empty list.
pub(crate) fn answer_first_joins(world: &mut World) {
    let Some(state) = world.get_resource::<StartGameWorldState>().cloned() else {
        return;
    };
    // The spawn is in the home dimension, which has a tick of its own.
    if Dimension::of(world) != home(world) {
        return;
    }
    let mut joins = state.take_first_joins();
    if joins.is_empty() {
        return;
    }
    let radius = radius(world);
    if radius == 0
        || !world.contains_resource::<WorldSpawn>()
        || !world.contains_resource::<ChunkLoadConfig>()
    {
        // Dropped: they stand at the spawn itself.
        return;
    }
    if request_columns(world, radius) {
        let waiting: Vec<FirstJoin> = joins
            .extract_if(.., |join| join.waited < MAX_WAIT)
            .map(|join| FirstJoin {
                waited: join.waited + 1,
                ..join
            })
            .collect();
        state.keep_first_joins(waiting);
    }
    for join in joins {
        if let Some(place) = place(world, radius) {
            // A connection that gave up meanwhile hears nothing.
            let _ = join.answer.send(place);
        }
    }
}

/// A place up to `radius` blocks from the world spawn where a player can stand.
fn place(world: &mut World, radius: i32) -> Option<DVec3> {
    let spawn = feet_block(world.resource::<WorldSpawn>().0);
    (0..DRAWS)
        .find_map(|_| {
            let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
            let mut across = || rng.gen_range(-radius..=radius);
            let (x, z) = (spawn.x + across(), spawn.z + across());
            ground(world, x, z).filter(|_| !border_between(world, (spawn.x, spawn.z), (x, z)))
        })
        .map(standing_in)
}

/// Draw the place `player` comes back at, if it has no point of its own.
pub(super) fn draw(world: &mut World, player: Entity) {
    world.entity_mut(player).remove::<SpreadSpawn>();
    let radius = radius(world);
    if radius == 0 || world.get::<PlayerSpawnPoint>(player).is_some() {
        return;
    }
    if let Some(place) = place(world, radius) {
        world.entity_mut(player).insert(SpreadSpawn(place));
    }
}

/// The open block on top of the column at `x`, `z`, if a player can stand there:
/// on a whole block, not in a liquid.
fn ground(world: &World, x: i32, z: i32) -> Option<IVec3> {
    let (cx, cz) = world_to_chunk_coords(x, z);
    let column = world
        .get_resource::<ChunkManager>()?
        .get_by_coords(cx, cz)?;
    let chunk = &world.get::<ChunkData>(column)?.inner;
    let (local_x, _, local_z) = world_to_local_coords(x, 0, z);
    let feet = IVec3::new(x, i32::from(chunk.height_map().at(local_x, local_z)), z);
    let open = |pos: IVec3| {
        world.block_at(pos).is_some_and(|state| {
            world.registry().liquid_state(state).is_none()
                && placed_boxes(world.registry(), pos, state).is_empty()
        })
    };
    let under = feet - IVec3::Y;
    let state = world.block_at(under)?;
    let whole = placed_boxes(world.registry(), under, state)
        .iter()
        .any(|solid| solid.max.y >= f64::from(feet.y));
    (whole && open(feet) && open(feet + IVec3::Y)).then_some(feet)
}
