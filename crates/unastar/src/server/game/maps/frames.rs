//! Which item frames of the loaded chunks show which map, so that a player finds
//! the maps on the walls around it without a search through chunks.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::items::{Shown, shown};
use super::views::Marker;
use super::{MAX_MARKERS, MapData};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::types::BlockRegistryResource;
use crate::server::game::utility;
use crate::world::ecs::{
    BlockChanged, ChunkData, ChunkManager, ChunkViewers, world_to_chunk_coords,
    world_to_local_coords,
};

/// Frames read again in a tick; the others wait for the next. Reading one looks
/// through the actors of its chunk.
const READ_PER_TICK: usize = 256;
/// Ticks between two looks for chunks that are gone.
const PRUNE_TICKS: u64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Framed {
    shown: Shown,
    /// Which way the map faces, in sixteenths of a turn from south.
    rotation: u8,
}

/// The frames of one chunk that show one map.
#[derive(Debug, Default)]
struct InChunk {
    frames: usize,
    /// Those whose map shows players.
    with_players: usize,
}

#[derive(Resource, Debug, Default)]
pub struct FramedMaps {
    /// Frames that may show something else than known.
    changed: BTreeSet<[i32; 3]>,
    chunks: HashMap<(i32, i32), BTreeMap<[i32; 3], Framed>>,
    /// By the id of the map.
    maps: HashMap<i64, BTreeMap<(i32, i32), InChunk>>,
    /// Maps that show players and whose frames changed.
    pub(super) moved: HashSet<i64>,
}

impl FramedMaps {
    fn set(&mut self, pos: [i32; 3], framed: Option<Framed>) {
        let chunk = world_to_chunk_coords(pos[0], pos[2]);
        let frames = self.chunks.entry(chunk).or_default();
        let old = match framed {
            Some(framed) => frames.insert(pos, framed),
            None => frames.remove(&pos),
        };
        if frames.is_empty() {
            self.chunks.remove(&chunk);
        }
        if let Some(old) = old {
            self.count(chunk, old, |count| count - 1);
        }
        if let Some(new) = framed {
            self.count(chunk, new, |count| count + 1);
        }
    }

    fn count(&mut self, chunk: (i32, i32), framed: Framed, change: fn(usize) -> usize) {
        let id = framed.shown.id;
        let chunks = self.maps.entry(id).or_default();
        let here = chunks.entry(chunk).or_default();
        here.frames = change(here.frames);
        if framed.shown.players {
            here.with_players = change(here.with_players);
            self.moved.insert(id);
        }
        if here.frames == 0 {
            chunks.remove(&chunk);
        }
        if chunks.is_empty() {
            self.maps.remove(&id);
        }
    }

    /// Hang map `id` at `pos` (tests).
    #[cfg(test)]
    pub fn hang(&mut self, pos: [i32; 3], id: i64) {
        let shown = Shown { id, players: false };
        self.set(pos, Some(Framed { shown, rotation: 0 }));
    }

    /// Whether `player` has a chunk in view where a frame shows map `id`, and
    /// whether one there shows players.
    pub fn seen_by(&self, world: &World, player: Entity, id: i64) -> Option<bool> {
        let chunks = world.get_resource::<ChunkManager>()?;
        self.maps
            .get(&id)?
            .iter()
            .filter(|((x, z), _)| {
                chunks
                    .get_by_coords(*x, *z)
                    .and_then(|chunk| world.get::<ChunkViewers>(chunk))
                    .is_some_and(|viewers| viewers.contains(player))
            })
            .map(|(_, here)| here.with_players > 0)
            .reduce(|one, other| one || other)
    }

    /// The maps in the frames of the chunks `player` has in view.
    pub fn in_view(&self, world: &World, player: Entity) -> HashMap<i64, bool> {
        let mut seen = HashMap::new();
        let Some(chunks) = world.get_resource::<ChunkManager>() else {
            return seen;
        };
        for ((x, z), frames) in &self.chunks {
            let viewed = chunks
                .get_by_coords(*x, *z)
                .and_then(|chunk| world.get::<ChunkViewers>(chunk))
                .is_some_and(|viewers| viewers.contains(player));
            if viewed {
                for framed in frames.values() {
                    *seen.entry(framed.shown.id).or_default() |= framed.shown.players;
                }
            }
        }
        seen
    }

