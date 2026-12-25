//! What blocks wait for, saved with their chunk: BDS keeps the ticks of its blocks
//! beside them and goes on with what was left after a restart
//! (`technical/restart.json`: coral dies 44 ticks after it was set, however many of
//! them passed before the stop), and so do we.
//!
//! The copy of a chunk that is written gets one record for each block that waits,
//! under the key [`ID`] of the block's actor, or of an actor with that id if the block
//! has none; a chunk that loads gives them up before anyone
//! reads or sends its actors ([`take_up`]). The queues stay the only truth while the
//! server runs. BDS knows no actor of that id: in a world given back to it such a
//! block waits for a change beside it.
//!
//! Dispensers, droppers and crafters say in their own actor that they are to fire
//! (`containers::dispenser`).

use std::collections::HashMap;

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
    /// No wait: the power a door, a bell or TNT last acted on, where it has another by
    /// now. Its state does not show that it has yet to act.
    Power,
    /// No wait: the strength a comparator gives, which its state does not show.
    Output,
}

const KEYS: [(Wait, &str); 8] = [
    (Wait::Look, "look"),
    (Wait::PulseOn, "pulse_on"),
    (Wait::PulseOff, "pulse_off"),
    (Wait::Liquid, "liquid"),
    (Wait::Fall, "fall"),
    (Wait::Fire, "fire"),
    (Wait::Power, "power"),
    (Wait::Output, "output"),
];

/// Where something waits, for what, and how many ticks more.
pub(crate) type Waiting = (IVec3, Wait, u64);

fn all(world: &World) -> Vec<Waiting> {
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
    all
}

/// What waits in a dimension, by chunk. Finding it goes through every queue and the
/// whole circuit, so whoever saves many chunks while nothing changes reckons once and
/// hands it on.
#[derive(Debug, Default)]
pub(crate) struct Waits(HashMap<(i32, i32), Vec<Waiting>>);

impl Waits {
    pub(crate) fn reckon(world: &World) -> Self {
        #[cfg(test)]
        if let Some(reckoned) = world.get_resource::<Reckoned>() {
            reckoned
                .0
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut chunks: HashMap<(i32, i32), Vec<Waiting>> = HashMap::new();
        for waiting in all(world) {
            let chunk = world_to_chunk_coords(waiting.0.x, waiting.0.z);
            chunks.entry(chunk).or_default().push(waiting);
        }
        Self(chunks)
    }

    /// What waits in the chunk at `pos`.
    pub(crate) fn of(&self, pos: (i32, i32)) -> &[Waiting] {
        self.0.get(&pos).map_or(&[], Vec::as_slice)
    }
}

/// How often [`Waits::reckon`] ran in a world whose test put this into it.
#[cfg(test)]
#[derive(Resource, Default)]
pub(crate) struct Reckoned(pub(crate) std::sync::atomic::AtomicUsize);

/// Storage has records of waits for the chunk. They get old, so it is to be written
/// again when the server stops or the chunk unloads, waits or not. In between nothing
/// is written for their sake: a kill loses what waited, but no pass of the autosave
/// has to write a chunk because a clock ticks in it.
#[derive(Component)]
pub(crate) struct StoredWaits;

/// Put `waiting` into the copy of a chunk that is about to be written: into the actor
/// of the block, or into one that is nothing but the record.
pub(crate) fn store(chunk: &mut Chunk, waiting: &[Waiting]) {
    let mut records: HashMap<IVec3, HashMap<String, NBTTag>> = HashMap::new();
    for &(pos, wait, ticks) in waiting {
        if records.len() >= MAX_RECORDS && !records.contains_key(&pos) {
            continue;
        }
        let (_, key) = KEYS[wait as usize];
        let ticks = i32::try_from(ticks).unwrap_or(i32::MAX);
        let record = records.entry(pos).or_default();
        // The sooner of two looks.
        let sooner = match record.get(key) {
            Some(NBTTag::Int(before)) => before.0.min(ticks),
            _ => ticks,
        };
        record.insert(key.into(), int(sooner));
    }
    let encode = |pos: IVec3, actor: tag::Compound| {
        BlockEntity::from_bedrock_compound(actor)
            .inspect_err(|error| tracing::warn!(?pos, %error, "a wait failed to encode"))
            .ok()
    };
    chunk.change_block_entities(|actors| {
        for actor in actors.iter_mut() {
            let pos = IVec3::from_array(actor.position());
            if let Some(record) = records.remove(&pos)
                && let Some(Ok(mut whole)) = actor.bedrock_compound()
            {
                whole
                    .0
                    .insert(ID.into(), NBTTag::Compound(tag::Compound(record)));
                if let Some(whole) = encode(pos, whole) {
                    *actor = whole;
                }
            }
        }
        actors.extend(records.into_iter().filter_map(|(pos, record)| {
            let mut alone = header(ID, pos);
            alone.insert(ID.into(), NBTTag::Compound(tag::Compound(record)));
            encode(pos, tag::Compound(alone))
        }));
    });
}

/// Take the records out of a chunk that loaded, in one pass over its actors. Of more
/// than [`MAX_RECORDS`], which no server of ours writes, the rest is dropped. Whether
/// there was any.
fn take_out(chunk: &mut Chunk, waiting: &mut Vec<Waiting>) -> bool {
    let mut found = 0;
    if !chunk.block_entities().iter().any(has_record) {
        return false;
    }
    chunk.change_block_entities(|actors| {
        actors.retain_mut(|actor| {
            let Some(Ok(mut whole)) = actor.bedrock_compound() else {
                return true;
            };
            let alone = matches!(whole.0.get("id"), Some(NBTTag::String(id)) if id.0 == ID);
            let record = whole.0.remove(ID);
            if record.is_none() && !alone {
                return true;
            }
            found += 1;
            if let Some(NBTTag::Compound(record)) = record
                && found <= MAX_RECORDS
            {
                let pos = IVec3::from_array(actor.position());
                waiting.extend(KEYS.iter().filter_map(|&(wait, key)| {
                    match record.0.get(key)? {
                        // Nothing here waits longer than a day.
                        NBTTag::Int(ticks) => Some((pos, wait, ticks.0.clamp(0, 24_000) as u64)),
                        _ => None,
                    }
                }));
            }
            if !alone && let Ok(whole) = BlockEntity::from_bedrock_compound(whole) {
                *actor = whole;
            }
            !alone
        });
    });
    true
}

/// The records in the copy of a chunk that was written.
#[cfg(test)]
pub(crate) fn records(chunk: &Chunk) -> Vec<Waiting> {
    let mut waiting = Vec::new();
    take_out(&mut chunk.clone(), &mut waiting);
    waiting
}

/// Whether the bytes of `actor` name our record: few do, and the others need no
/// decoding.
fn has_record(actor: &BlockEntity) -> bool {
    actor
        .bedrock_bytes()
        .is_some_and(|nbt| nbt.windows(ID.len()).any(|bytes| bytes == ID.as_bytes()))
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
    let mut waiting = Vec::new();
    if take_out(&mut chunk.inner, &mut waiting) {
        commands.entity(added.entity).insert(StoredWaits);
    }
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
