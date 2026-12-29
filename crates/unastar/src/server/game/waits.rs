//! What blocks wait for, saved with their chunk: BDS keeps the ticks of its blocks
//! beside them and goes on with what was left after a restart
//! (`technical/restart.json`: coral dies 44 ticks after it was set, however many of
//! them passed before the stop), and so do we.
//!
//! - Looks, liquids and gravity go into BDS's record 0x33 and fire into 0x3a
//!   (`world::chunk::pending_ticks`), so a world goes on in either server. A chunk that
//!   loads gives them up ([`take_up`]); the queues stay the only truth while the server
//!   runs.
//! - What BDS's lists were never seen to hold goes into a record of ours, one for each
//!   block, under the key [`ID`] of the block's actor or of an actor with that id if it
//!   has none: an observer's pulse, the power a block last acted on, a comparator's
//!   strength, and what the liquid engine is to do where no liquid is stored (harden
//!   concrete powder beside water). BDS knows no actor of that id: there such a block waits for a change
//!   beside it. Worlds we saved before had all waits there, and they are still read.
//! - Waits of BDS that mean nothing here (kelp and vines grow by random ticks) stay with
//!   their chunk as they are ([`Unused`]).
//! - Overdue ticks come [`OVERDUE_PER_TICK`] a tick: BDS saved up to 11,000 of them in a
//!   chunk of the Nether.
//!
//! Dispensers, droppers and crafters say in their own actor that they are to fire
//! (`containers::dispenser`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::block_actors::{header, int};
use super::scheduled::wait_of;
use super::types::BlockRegistryResource;
use super::{falling, fire, liquids, redstone, scheduled};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::Chunk;
use crate::world::chunk::pending_ticks::{MAX_TICKS, PendingTick, PendingTicks};
use crate::world::ecs::{ChunkData, world_to_chunk_coords, world_to_local_coords};

const ID: &str = "unastar:waits";
/// The most records one chunk is saved with (a safety limit); the blocks beyond it
/// go on by a random tick or a change beside them.
const MAX_RECORDS: usize = 4096;
/// Overdue ticks a chunk that loads does in one tick (a safety limit).
const OVERDUE_PER_TICK: u64 = 256;
/// Nothing here waits longer than a day.
const LONGEST: i64 = 24_000;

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
    all.extend(redstone::left(world));
    let queues = [
        (Wait::Look, scheduled::left(world)),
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

/// Waits a chunk of BDS came with that mean nothing to this server. They are saved with
/// it again while the block stands, with what was left of them.
#[derive(Component, Debug, Clone, Default)]
pub(crate) struct Unused(PendingTicks);

/// The state at `pos` of `chunk`: of the liquid there for a `liquid`, else of its block.
fn state_at(chunk: &Chunk, pos: IVec3, liquid: bool) -> Option<u32> {
    if !chunk.block_bounds().contains(&pos.y) {
        return None;
    }
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    let block = chunk.get_block(x, y, z);
    let is_liquid = |state| BlockRegistry::vanilla().liquid_state(state).is_some();
    if liquid && !is_liquid(block) {
        let layer = chunk.get_block_layer(x, y, z, 1);
        return is_liquid(layer).then_some(layer);
    }
    Some(block)
}

/// Put `waiting`, and what of `unused` still has its block, into the copy of a chunk that
/// is about to be written.
pub(crate) fn store(chunk: &mut Chunk, waiting: &[Waiting], unused: Option<&Unused>) {
    let mut pending = PendingTicks::default();
    let mut ours: Vec<Waiting> = Vec::new();
    for &(pos, wait, ticks) in waiting {
        let list = match wait {
            Wait::Look | Wait::Fall | Wait::Liquid => &mut pending.queued,
            Wait::Fire => &mut pending.random,
            // BDS's lists have no place for these.
            Wait::PulseOn | Wait::PulseOff | Wait::Power | Wait::Output => {
                ours.push((pos, wait, ticks));
                continue;
            }
        };
        match state_at(chunk, pos, wait == Wait::Liquid) {
            Some(state) => {
                let ticks = i64::try_from(ticks).unwrap_or(i64::MAX);
                list.push(PendingTick { pos, state, ticks });
            }
            // No liquid is stored here, and BDS names each wait by its block.
            None if wait == Wait::Liquid => ours.push((pos, wait, ticks)),
            None => {}
        }
    }
    if let Some(Unused(unused)) = unused {
        let registry = BlockRegistry::vanilla();
        let stands = |tick: &&PendingTick| {
            let here = state_at(chunk, tick.pos, false);
            here.is_some_and(|here| registry.block_id(here) == registry.block_id(tick.state))
        };
        let of = |ticks: &[PendingTick]| ticks.iter().filter(stands).copied().collect::<Vec<_>>();
        pending.queued.extend(of(&unused.queued));
        pending.random.extend(of(&unused.random));
    }
    for list in [&mut pending.queued, &mut pending.random] {
        // The sooner is not lost when there are too many.
        list.sort_by_key(|tick| tick.ticks);
        list.truncate(MAX_TICKS);
    }
    chunk.set_pending_ticks(pending);
    if !ours.is_empty() {
        // The circuit tells its waits in no order: the same ones have to stay under the limit.
        ours.sort_unstable_by_key(|(pos, wait, _)| (pos.to_array(), *wait as usize));
        store_ours(chunk, &ours);
    }
}

/// Put `waiting` into the actors of the blocks, or into some that are nothing but the
/// record.
fn store_ours(chunk: &mut Chunk, waiting: &[Waiting]) {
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
        // The waits of a chunk that loads go on in the order of its actors.
        let mut records: Vec<_> = records.into_iter().collect();
        records.sort_unstable_by_key(|(pos, _)| pos.to_array());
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
                waiting.extend(
                    KEYS.iter()
                        .filter_map(|&(wait, key)| match record.0.get(key)? {
                            NBTTag::Int(ticks) => {
                                let ticks = i64::from(ticks.0).clamp(0, LONGEST);
                                Some((pos, wait, ticks as u64))
                            }
                            _ => None,
                        }),
                );
            }
            if !alone && let Ok(whole) = BlockEntity::from_bedrock_compound(whole) {
                *actor = whole;
            }
            !alone
        });
    });
    true
}

