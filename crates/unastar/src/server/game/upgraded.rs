//! Fences, panes and stairs from worlds of older games.
//!
//! Since 1.26.50 the world says how these blocks meet those beside them (the arms of a
//! fence, the corner of stairs); before, every client worked it out. A chunk saved by an
//! older game has none of it. It is worked out when the chunk is loaded, by the rules of a
//! block that is placed; along the border of a chunk once the chunk beside it is there.
//!
//! The chunk does not count as changed by it: reading a world writes nothing. BDS 1.26.51
//! does the same, over the border of two chunks too, and leaves a wall as it was saved
//! (`testdata/bds-old-chunks.json`, written by `tools/bds-sweep/old_chunks.py`).

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::block_update::shape::shaped;
use super::blocks::{block_at, queue_update};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::tells_neighbours;
use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager};

type Column = (i32, i32);

/// The blocks that wait for the chunk beside theirs.
#[derive(Resource, Debug, Default)]
pub(crate) struct Unshaped(HashMap<Column, Vec<IVec3>>);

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
    let mut waiting = std::mem::take(&mut world.get_resource_or_init::<Unshaped>().0);
    if let Some(chunks) = world.get_resource::<ChunkManager>() {
        waiting.retain(|column, _| chunks.contains_coords(column.0, column.1));
    }
    let mut columns = HashSet::new();
    for &(chunk, (x, z)) in &new {
        columns.extend([(x, z), (x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)]);
        let old = world
            .get_mut::<ChunkData>(chunk)
            .filter(|data| data.inner.is_unshaped())
            .map(|mut data| data.inner.take_unshaped());
        if let Some(cells) = old {
            waiting.insert((x, z), cells);
        }
    }
    for column in columns {
        if let Some(cells) = waiting.remove(&column) {
            let left = shape(world, cells);
            if !left.is_empty() {
                waiting.insert(column, left);
            }
        }
    }
    world.resource_mut::<Unshaped>().0 = waiting;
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
        let Some(entry) = entry.filter(|_| meets_neighbours(state)) else {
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
    data.inner.set_block(x, y, z, state).map(|_| ())
}

