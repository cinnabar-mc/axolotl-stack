//! What blocks wait for, saved with their chunk: BDS keeps the ticks of its blocks
//! beside them and goes on with what was left after a restart
//! (`technical/restart.json`: coral dies 44 ticks after it was set, however many of
//! them passed before the stop), and so do we.
//!
//! The copy of a chunk that is written gets one record for each block that waits, as
//! a block actor with the id [`ID`]; a chunk that loads gives them up before anyone
//! reads or sends its actors ([`take_up`]). The queues stay the only truth while the
//! server runs. BDS knows no actor of that id: in a world given back to it such a
//! block waits for a change beside it.
//!
//! A block that has an actor of its own gets no record. Dispensers, droppers and
//! crafters say in theirs that they are to fire (`containers::dispenser`).

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::block_actors::{header, int};
use super::scheduled::{ScheduledBlocks, wait_of};
use super::types::BlockRegistryResource;
use super::{falling, fire, liquids, redstone};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkData, world_to_chunk_coords};

const ID: &str = "unastar:waits";
/// The most records one chunk is saved with (a safety limit); the blocks beyond it
/// go on by a random tick or a change beside them.
const MAX_RECORDS: usize = 4096;

/// What a block may wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Wait {
    /// A look at it (`scheduled`).
    Look,
    /// The beginning and the end of an observer's pulse.
    PulseOn,
    PulseOff,
    Liquid,
    /// The look for a block to fall on.
    Fall,
    Fire,
    /// No wait: the strength a comparator gives, which its state does not show.
    Output,
}

const KEYS: [(Wait, &str); 7] = [
    (Wait::Look, "look"),
    (Wait::PulseOn, "pulse_on"),
    (Wait::PulseOff, "pulse_off"),
    (Wait::Liquid, "liquid"),
    (Wait::Fall, "fall"),
    (Wait::Fire, "fire"),
    (Wait::Output, "output"),
];

/// Where something waits, for what, and how many ticks more.
pub(crate) type Waiting = (IVec3, Wait, u64);

/// What waits in the chunks `of`, by chunk.
pub(crate) fn left(world: &World, of: &HashSet<(i32, i32)>) -> HashMap<(i32, i32), Vec<Waiting>> {
    let mut all: Vec<Waiting> = Vec::new();
    if let Some(blocks) = world.get_resource::<ScheduledBlocks>() {
        all.extend(blocks.left().map(|(pos, ticks)| (pos, Wait::Look, ticks)));
    }
    all.extend(redstone::left(world));
    let queues = [
        (Wait::Liquid, liquids::left(world)),
        (Wait::Fall, falling::left(world)),
        (Wait::Fire, fire::left(world)),
    ];
    for (wait, left) in queues {
        all.extend(left.into_iter().map(|(pos, ticks)| (pos, wait, ticks)));
    }
    let mut out: HashMap<(i32, i32), Vec<Waiting>> = HashMap::new();
    for waiting in all {
        let chunk = world_to_chunk_coords(waiting.0.x, waiting.0.z);
        if of.contains(&chunk) {
            out.entry(chunk).or_default().push(waiting);
        }
    }
    out
}

/// Put `waiting` into the copy of a chunk that is about to be written.
pub(crate) fn store(chunk: &mut Chunk, waiting: Vec<Waiting>) {
    let mut taken: HashSet<IVec3> = chunk
        .block_entities()
        .iter()
        .map(|actor| IVec3::from_array(actor.position()))
        .collect();
    let mut records: HashMap<IVec3, tag::Compound> = HashMap::new();
    for (pos, wait, ticks) in waiting {
        if taken.contains(&pos) || records.len() >= MAX_RECORDS && !records.contains_key(&pos) {
            continue;
        }
        let (_, key) = KEYS[wait as usize];
        let ticks = i32::try_from(ticks).unwrap_or(i32::MAX);
        let record = records
            .entry(pos)
            .or_insert_with(|| tag::Compound(header(ID, pos)));
        // The sooner of two looks.
        let sooner = match record.0.get(key) {
            Some(NBTTag::Int(before)) => before.0.min(ticks),
            _ => ticks,
        };
        record.0.insert(key.into(), int(sooner));
    }
    for (pos, record) in records {
        match BlockEntity::from_bedrock_compound(record) {
            Ok(record) if taken.insert(pos) => {
                chunk.set_block_entity(record);
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(?pos, %error, "a wait failed to encode"),
        }
    }
}

/// The waits in a block actor, if it is a record of ours.
fn read(actor: &BlockEntity) -> Option<Vec<Waiting>> {
    let record = actor.bedrock_compound()?.ok()?;
    if !matches!(record.0.get("id"), Some(NBTTag::String(id)) if id.0 == ID) {
        return None;
    }
    let pos = IVec3::from_array(actor.position());
    let waits = KEYS
        .iter()
        .filter_map(|&(wait, key)| match record.0.get(key)? {
            // Nothing here waits longer than a day.
            NBTTag::Int(ticks) => Some((pos, wait, ticks.0.clamp(0, 24_000) as u64)),
            _ => None,
        });
    Some(waits.collect())
}

/// Observer: the records of a chunk that loaded go back into the queues. A block
/// without one whose state shows that it waits (a world of BDS) waits anew.
pub(crate) fn take_up(
    added: On<Add, ChunkData>,
    mut chunks: Query<&mut ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut commands: Commands,
) {
    let (Ok(mut chunk), Some(blocks)) = (chunks.get_mut(added.entity), blocks) else {
        return;
    };
    let records: Vec<Vec<Waiting>> = chunk
        .inner
        .block_entities()
        .iter()
        .filter_map(read)
        .collect();
    for (pos, ..) in records.iter().filter_map(|record| record.first()) {
        chunk.inner.remove_block_entity(pos.x, pos.y, pos.z);
    }
    let waiting: Vec<Waiting> = records.into_iter().flatten().collect();
    let mut anew = Vec::new();
    let wait = |state: u32| wait_of(blocks.0.get_by_runtime_id(state)?, state);
    chunk.inner.for_each_block(
        |state| wait(state).is_some(),
        |pos, state| anew.extend(wait(state).map(|ticks| (pos, ticks))),
    );
    if waiting.is_empty() && anew.is_empty() {
        return;
    }
    commands.queue(move |world: &mut World| resume(world, waiting, anew));
}

fn resume(world: &mut World, waiting: Vec<Waiting>, anew: Vec<(IVec3, u64)>) {
    let of = |wanted: Wait| {
        let these = waiting.iter().filter(move |(_, wait, _)| *wait == wanted);
        these
            .map(|&(pos, _, ticks)| (pos, ticks.max(1)))
            .collect::<Vec<_>>()
    };
    if let Some(mut blocks) = world.get_resource_mut::<ScheduledBlocks>() {
        for (pos, ticks) in of(Wait::Look).into_iter().chain(anew) {
            blocks.add_once(pos, ticks);
        }
    }
    liquids::resume(world, &of(Wait::Liquid));
    falling::resume(world, &of(Wait::Fall));
    fire::resume(world, &of(Wait::Fire));
    redstone::resume(world, &waiting);
}

#[cfg(test)]
mod tests;