/// Take BDS's lists out of a chunk that loaded: what this server waits for goes to
/// `waiting`, the rest is returned. Whether there was any.
fn take_pending(chunk: &mut Chunk, waiting: &mut Vec<Waiting>) -> Option<Unused> {
    let pending = chunk.take_pending_ticks();
    if pending.is_empty() {
        return None;
    }
    let registry = BlockRegistry::vanilla();
    let mut overdue: u64 = 0;
    let mut unused = Unused::default();
    let lists = [
        (pending.queued, &mut unused.0.queued),
        (pending.random, &mut unused.0.random),
    ];
    for (ticks, unused) in lists {
        for tick in ticks {
            let liquid = registry.liquid_state(tick.state);
            let Some(here) = state_at(chunk, tick.pos, liquid.is_some()) else {
                continue;
            };
            // The tick of a block that is gone is over. A liquid may be deeper by now, and
            // a source called by its other name.
            let same = match liquid {
                Some(liquid) => registry
                    .liquid_state(here)
                    .is_some_and(|here| here.kind == liquid.kind),
                None => registry.block_id(here) == registry.block_id(tick.state),
            };
            if !same {
                continue;
            }
            let block = registry.get_by_runtime_id(here);
            let wait = match block {
                _ if liquid.is_some() => Wait::Liquid,
                Some(_) if fire::is_fire(here) => Wait::Fire,
                Some(block) if falling::falls(block) => Wait::Fall,
                Some(block) if grows_by_chance(block) => {
                    unused.push(tick);
                    continue;
                }
                _ => Wait::Look,
            };
            let ticks = if tick.ticks > 0 {
                tick.ticks.min(LONGEST) as u64
            } else {
                overdue += 1;
                1 + (overdue - 1) / OVERDUE_PER_TICK
            };
            waiting.push((tick.pos, wait, ticks));
            // Concrete powder has one tick in BDS, whether it is to fall or to harden.
            if wait == Wait::Fall
                && block.is_some_and(|block| block.string_id.ends_with("_concrete_powder"))
            {
                waiting.push((tick.pos, Wait::Liquid, ticks));
            }
        }
    }
    Some(unused)
}

/// Whether `block` waits in BDS until it grows, which it does here by random ticks.
fn grows_by_chance(block: &BlockEntry) -> bool {
    matches!(
        block.block_id(),
        BlockId::KELP | BlockId::WEEPING_VINES | BlockId::TWISTING_VINES
    )
}

/// What waits by the copy of a chunk that was written.
#[cfg(test)]
pub(crate) fn records(chunk: &Chunk) -> Vec<Waiting> {
    let mut waiting = Vec::new();
    let mut chunk = chunk.clone();
    take_pending(&mut chunk, &mut waiting);
    take_out(&mut chunk, &mut waiting);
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
    let unused = take_pending(&mut chunk.inner, &mut waiting);
    if take_out(&mut chunk.inner, &mut waiting) || !waiting.is_empty() {
        commands.entity(added.entity).insert(StoredWaits);
    }
    if let Some(unused) = unused.filter(|unused| !unused.0.is_empty()) {
        commands.entity(added.entity).insert(unused);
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
    scheduled::resume(world, of(Wait::Look), anew);
    liquids::resume(world, &of(Wait::Liquid));
    falling::resume(world, &of(Wait::Fall));
    fire::resume(world, &of(Wait::Fire));
    redstone::resume(world, &waiting);
}

#[cfg(test)]
mod tests;
