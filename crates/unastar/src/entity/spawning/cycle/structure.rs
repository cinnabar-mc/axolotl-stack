//! What spawns because of a generated structure: a fortress's blazes and wither
//! skeletons.
//!
//! When a chunk's turn to spawn comes, the structures it knows
//! (`world::known_structures`) get an attempt of their own after the biome's: a
//! random column of the chunk, every floor of it whose air is in a piece of the
//! structure, and one cluster at each, drawn from the structure's rules
//! (`unastar_data::structure_spawns`). Conditions, caps and the mobs' own checks are
//! those of any other spawn. That the attempt is as frequent as the biome's is
//! provisional.
//!
//! A chunk without such a structure costs a look at its short list.

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::{Conditions, MAX_Y, Pool, Tick, material, random_int, spawn_cluster};
use crate::entity::mob::constants::{MATERIAL_LAVA, MATERIAL_WATER};
use crate::entity::spawning::position::find_spawn_block;
use crate::entity::spawning::rules::{NaturalSpawnRules, SpawnEntry};
use crate::world::ecs::{ChunkData, ChunkManager};
use crate::world::known_structures::BlockBox;

pub(super) fn spawn_in_chunk(
    world: &mut World,
    rules: &NaturalSpawnRules,
    tick: &Tick,
    (cx, cz): (i32, i32),
) {
    let Some(pieces) = pieces(world, rules, (cx, cz)) else {
        return;
    };
    let x = cx * 16 + random_int(world, 16);
    let z = cz * 16 + random_int(world, 16);
    let over = |piece: &BlockBox| {
        (piece.min.x..=piece.max.x).contains(&x) && (piece.min.z..=piece.max.z).contains(&z)
    };
    let pieces: Vec<_> = pieces
        .into_iter()
        .filter(|(piece, _)| over(piece))
        .collect();
    if pieces.is_empty() {
        return;
    }
    let mut pos = IVec3::new(x, MAX_Y, z);
    while find_spawn_block(world, &tick.blocks, &mut pos, false) {
        let feet = pos + IVec3::Y;
        let Some(&(_, entries)) = pieces.iter().find(|(piece, _)| piece.contains(feet)) else {
            continue;
        };
        let above = material(world, &tick.blocks, feet);
        let conditions = Conditions {
            surface: false,
            water: above == MATERIAL_WATER,
            lava: above == MATERIAL_LAVA,
            underground: true,
            brightness: 0,
            weather_brightness: 0,
            pos,
        };
        spawn_cluster(world, rules, tick, conditions, Pool::Structure(entries));
    }
}

/// The pieces in a chunk of the structures something spawns in, and what does.
fn pieces<'r>(
    world: &World,
    rules: &'r NaturalSpawnRules,
    (cx, cz): (i32, i32),
) -> Option<Vec<(BlockBox, &'r [SpawnEntry])>> {
    let chunk = world.resource::<ChunkManager>().get_by_coords(cx, cz)?;
    let known = world.get::<ChunkData>(chunk)?.inner.known_structures()?;
    let pieces: Vec<_> = known
        .iter()
        .filter_map(|structure| Some((structure, rules.structures.get(&structure.name)?)))
        .flat_map(|(structure, entries)| {
            let pieces = structure.pieces.iter();
            pieces.map(|piece| (*piece, entries.as_slice()))
        })
        .collect();
    (!pieces.is_empty()).then_some(pieces)
}
