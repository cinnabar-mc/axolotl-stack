//! What blocks wait for, saved with their chunk: BDS keeps the ticks of its blocks
//! beside them and goes on with what was left after a restart
//! (`technical/restart.json`: coral dies 44 ticks after it was set, however many of
//! them passed before the stop), and so do we.
//!
//! - Looks, liquids and gravity go into BDS's record 0x33 and fire into 0x3a
//!   (`world::chunk::pending_ticks`), in the order of BDS's own heap, so a world goes on in
//!   either server as if there had been no stop. What waits beyond the room there goes into
//!   a record of ours, made when the chunk is written and not in the tick. A chunk that
//!   loads gives them up ([`take_up`]); the lists (`chunk_work::events`) stay the only
//!   truth while the server runs.
//! - What BDS's lists were never seen to hold goes into a record of ours, one for each
//!   block, under the key [`ID`] of the block's actor or of an actor with that id if it
//!   has none: an observer's pulse, the power a block last acted on, a comparator's
//!   strength. BDS knows no actor of that id: there such a block waits for a change
//!   beside it. Worlds we saved before had all waits there, and they are still read.
//! - Waits of BDS that mean nothing here (kelp and vines grow by random ticks) stay with
//!   their chunk as they are ([`Unused`]).
//! - Overdue ticks come a hundred a tick, as all do: BDS saved up to 11,000 of them in a
//!   chunk of the Nether.
//!
//! Dispensers, droppers and crafters say in their own actor that they are to fire
//! (`containers::dispenser`).

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::block_actors::{header, int};
use super::chunk_work::events::{BlockEvents, ChunkEvents, Event, KINDS, Kind};
use super::chunk_work::queue::Queue;
use super::chunk_work::{self, Column};
use super::liquids::liquid_number;
use super::scheduled::wait_of;
use super::types::BlockRegistryResource;
use super::{falling, fire, redstone, scheduled};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::Chunk;
use crate::world::chunk::pending_ticks::{MAX_TICKS, PendingTick, PendingTicks, Rest};
use crate::world::ecs::{ChunkData, world_to_chunk_coords, world_to_local_coords};

const ID: &str = "unastar:waits";
/// The most records one chunk is saved with (a safety limit); the blocks beyond it
/// go on by a random tick or a change beside them.
const MAX_RECORDS: usize = 4096;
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

/// What waits in the circuit of a dimension, by chunk. Finding it goes through the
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
        for waiting in redstone::left(world) {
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

/// Whether anything waits in the chunk at `column` but its circuit.
pub(crate) fn any_events(world: &World, column: Column) -> bool {
    let events = world.get_resource::<BlockEvents>();
    events.is_some_and(|events| events.of(column).is_some())
}

/// The state BDS is to name `event` by: that of its block, or how one usually is when
/// another block is there by now.
fn state_of(chunk: &Chunk, registry: &BlockRegistry, event: &Event) -> Option<u32> {
    let here = state_at(chunk, event.pos, event.kind == Kind::Liquid);
    here.filter(|here| match event.kind {
        Kind::Liquid => {
            let liquid = registry.liquid_state(*here);
            liquid.is_some_and(|liquid| liquid_number(liquid.kind) == event.block)
        }
        _ => registry.block_id(*here).map(|block| block.0) == Some(event.block),
    })
    .or_else(|| Some(registry.get(event.block)?.default_state_id))
}

/// Put what waits at `column` into the lists of the copy of a chunk that is about to be
/// written. Whether anything does.
pub(crate) fn store_events(world: &World, chunk: &mut Chunk, column: Column) -> bool {
    let events = world.get_resource::<BlockEvents>();
    let Some(events) = events.and_then(|events| events.of(column)) else {
        return false;
    };
    let now = chunk_work::time_at(world, IVec3::new(column.0 << 4, 0, column.1 << 4));
    let registry = BlockRegistry::vanilla();
    let list = |fire: bool| -> Vec<PendingTick> {
        let first = events.queue(fire).heap().take(MAX_TICKS);
        first
            .filter_map(|(due, what)| {
                let mut event = events.event(column, what)?;
                if event.kind == Kind::Fire && !fire::is_own(world, event.pos, due) {
                    // The turn of a fire that went out: it only takes a place.
                    (event.kind, event.block) = (Kind::Look, BlockId::AIR.0);
                }
                Some(PendingTick {
                    pos: event.pos,
                    state: state_of(chunk, registry, &event)?,
                    ticks: due - now as i64,
                })
            })
            .collect()
    };
    let (queued, random) = (list(false), list(true));
    let more = |fire: bool| events.queue(fire).len() > MAX_TICKS as u64;
    let rest = (more(false) || more(true)).then(|| {
        // The lists are shared: the tick goes on with a copy when it changes them.
        let events = events.clone();
        Rest::ToStore(Arc::new(move || encode_rest(&events, now)))
    });
    chunk.set_pending_ticks(PendingTicks {
        queued,
        random,
        rest,
    });
    true
}

/// The version of our record.
const REST_VERSION: u8 = 1;

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn take_bytes<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, rest) = bytes.split_first_chunk::<4>()?;
    let (taken, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    *bytes = rest;
    Some(taken)
}