    /// The marks of the frames that hold `map`, called `id`.
    pub fn markers<'a>(&'a self, id: i64, map: &'a MapData) -> impl Iterator<Item = Marker> + 'a {
        self.maps
            .get(&id)
            .into_iter()
            .flat_map(BTreeMap::iter)
            .filter(|(_, here)| here.with_players > 0)
            .filter_map(move |(chunk, _)| self.chunks.get(chunk))
            .flatten()
            .filter(move |(_, framed)| framed.shown.id == id && framed.shown.players)
            .filter_map(move |(pos, framed)| {
                Marker::frame(map, IVec3::from_array(*pos), framed.rotation)
            })
            .take(MAX_MARKERS)
    }
}

/// The frame at `pos` was given an item or lost it.
pub fn changed(world: &mut World, pos: IVec3) {
    world
        .get_resource_or_init::<FramedMaps>()
        .changed
        .insert(pos.to_array());
}

/// Observer: read the frames of a chunk that loads.
pub fn note_loaded(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut framed: ResMut<FramedMaps>,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(add.entity), blocks) else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let [x, y, z] = actor.position();
        let (local_x, local_y, local_z) = world_to_local_coords(x, y, z);
        let block = blocks
            .0
            .get_by_runtime_id(chunk.inner.get_block(local_x, local_y, local_z));
        if block.is_some_and(|block| is_frame(block.block_id())) {
            framed.changed.insert([x, y, z]);
        }
    }
}

/// Observer: a frame that showed a map may be gone.
pub fn note_changed(change: On<BlockChanged>, mut framed: ResMut<FramedMaps>) {
    let pos = change.event().block_pos;
    let known = framed
        .chunks
        .get(&world_to_chunk_coords(pos.x, pos.z))
        .is_some_and(|frames| frames.contains_key(&pos.to_array()));
    if known {
        framed.changed.insert(pos.to_array());
    }
}

fn is_frame(block: BlockId) -> bool {
    matches!(block, BlockId::FRAME | BlockId::GLOW_FRAME)
}

/// What the frame at `pos` shows, if it is one with a map.
fn read(world: &World, pos: IVec3) -> Option<Framed> {
    let state = world.block_at(pos)?;
    let blocks = &world.get_resource::<BlockRegistryResource>()?.0;
    let block = blocks.get_by_runtime_id(state)?;
    if !is_frame(block.block_id()) {
        return None;
    }
    Some(Framed {
        shown: shown(&utility::framed_item(world, pos)?)?,
        rotation: match block.state_value(state, "facing_direction") {
            Some(StateValue::Int(4)) => 4,
            Some(StateValue::Int(2)) => 8,
            Some(StateValue::Int(5)) => 12,
            _ => 0,
        },
    })
}

/// Read the frames that changed, and now and then forget those of chunks that
/// are gone.
pub fn refresh(world: &mut World, tick: u64) {
    let changed: Vec<_> = {
        let mut framed = world.get_resource_or_init::<FramedMaps>();
        std::iter::from_fn(|| framed.changed.pop_first())
            .take(READ_PER_TICK)
            .collect()
    };
    for pos in changed {
        let framed = read(world, IVec3::from_array(pos));
        world.resource_mut::<FramedMaps>().set(pos, framed);
    }
    if !tick.is_multiple_of(PRUNE_TICKS) {
        return;
    }
    let gone: Vec<[i32; 3]> = {
        let (framed, chunks) = (
            world.resource::<FramedMaps>(),
            world.get_resource::<ChunkManager>(),
        );
        framed
            .chunks
            .iter()
            .filter(|((x, z), _)| !chunks.is_some_and(|chunks| chunks.contains_coords(*x, *z)))
            .flat_map(|(_, frames)| frames.keys().copied())
            .collect()
    };
    for pos in gone {
        world.resource_mut::<FramedMaps>().set(pos, None);
    }
}