/// Whether `state` is of a block that says how it meets those beside it.
pub(crate) fn meets_neighbours(state: u32) -> bool {
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .is_some_and(|entry| {
            let mut properties = entry.data.properties.iter();
            properties.any(|property| tells_neighbours(property.name))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CommandSource, execute};
    use crate::registry::block::StateValue;
    use crate::server::game::test_support::tick_until_loaded;
    use crate::server::game::{GameServer, ServerConfig};
    use crate::world::Chunk;
    use crate::world::block_entity::BlockEntity;

    const FENCE: u8 = 85;

    /// A chunk from before 1.2.13 with a row of fences along `x`, from the block `from`
    /// on, at y 20.
    fn old_chunk(x: i32, from: usize) -> ChunkData {
        let mut section = vec![0u8; 1 + 4096 + 2048];
        for column in from..16 {
            section[1 + (column << 8 | 8 << 4 | 4)] = FENCE;
        }
        let mut chunk = Chunk::new(x, 0);
        chunk.decode_subchunk(1, &section).unwrap();
        ChunkData::new(chunk)
    }

    fn arms(server: &GameServer, x: i32) -> [bool; 2] {
        let state = block_at(server.ecs.world(), (x, 20, 8)).unwrap();
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        assert_eq!(entry.string_id, "minecraft:oak_fence", "{x}");
        ["west", "east"].map(|side| {
            let arm = format!("minecraft:connection_{side}");
            entry.state_value(state, &arm) == Some(StateValue::Byte(1))
        })
    }

    /// Two chunks with the names of 1.18.30, without arms and corners: BDS made the same
    /// of them.
    #[test]
    fn old_chunks_become_what_bds_makes_of_them() {
        let recorded: serde_json::Value =
            serde_json::from_str(include_str!("testdata/bds-old-chunks.json")).unwrap();
        let at = |i: usize| recorded["at"][i].as_i64().unwrap() as i32;
        let (first, z) = (at(0), at(1));
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let (x0, z0) = (first * 16, z * 16);
        let area = format!("tickingarea add {x0} 0 {z0} {} 0 {z0} old", x0 + 31);
        let world = server.ecs.world_mut();
        assert!(execute(world, CommandSource::server(), &area).is_success());
        let columns = [0, 16].map(|x| IVec3::new(x0 + x, 0, z0));
        tick_until_loaded(&mut server, &columns, GameServer::tick);
        for (x, records) in (first..).zip(recorded["chunks"].as_array().unwrap()) {
            let bytes = |name: &str| {
                let hex = records.get(name)?.as_str().unwrap().as_bytes();
                let digit = |digit: u8| (digit as char).to_digit(16).unwrap() as u8;
                let pairs = hex.chunks(2);
                Some(
                    pairs
                        .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
                        .collect::<Vec<u8>>(),
                )
            };
            let mut chunk = Chunk::new(x, z);
            chunk.decode_subchunk(0, &bytes("0x2f/0").unwrap()).unwrap();
            let actors = bytes("0x31/None").unwrap_or_default();
            let mut actors = actors.as_slice();
            while !actors.is_empty() {
                chunk.set_block_entity(BlockEntity::read_disk_nbt(&mut actors).unwrap());
            }
            chunk.name_old_skulls();
            let world = server.ecs.world_mut();
            let here = world
                .resource::<ChunkManager>()
                .get_by_coords(x, z)
                .unwrap();
            world.entity_mut(here).remove::<ChunkData>();
            world.entity_mut(here).insert(ChunkData::new(chunk));
        }
        server.tick();
        let mut compared = 0;
        for (spot, saved) in recorded["saved"].as_object().unwrap() {
            let spot: Vec<i32> = spot.split(',').map(|n| n.parse().unwrap()).collect();
            // The ground lies below the section that is recorded.
            if spot[1] < 0 {
                continue;
            }
            let state = block_at(server.ecs.world(), (x0 + spot[0], spot[1], z0 + spot[2]));
            let state = state.unwrap();
            let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
            let mut states: Vec<String> = entry
                .data
                .properties
                .iter()
                .map(|property| {
                    let value = match entry.state_value(state, property.name).unwrap() {
                        StateValue::Byte(value) => format!("b{value}"),
                        StateValue::Int(value) => format!("i{value}"),
                        StateValue::Str(value) => format!("s{value}"),
                    };
                    format!("{}={value}", property.name)
                })
                .collect();
            states.sort();
            let ours = format!("{}|{}", entry.string_id, states.join(","));
            assert_eq!(ours, saved.as_str().unwrap(), "{spot:?}");
            compared += 1;
        }
        assert_eq!(compared, 20);
        // The head keeps its actor.
        let head = IVec3::new(x0 + 8, 4, z0 + 12);
        assert!(crate::server::game::block_actors::read(server.ecs.world(), head).is_some());
    }

    /// The fences of an old chunk meet, those at the border when the next chunk comes,
    /// and nothing is to be saved for it.
    #[test]
    fn old_fences_meet_when_their_chunk_loads() {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        let area = "tickingarea add 320 0 0 335 0 0 old";
        assert!(execute(world, CommandSource::server(), area).is_success());
        tick_until_loaded(&mut server, &[IVec3::new(320, 0, 0)], GameServer::tick);
        server.tick();
        let put = |server: &mut GameServer, x: i32, from: usize| {
            let world = server.ecs.world_mut();
            let chunk = world.resource::<ChunkManager>().get_by_coords(x, 0);
            let chunk = chunk.expect("a loaded chunk");
            // As a chunk that is loaded: the component is new.
            world.entity_mut(chunk).remove::<ChunkData>();
            world.entity_mut(chunk).insert(old_chunk(x, from));
        };
        put(&mut server, 20, 13);
        server.tick();
        assert_eq!(arms(&server, 333), [false, true]);
        assert_eq!(arms(&server, 334), [true, true]);
        assert_eq!(
            arms(&server, 335),
            [false, false],
            "its neighbour is missing"
        );

        let area = "tickingarea add 336 0 0 351 0 0 beside";
        let world = server.ecs.world_mut();
        assert!(execute(world, CommandSource::server(), area).is_success());
        tick_until_loaded(&mut server, &[IVec3::new(336, 0, 0)], GameServer::tick);
        put(&mut server, 21, 0);
        server.tick();
        assert_eq!(arms(&server, 336), [true, true]);
        server.tick();
        assert!(server.ecs.world().resource::<Unshaped>().0.len() <= 2);
    }
}