/// What waits beyond BDS's lists: the names of the numbers, then both lists.
fn encode_rest(events: &ChunkEvents, now: u64) -> Vec<u8> {
    let registry = BlockRegistry::vanilla();
    let mut out = vec![REST_VERSION];
    let mut names = Vec::new();
    for (kind, block) in events.names() {
        names.push(KINDS.iter().position(|one| one == kind).unwrap_or(0) as u8);
        let name = registry.get(*block).map(|block| block.string_id.as_str());
        put_bytes(&mut names, name.unwrap_or_default().as_bytes());
    }
    put_bytes(&mut out, &names);
    for fire in [false, true] {
        put_bytes(&mut out, &events.queue(fire).encode_rest(MAX_TICKS, now));
    }
    out
}

/// What the numbers of the waits mean, and the bytes of the two lists.
type StoredRest<'a> = (Vec<(Kind, u32)>, [&'a [u8]; 2]);

/// The names and the two lists of [`encode_rest`]. A block nobody knows any more has a
/// name of its own, and only takes places.
fn read_rest(mut bytes: &[u8]) -> Option<StoredRest<'_>> {
    let registry = BlockRegistry::vanilla();
    let (version, rest) = bytes.split_first()?;
    if *version != REST_VERSION {
        return None;
    }
    bytes = rest;
    let mut list = take_bytes(&mut bytes)?;
    let mut names = Vec::new();
    while let Some((kind, rest)) = list.split_first() {
        list = rest;
        let name = std::str::from_utf8(take_bytes(&mut list)?).ok()?;
        let block = registry.get_by_name(name);
        let block = block.map_or(u32::MAX, |block| block.block_id().0);
        names.push((*KINDS.get(usize::from(*kind))?, block));
    }
    Some((names, [take_bytes(&mut bytes)?, take_bytes(&mut bytes)?]))
}

/// Put what the circuit is `waiting` for, and what of `unused` still has its block, into
/// the copy of a chunk that is about to be written.
pub(crate) fn store(chunk: &mut Chunk, waiting: &[Waiting], unused: Option<&Unused>) {
    if let Some(Unused(unused)) = unused {
        let registry = BlockRegistry::vanilla();
        let mut pending = chunk.take_pending_ticks();
        let stands = |tick: &&PendingTick| {
            let here = state_at(chunk, tick.pos, false);
            here.is_some_and(|here| registry.block_id(here) == registry.block_id(tick.state))
        };
        for (list, unused) in [
            (&mut pending.queued, &unused.queued),
            (&mut pending.random, &unused.random),
        ] {
            for tick in unused.iter().filter(stands) {
                if list.len() < MAX_TICKS {
                    push_heap(list, *tick);
                }
            }
        }
        chunk.set_pending_ticks(pending);
    }
    if !waiting.is_empty() {
        store_ours(chunk, waiting);
    }
}

