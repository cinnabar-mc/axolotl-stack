//! What spawns because of a generated structure: a fortress's blazes and wither
//! skeletons.
//!
//! When a chunk's turn to spawn comes, the structures it knows
//! (`world::known_structures`) get an attempt of their own after the biome's: one of
//! their pieces, cut to the chunk, the column in the middle of it, and at every floor
//! of that column inside the piece one cluster, drawn from the structure's rules
//! (`unastar_data::structure_spawns`). So a fortress has a few places where its mobs
//! come, whatever the block there, as on BDS 1.26.51
//! (docs/research/dimensions-bds-1.26.51.md, "Where a fortress's mobs come").
//! Conditions, caps and the mobs' own checks are those of any other spawn.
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
    tick: &mut Tick,
    (cx, cz): (i32, i32),
) {
    let Some(pieces) = pieces(world, rules, (cx, cz)) else {
        return;
    };
    let drawn = random_int(world, pieces.len() as i32) as usize;
    let (piece, entries) = pieces[drawn];
    let (x, z) = middle(&piece);
    let mut pos = IVec3::new(x, MAX_Y, z);
    while find_spawn_block(world, &tick.blocks, &mut pos, false) {
        let feet = pos + IVec3::Y;
        if !piece.contains(feet) {
            continue;
        }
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

/// The column in the middle of `piece`, the greater of two middle blocks.
fn middle(piece: &BlockBox) -> (i32, i32) {
    let middle = |min: i32, max: i32| (min + max + 1).div_euclid(2);
    (
        middle(piece.min.x, piece.max.x),
        middle(piece.min.z, piece.max.z),
    )
}

/// The pieces of the structures something spawns in, cut to the chunk, and what does.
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
            pieces.map(|piece| (piece.cut_to((cx, cz)), entries.as_slice()))
        })
        .collect();
    (!pieces.is_empty()).then_some(pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Recording {
        chunks: Vec<Chunk>,
    }

    #[derive(serde::Deserialize)]
    struct Chunk {
        chunk: (i32, i32),
        pieces: Vec<[i32; 6]>,
        /// x, y, z and how many mobs appeared there.
        spots: Vec<[i32; 4]>,
    }

    /// Where BDS's blazes and wither skeletons appeared in a real fortress: in the
    /// middle of a piece as it is cut to the chunk, on a floor inside the piece. Two
    /// of 214 stood a block beside it.
    #[test]
    fn a_fortress_spawns_in_the_middle_of_its_pieces() {
        let recording = include_str!("../testdata/bds-fortress-spots.json");
        let recording: Recording = serde_json::from_str(recording).unwrap();
        let (mut all, mut beside) = (0, 0);
        for Chunk {
            chunk,
            pieces,
            spots,
        } in recording.chunks
        {
            let pieces = pieces.iter().map(|&[x0, y0, z0, x1, y1, z1]| BlockBox {
                min: IVec3::new(x0, y0, z0),
                max: IVec3::new(x1, y1, z1),
            });
            let pieces: Vec<_> = pieces.collect();
            assert!(pieces.iter().all(|piece| piece.cut_to(chunk) == *piece));
            for [x, y, z, mobs] in spots {
                let spot = IVec3::new(x, y, z);
                let here = |piece: &BlockBox| middle(piece) == (x, z) && piece.contains(spot);
                all += mobs;
                beside += if pieces.iter().any(here) { 0 } else { mobs };
            }
        }
        assert_eq!((all, beside), (214, 2));
    }
}
