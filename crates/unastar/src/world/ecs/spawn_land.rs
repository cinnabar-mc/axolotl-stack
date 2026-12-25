//! The land around spawn points: it stays loaded while its player is online, wherever
//! that player is, and does not tick (BDS 1.26.51,
//! `unastar-data/data/measured/loaded_chunks.json`).
//!
//! - The [`ASKED`] chunks around the point are loaded although nobody was ever there.
//! - A chunk within [`REACH`] of it that was loaded for whatever reason stays. So what
//!   nobody visited costs no more than the 15 chunks that are asked for.
//! - The point is the player's own, by `/spawnpoint`, a bed or a respawn anchor, in the
//!   dimension it is in; for a player without one it is the world's. A world spawn that is
//!   nobody's keeps nothing.
//! - A point that moves takes its land along at once. One that is cleared leaves it where
//!   it was; what else then counts as the player's point was not measured.
//! - It goes with its player. With nobody online nothing is loaded.
//!
//! What ticks is not decided here (`update_chunk_ticking`): players near and ticking areas.

use std::collections::{BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::{ChunkManager, world_to_chunk_coords};
use crate::dimension::travel::respawn_dimension;
use crate::dimension::{Dimension, home, worlds};
use crate::entity::components::Player;
use crate::entity::player_life::respawn::{PlayerSpawnPoint, WorldSpawn};

type Column = (i32, i32);

/// The chunks loaded around a point nobody visited: this many to the east and west, and
/// to the north and south. Measured with the point in the middle of its chunk.
const ASKED: (i32, i32) = (1, 2);
/// How many chunks from the point's own, along both axes, a loaded chunk stays.
const REACH: i32 = 8;
/// The side of the squares the points are sorted into, in chunks, as a power of two.
const CELL: u32 = 4;

/// Where the land of a player is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnLand {
    dimension: Dimension,
    /// The chunk the point is in.
    chunk: Column,
    /// It is the player's own point, not the world's.
    is_own: bool,
}

impl SpawnLand {
    pub fn dimension(&self) -> Dimension {
        self.dimension
    }
}

/// The land of one dimension.
#[derive(Debug, Default)]
pub struct KeptLand {
    points: BTreeSet<Column>,
    asked: BTreeSet<Column>,
    /// The points whose land reaches into each square of chunks, so that asking for one
    /// chunk does not go through the points of all players.
    near: HashMap<Column, Vec<Column>>,
}

impl KeptLand {
    fn around(points: BTreeSet<Column>) -> Self {
        let mut land = Self::default();
        for &(x, z) in &points {
            let (wide, long) = ASKED;
            let columns = (-wide..=wide).flat_map(|dx| (-long..=long).map(move |dz| (dx, dz)));
            land.asked.extend(columns.map(|(dx, dz)| (x + dx, z + dz)));
            for cell_x in (x - REACH) >> CELL..=(x + REACH) >> CELL {
                for cell_z in (z - REACH) >> CELL..=(z + REACH) >> CELL {
                    land.near.entry((cell_x, cell_z)).or_default().push((x, z));
                }
            }
        }
        land.points = points;
        land
    }

    /// The chunks that are loaded for it.
    pub fn asked(&self) -> &BTreeSet<Column> {
        &self.asked
    }

    /// Whether the chunk at `(x, z)` stays, if it is loaded.
    pub fn holds(&self, (x, z): Column) -> bool {
        let near = self.near.get(&(x >> CELL, z >> CELL));
        near.is_some_and(|points| {
            let mut points = points.iter();
            points.any(|point| (x - point.0).abs().max((z - point.1).abs()) <= REACH)
        })
    }
}

fn chunk_of(position: DVec3) -> Column {
    let block = position.floor().as_ivec3();
    world_to_chunk_coords(block.x, block.z)
}

/// Where the land of `player` is by now.
fn land_of(world: &World, player: Entity) -> Option<SpawnLand> {
    let before = world.get::<SpawnLand>(player).copied();
    if let Some(point) = world.get::<PlayerSpawnPoint>(player) {
        return Some(SpawnLand {
            dimension: respawn_dimension(world, player),
            chunk: chunk_of(point.position),
            is_own: true,
        });
    }
    if before.is_some_and(|before| before.is_own) {
        return before;
    }
    let spawn = world.get_resource::<WorldSpawn>()?;
    Some(SpawnLand {
        dimension: home(world),
        chunk: chunk_of(spawn.0),
        is_own: false,
    })
}

/// System (exclusive), before the chunks are loaded and unloaded: keeps the land of the
/// players of every dimension that lies in this one.
pub fn keep_spawn_land(world: &mut World, players: &mut QueryState<Entity, With<Player>>) {
    let here: Vec<Entity> = players.iter(world).collect();
    for player in here {
        let land = land_of(world, player);
        if let Some(land) = land.filter(|land| world.get(player) != Some(land)) {
            world.entity_mut(player).insert(land);
        }
    }
    let dimension = Dimension::of(world);
    let points: BTreeSet<Column> = lands(world)
        .filter(|land| land.dimension == dimension)
        .map(|land| land.chunk)
        .collect();
    let Some(mut manager) = world.get_resource_mut::<ChunkManager>() else {
        return;
    };
    if manager.spawn_land().points != points {
        manager.set_spawn_land(KeptLand::around(points));
    }
}

/// The land of every player who is online, in whichever dimension.
pub fn lands(world: &World) -> impl Iterator<Item = SpawnLand> {
    worlds(world).flat_map(|world| {
        let lands = world.try_query::<&SpawnLand>();
        let lands: Vec<SpawnLand> = lands
            .map(|mut lands| lands.iter(world).copied().collect())
            .unwrap_or_default();
        lands
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_land_of_a_point_is_a_box_and_only_its_middle_is_asked_for() {
        let land = KeptLand::around(BTreeSet::from([(-3, 100), (500, -20)]));
        assert_eq!(land.asked().len(), 30);
        assert!(land.asked().contains(&(-4, 98)) && land.asked().contains(&(501, -18)));
        assert!(!land.asked().contains(&(-5, 100)) && !land.asked().contains(&(500, -23)));
        for (x, z) in [(-3, 100), (500, -20)] {
            for dx in -20..=20 {
                for dz in -20..=20 {
                    let inside = dx.abs().max(dz.abs()) <= REACH;
                    assert_eq!(land.holds((x + dx, z + dz)), inside, "{dx} {dz}");
                }
            }
        }
        assert!(!KeptLand::default().holds((0, 0)));
    }
}