/// Add `tick` to a list in the order of a heap.
fn push_heap(list: &mut Vec<PendingTick>, tick: PendingTick) {
    list.push(tick);
    let mut at = list.len() - 1;
    while at > 0 && list[(at - 1) / 2].ticks > tick.ticks {
        list.swap(at, (at - 1) / 2);
        at = (at - 1) / 2;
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

/// Take BDS's lists and ours out of a chunk that loaded: what waits, and what does so for
/// BDS alone. `None` when there was nothing.
fn take_pending(chunk: &mut Chunk) -> Option<(ChunkEvents, Unused)> {
    let pending = chunk.take_pending_ticks();
    if pending.is_empty() {
        return None;
    }
    let registry = BlockRegistry::vanilla();
    let rest = pending.rest.as_ref().map(Rest::bytes);
    let rest = rest.as_deref().and_then(read_rest);
    if pending.rest.is_some() && rest.is_none() {
        tracing::warn!(chunk = ?(chunk.x, chunk.z), "unreadable record of waiting blocks; skipping it");
    }
    let (names, rests) = rest.map_or((Vec::new(), [None; 2]), |(names, rests)| {
        (names, rests.map(Some))
    });
    let mut events = ChunkEvents::named(names);
    let mut unused = Unused::default();
    let lists = [
        (pending.queued, &mut unused.0.queued, rests[0]),
        (pending.random, &mut unused.0.random, rests[1]),
    ];
    let queues = lists.map(|(ticks, unused, rest)| {
        let mut first = Vec::with_capacity(ticks.len());
        for tick in ticks {
            let Some(block) = registry.get_by_runtime_id(tick.state) else {
                continue;
            };
            if grows_by_chance(block) {
                unused.push(tick);
                continue;
            }
            let (kind, number) = match registry.liquid_state(tick.state) {
                Some(liquid) => (Kind::Liquid, liquid_number(liquid.kind)),
                None if fire::is_fire(tick.state) => (Kind::Fire, block.block_id().0),
                None if falling::falls(block) => (Kind::Fall, block.block_id().0),
                None => (Kind::Look, block.block_id().0),
            };
            let what = events.number(Event {
                pos: tick.pos,
                kind,
                block: number,
            });
            first.extend(what.map(|what| (tick.ticks.min(LONGEST), what)));
        }
        Queue::decode(&first, rest)
            .or_else(|| {
                tracing::warn!(chunk = ?(chunk.x, chunk.z), "damaged record of waiting blocks; skipping it");
                Queue::decode(&first, None)
            })
            .unwrap_or_default()
    });
    let [queued, fires] = queues;
    Some((events.with(queued, fires), unused))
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
    let mut chunk = chunk.clone();
    let mut waiting = Vec::new();
    if let Some((mut events, _)) = take_pending(&mut chunk) {
        for fire in [false, true] {
            events.begin_at(0);
            for (due, what) in events.queue(fire).heap() {
                let event = events.event((chunk.x, chunk.z), what).unwrap();
                let wait = match event.kind {
                    Kind::Look => Wait::Look,
                    Kind::Fall => Wait::Fall,
                    Kind::Liquid => Wait::Liquid,
                    Kind::Fire => Wait::Fire,
                };
                waiting.push((event.pos, wait, due.max(0) as u64));
            }
        }
    }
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
    let pending = take_pending(&mut chunk.inner);
    if take_out(&mut chunk.inner, &mut waiting) || pending.is_some() {
        commands.entity(added.entity).insert(StoredWaits);
    }
    let (events, unused) = pending.unwrap_or_default();
    if !unused.0.is_empty() {
        commands.entity(added.entity).insert(unused);
    }
    let column = (chunk.inner.x, chunk.inner.z);
    let mut anew = Vec::new();
    let wait = |state: u32| wait_of(blocks.0.get_by_runtime_id(state)?, state);
    chunk.inner.for_each_block(
        |state| wait(state).is_some(),
        |pos, state| anew.extend(wait(state).map(|ticks| (pos, ticks))),
    );
    if waiting.is_empty() && anew.is_empty() && events.is_empty() {
        return;
    }
    commands.queue(move |world: &mut World| resume(world, column, events, waiting, anew));
}

fn resume(
    world: &mut World,
    column: Column,
    events: ChunkEvents,
    waiting: Vec<Waiting>,
    anew: Vec<(IVec3, u64)>,
) {
    let now = chunk_work::time_at(world, IVec3::new(column.0 << 4, 0, column.1 << 4));
    let mut lists = world.get_resource_or_init::<BlockEvents>();
    // One that was away for a while kept its waits, and they are newer.
    if lists.of(column).is_none() {
        lists.resume(column, events, now);
        let fires = lists.of(column).map(|events| {
            let list = events.queue(true).heap();
            list.filter_map(|(due, what)| {
                let event = events.event(column, what)?;
                (event.kind == Kind::Fire).then_some((event.pos, u64::try_from(due).unwrap_or(0)))
            })
            .collect::<Vec<_>>()
        });
        for (pos, wait, ticks) in &waiting {
            let kind = match wait {
                Wait::Look => Kind::Look,
                Wait::Fall => Kind::Fall,
                Wait::Liquid => Kind::Liquid,
                Wait::Fire => Kind::Fire,
                Wait::PulseOn | Wait::PulseOff | Wait::Power | Wait::Output => continue,
            };
            wait_as_before(world, *pos, kind, (*ticks).max(1));
        }
        fire::resume(world, &fires.unwrap_or_default());
        scheduled::wait_anew(world, anew);
    }
    redstone::resume(world, &waiting);
}

/// A wait out of a record we wrote before BDS's lists had it.
fn wait_as_before(world: &mut World, pos: IVec3, kind: Kind, ticks: u64) {
    let Some(state) = crate::entity::systems::BlockSource::block_at(&*world, pos) else {
        return;
    };
    let registry = BlockRegistry::vanilla();
    let liquid = registry.liquid_state(state);
    let block = match (kind, liquid) {
        (Kind::Liquid, Some(liquid)) => Some(liquid_number(liquid.kind)),
        _ => registry.block_id(state).map(|block| block.0),
    };
    // Powder beside water hardens at its look for ground.
    let kind = match kind {
        Kind::Liquid if liquid.is_none() => Kind::Fall,
        kind => kind,
    };
    if let Some(block) = block {
        let due = chunk_work::time_at(world, pos) + ticks;
        world
            .resource_mut::<BlockEvents>()
            .add(Event { pos, kind, block }, due);
        if kind == Kind::Fire {
            fire::resume(world, &[(pos, due)]);
        }
    }
}

#[cfg(test)]
mod tests;
