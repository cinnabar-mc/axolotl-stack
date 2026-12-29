//! Fences, panes, stairs, walls and dust from worlds of older games.
//!
//! Since 1.26.50 the world says how these blocks meet those beside them (the arms of a
//! fence, the corner of stairs), and since 1.16 how a wall does; before, every client
//! worked it out. Redstone dust, fire and chorus plants say it since 1.26.60. A chunk saved by an older game has none of it. It is worked out when the
//! chunk is loaded, by the rules of a block that is placed; along the border of a chunk once
//! the chunk beside it is there, for which a note is saved with the chunk
//! (`storage::keys::KEY_UNSHAPED`).
//!
//! The chunk does not count as changed by it: reading a world writes nothing. BDS 1.26.51
//! does the same, over the border of two chunks too, and leaves what was saved, a wall's too
//! (`testdata/bds-old-chunks.json`, written by `tools/bds-sweep/old_chunks.py`).

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::block_update::shape::shaped;
use super::blocks::{block_at, queue_update};
use crate::registry::BlockRegistry;
use crate::registry::block::Unshaped;
use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager};

type Column = (i32, i32);

/// The blocks that wait for the chunk beside theirs.
#[derive(Resource, Debug, Default)]
pub(crate) struct WaitingShapes(HashMap<Column, Vec<IVec3>>);

/// System (exclusive): works out the blocks of the chunks that were loaded.
pub(crate) fn shape_old_blocks(
    world: &mut World,
    loaded: &mut QueryState<(Entity, &ChunkData), Added<ChunkData>>,
) {
    let new: Vec<(Entity, Column)> = loaded
        .iter(world)
        .map(|(chunk, data)| (chunk, (data.inner.x, data.inner.z)))
        .collect();
    if new.is_empty() {
        return;
    }
    let mut waiting = std::mem::take(&mut world.get_resource_or_init::<WaitingShapes>().0);
    if let Some(chunks) = world.get_resource::<ChunkManager>() {
        waiting.retain(|column, _| chunks.contains_coords(column.0, column.1));
    }
    let mut columns = HashSet::new();
    for &(chunk, (x, z)) in &new {
        columns.extend([(x, z), (x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)]);
        let old = world
            .get::<ChunkData>(chunk)
            .filter(|data| data.inner.unshaped().any())
            .map(|data| data.inner.unshaped_cells());
        if let Some(cells) = old {
            waiting.insert((x, z), cells);
        }
    }
    for column in columns {
        if let Some(cells) = waiting.remove(&column) {
            let left = shape(world, cells);
            note(world, column, left.is_empty());
            if !left.is_empty() {
                waiting.insert(column, left);
            }
        }
    }
    world.resource_mut::<WaitingShapes>().0 = waiting;
}

/// All blocks of `column` are worked out, or all but those at its border.
fn note(world: &mut World, column: Column, all: bool) {
    let chunks = world.get_resource::<ChunkManager>();
    let chunk = chunks.and_then(|chunks| chunks.get_by_coords(column.0, column.1));
    if let Some(mut data) = chunk.and_then(|chunk| world.get_mut::<ChunkData>(chunk)) {
        data.inner.note_shaped(all);
    }
}

/// Shapes the blocks at `cells`, and returns those beside a chunk that is not loaded.
fn shape(world: &mut World, cells: Vec<IVec3>) -> Vec<IVec3> {
    let beside = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
    let (ready, left): (Vec<IVec3>, Vec<IVec3>) = cells.into_iter().partition(|&cell| {
        let mut around = beside.iter().map(|side| cell + *side);
        around.all(|at| block_at(world, (at.x, at.y, at.z)).is_some())
    });
    for cell in ready {
        let Some(state) = block_at(world, (cell.x, cell.y, cell.z)) else {
            continue;
        };
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state);
        // Something else may stand there by now.
        let any = Unshaped {
            arms: true,
            walls: true,
        };
        let Some(entry) = entry.filter(|entry| any.includes(entry)) else {
            continue;
        };
        let after = shaped(&*world, cell, entry, state);
        if after != state && write(world, cell, after).is_some() {
            queue_update(world, cell, 0, BlockBroadcastEvent::FLAGS);
        }
    }
    left
}

/// Puts `state` at `cell` without a word to its neighbours or the next save.
fn write(world: &mut World, cell: IVec3, state: u32) -> Option<()> {
    let chunks = world.get_resource::<ChunkManager>()?;
    let chunk = chunks.get_by_coords(cell.x >> 4, cell.z >> 4)?;
    let mut data = world.get_mut::<ChunkData>(chunk)?;
    let (x, z) = ((cell.x & 15) as u8, (cell.z & 15) as u8);
    let y = i16::try_from(cell.y).ok()?;
    data.inner.rename_block(x, y, z, state).map(|_| ())
}

#[cfg(test)]
mod tests;
