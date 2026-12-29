//! The liquid engine in the live world: it runs in each chunk's turn
//! ([`crate::server::game::chunk_work`]), block changes elsewhere wake the liquids
//! beside them, and buckets place and take sources through [`place_source`] and
//! [`take_source`].
//!
//! What the engine changes in a tick is sent when the tick ends, batched
//! per subchunk as BDS 1.26.51 does (liquid sweep captures): a subchunk with
//! one change gets an `UpdateBlock`, one with several an
//! `UpdateSubChunkBlocks` (block layer, then liquid layer), in the order the
//! changes happened; a position changed twice in a tick is sent once, with
//! its last state.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, UpdateSubChunkBlocksChangedInfo, UpdateSubChunkNetworkBlockInfo,
};
use jolyne::valentine::{
    McpePacket, UpdateBlockPacket, UpdateBlockSyncedPacket, UpdateSubChunkBlocksPacket,
};
use rand::Rng;

use super::{LiquidStates, LiquidTarget, Liquids, evaporate};
use crate::entity::components::PlayerSession;
use crate::entity::mob::net::flair::Flair;
use crate::entity::systems::BlockSource;
use crate::network::outbound::SharedPacket;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind};
use crate::server::game::block_update::UpdateTarget;
use crate::server::game::blocks;
use crate::server::game::chunk_work::{ChunkOrder, Column, Due};
use crate::server::game::types::BlockRegistryResource;
use crate::world::ecs::{BlockBroadcastEvent, ChunkManager, ChunkViewers, by_itself};

/// `UpdateBlock` flags BDS sends liquid changes with (neighbours | network).
const FLAGS: u32 = BlockBroadcastEvent::FLAGS;

/// The `sync_message` id of a change that is not the start or the end of a
/// falling block: none (all 2047 changes in the committed BDS 1.26.51 batches).
const NO_ACTOR: u64 = u64::MAX;

/// The actor a block became, or that became a block: the client swaps the two
/// in one frame. BDS 1.26.51 names it with every falling block's start and
/// landing (`falling/testdata/bds-falling-block.json`), and with nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActorSync {
    /// The actor's unique id.
    pub actor: i64,
    pub message: SyncMessage,
}

/// What happened between the block and the actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncMessage {
    /// The block is gone and the actor is there.
    BecameActor = 1,
    /// The actor is gone and the block is there.
    BecameBlock = 2,
}

/// One block change: the state stored in `layer` (0: the block, 1: the liquid
/// layer) at `pos`, and the `UpdateBlock` flags it is sent with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Change {
    pub pos: IVec3,
    pub layer: u32,
    pub state: u32,
    pub flags: u32,
    /// The falling block that left or landed with this change.
    pub sync: Option<ActorSync>,
}

/// The changes the engine made this tick, in order.
#[derive(Resource, Default)]
struct Batch {
    changes: Vec<Change>,
    /// The chunks are at work: what changes is sent when all are done.
    held: bool,
}

/// `LevelEvent` of lava that hardens in water or burns a block. BDS 1.26.51
/// sends it at the middle of the block with a thousand times the pitch: from
/// 1908 to 3336 in 474 recorded events, which is 2.6 give or take 0.8.
const LEVEL_EVENT_SOUND_FIZZ: i32 = 1004;
/// The most of them sent for one step (ours): a lake of lava under a `/fill`
/// of water hardens thousands of blocks at once.
const MAX_HISSES: usize = 64;

/// Where lava hissed since the last [`flush`].
#[derive(Resource, Default)]
struct Hisses(Vec<IVec3>);

fn hiss(world: &mut World, pos: IVec3) {
    let mut hisses = world.get_resource_or_insert_with(Hisses::default);
    if hisses.0.len() < MAX_HISSES {
        hisses.0.push(pos);
    }
}

/// How changes of one block in one batch are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeats {
    /// Once, with what it became.
    Merged,
    /// Each, in order: a piston's blocks (BDS 1.26.51 lists the place of a
    /// pushed stone as air and then as the arm).
    Listed,
}

/// The changes of one subchunk, in order.
struct Subchunk {
    origin: IVec3,
    changes: Vec<Change>,
    /// Where in `changes` a position, layer and flags are.
    places: HashMap<(IVec3, u32, u32), usize>,
}

impl Subchunk {
    /// Record `change`: a position and layer already changed this tick keeps
    /// its place and takes the new state. With other flags it is listed again
    /// (`/clone` lists what it copied after what it wrote).
    fn record(&mut self, change: Change, repeats: Repeats) {
        if repeats == Repeats::Listed {
            self.changes.push(change);
            return;
        }
        match self.places.entry((change.pos, change.layer, change.flags)) {
            Entry::Occupied(place) => self.changes[*place.get()] = change,
            Entry::Vacant(place) => {
                place.insert(self.changes.len());
                self.changes.push(change);
            }
        }
    }

    fn packet(&self, to_wire: &impl Fn(u32) -> u32) -> McpePacket {
        let position = |pos: IVec3| BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        };
        if let [only] = self.changes[..] {
            if let Some(sync) = only.sync {
                return McpePacket::from(UpdateBlockSyncedPacket {
                    block_position: position(only.pos),
                    block_runtime_id: to_wire(only.state),
                    flags: only.flags,
                    layer: only.layer,
                    unique_actor_id: sync.actor as u64,
                    actor_sync_message: sync.message as u64,
                });
            }
            return McpePacket::from(UpdateBlockPacket {
                block_position: position(only.pos),
                block_runtime_id: to_wire(only.state),
                flags: only.flags,
                layer: only.layer,
            });
        }
        let layer = |layer: u32| {
            self.changes
                .iter()
                .filter(|c| c.layer == layer)
                .map(|c| UpdateSubChunkNetworkBlockInfo {
                    pos: position(c.pos),
                    runtime_id: to_wire(c.state),
                    update_flags: c.flags,
                    sync_message_entity_unique_id: c
                        .sync
                        .map_or(NO_ACTOR, |sync| sync.actor as u64),
                    sync_message_message: c.sync.map_or(0, |sync| sync.message as u32),
                })
                .collect()
        };
        McpePacket::from(UpdateSubChunkBlocksPacket {
            sub_chunk_block_position: position(self.origin),
            blocks_changed: UpdateSubChunkBlocksChangedInfo {
                blocks_changed_standards: layer(0),
                blocks_changed_extras: layer(1),
            },
        })
    }
}

/// The live world as a liquid target. Block writes are stored and batched;
/// pops (block updates) and washes break blocks with their usual effects.
struct Live<'w>(&'w mut World);

impl BlockSource for Live<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.0.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        self.0.registry()
    }

    fn brightness_at(&self, pos: IVec3) -> Option<u8> {
        self.0.brightness_at(pos)
    }
}

impl UpdateTarget for Live<'_> {
    fn write(&mut self, pos: IVec3, state: u32) {
        // Told with [`flush`], so not with the tick's batch too.
        let Some(stored) = blocks::store_untold(self.0, pos, state, true) else {
            return;
        };
        let mut batch = self.0.get_resource_or_insert_with(Batch::default);
        batch.changes.push(Change {
            pos,
            layer: 0,
            state: stored.block,
            flags: FLAGS,
            sync: None,
        });
        if let Some(state) = stored.layer {
            batch.changes.push(Change {
                pos,
                layer: 1,
                state,
                flags: FLAGS,
                sync: None,
            });
        }
        crate::server::game::block_update::coral::changed(self.0, pos, false);
        crate::server::game::bubbles::changed(self.0, pos);
        crate::server::game::nature::changed(self.0, pos, false);
    }

    fn pop(&mut self, pos: IVec3, state: u32) {
        blocks::pop_unheld_block(self.0, pos, state);
        crate::server::game::block_update::settle(self.0, pos, false);
    }
}

impl LiquidTarget for Live<'_> {
    fn layer_at(&self, pos: IVec3) -> Option<u32> {
        blocks::layer_at(self.0, pos)
    }

    fn write_layer(&mut self, pos: IVec3, state: u32) {
        if blocks::store_layer(self.0, pos, state).is_some() {
            self.0
                .get_resource_or_insert_with(Batch::default)
                .changes
                .push(Change {
                    pos,
                    layer: 1,
                    state,
                    flags: FLAGS,
                    sync: None,
                });
        }
    }

    fn wash(&mut self, pos: IVec3, state: u32, kind: LiquidKind) {
        match kind {
            // Water breaks the block as if it had lost its support: it drops
            // what it then drops, but for a snow layer (`liquids/blocks.json`
            // lists the items).
            LiquidKind::Water => blocks::wash_block(self.0, pos, state),
            // Lava burns it: nothing drops.
            LiquidKind::Lava => {
                hiss(self.0, pos);
                blocks::write_block(self.0, pos, *crate::world::chunk::blocks::AIR, false);
                blocks::break_other_half(self.0, pos, state);
            }
        }
    }

    fn hiss(&mut self, pos: IVec3) {
        hiss(self.0, pos);
    }
}

fn registry_ready(world: &World) -> bool {
    world.contains_resource::<BlockRegistryResource>() && world.contains_resource::<ChunkManager>()
}

/// Start the engine on the liquid states the server resolved when it loaded;
/// `false` in a world without them (no liquids run there).
fn start_engine(world: &mut World) -> bool {
    if world.contains_resource::<Liquids>() {
        return true;
    }
    let Some(states) = world.get_resource::<LiquidStates>().cloned() else {
        return false;
    };
    let mut liquids = Liquids::new(states);
    liquids.lava = crate::dimension::rules(world).lava;
    world.insert_resource(liquids);
    true
}

/// The liquids that wait for their tick, and the ticks until it
/// (`crate::server::game::waits`).
pub(crate) fn left(world: &World) -> Vec<(IVec3, u64)> {
    world
        .get_resource::<Liquids>()
        .map_or_else(Vec::new, |liquids| liquids.waits.left(world))
}

/// Have the liquids of a chunk that loaded tick once those ticks are over.
pub(crate) fn resume(world: &mut World, waiting: &[(IVec3, u64)]) {
    if waiting.is_empty() || !start_engine(world) {
        return;
    }
    with_engine(world, |liquids, _| {
        for &(pos, ticks) in waiting {
            liquids.schedule(pos, ticks);
        }
    });
}

/// The chunks begin their work: keep what changes until [`send`].
pub(crate) fn hold(world: &mut World) {
    if registry_ready(world) {
        start_engine(world);
    }
    world.get_resource_or_init::<Batch>().held = true;
}

/// The chunks are done: send what changed.
pub(crate) fn send(world: &mut World) {
    world.get_resource_or_init::<Batch>().held = false;
    flush(world);
}

/// The first liquid of `chunk` whose time has come.
pub(crate) fn first(world: &World, chunk: Column, now: u64) -> Option<Due> {
    if !registry_ready(world) {
        return None;
    }
    world.get_resource::<Liquids>()?.waits.first(chunk, now)
}

/// The liquids of `chunk` whose time has come before `until`.
pub(crate) fn tick_chunk(world: &mut World, chunk: Column, _now: u64, until: Due) {
    by_itself(world, |world| {
        with_engine(world, |liquids, live| {
            liquids.tick_chunk(live, chunk, until)
        });
    });
}

/// A block at `pos` changed outside the engine (a player, a command, block
/// updates, a falling block landing): harden concrete powder set beside
/// water, and wake the liquids beside it. No-op while the engine itself runs
/// (its own changes wake their neighbours) and in a world without liquids.
pub(crate) fn note_change(world: &mut World, pos: IVec3) {
    let noted = with_engine(world, |liquids, live| {
        if !liquids.soak(live, pos) {
            liquids.changed(live, pos);
        }
    });
    if noted.is_some() {
        flush(world);
    }
}

/// Concrete powder at `pos` that no change has reached yet hardens when water
/// is above or beside it.
pub(crate) fn soak_powder(world: &mut World, pos: IVec3) {
    with_engine(world, |liquids, live| liquids.soak(live, pos));
    flush(world);
}

/// What `state` is once it is set at `pos`: concrete powder beside water is
/// concrete from the start, and clients never hear of the powder (BDS 1.26.51,
/// the packets of `liquids_powder_place.json`).
pub(crate) fn soaked_state(world: &mut World, pos: IVec3, state: u32) -> u32 {
    with_engine(world, |liquids, live| liquids.soaks(live, pos, state))
        .flatten()
        .unwrap_or(state)
}

/// The concrete the falling powder `state` becomes at `pos`, if it stops there
/// ([`Liquids::stops_in`]).
pub(crate) fn stops_falling(world: &mut World, pos: IVec3, state: u32) -> Option<u32> {
    with_engine(world, |liquids, live| liquids.stops_in(live, pos, state)).flatten()
}

/// Run `ask` on the engine, if there is one and it is not running itself.
fn with_engine<R>(
    world: &mut World,
    ask: impl FnOnce(&mut Liquids, &mut Live<'_>) -> R,
) -> Option<R> {
    if !registry_ready(world) || !world.contains_resource::<Liquids>() {
        return None;
    }
    let clock = world
        .get_resource::<ChunkOrder>()
        .map(|order| order.clock().clone());
    Some(world.resource_scope(|world, mut liquids: Mut<Liquids>| {
        liquids.clock = clock.unwrap_or_default();
        ask(&mut liquids, &mut Live(world))
    }))
}

/// What became of the liquid of a bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Poured {
    /// Its source is there.
    Placed,
    /// It went up in steam, and changed nothing.
    Evaporated,
}

/// What a filled bucket does at `pos` (the block the liquid goes into):
/// water goes into the liquid layer of a block that holds water; otherwise
/// the source replaces air, a liquid, or a block the liquid would break.
/// The source then wakes (it flows 5 or 30 ticks later) and its neighbours
/// hear of the change. Water where it does not last ([`evaporate`]) goes the
/// moment it could be placed; the caller sounds [`evaporate::fizz`]. Returns
/// `None`, changing nothing, when the source cannot go there.
pub(crate) fn place_source(world: &mut World, pos: IVec3, kind: LiquidKind) -> Option<Poured> {
    if !registry_ready(world) {
        return None;
    }
    let state = world.block_at(pos)?;
    let evaporates = kind == LiquidKind::Water && evaporate::evaporates(world);
    let registry = Arc::clone(&world.resource::<BlockRegistryResource>().0);
    let air = *crate::world::chunk::blocks::AIR;
    let source_state = match kind {
        LiquidKind::Water => *crate::world::chunk::blocks::WATER,
        LiquidKind::Lava => *crate::world::chunk::blocks::LAVA,
    };
    let in_layer = kind == LiquidKind::Water
        && registry.liquid_state(state).is_none()
        && super::holds_water(&registry, state);
    if in_layer {
        if blocks::layer_at(world, pos).is_some_and(|layer| layer != air) {
            return None;
        }
        if evaporates {
            return Some(Poured::Evaporated);
        }
        let chunk = blocks::store_layer(world, pos, source_state)?;
        let stored = blocks::Stored {
            chunk,
            block: state,
            layer: Some(source_state),
        };
        send_layer(world, &stored, pos);
        crate::server::game::block_update::world_changed(world, pos, false);
        crate::server::game::item_use::on_block::put_out(world, pos);
    } else {
        let replaceable = state == air
            || registry.liquid_state(state).is_some()
            || matches!(
                super::reaction(&registry, state, kind),
                Some(unastar_data::liquids::Reaction::Breaks(_))
            );
        if !replaceable {
            return None;
        }
        if evaporates {
            return Some(Poured::Evaporated);
        }
        if state != air && registry.liquid_state(state).is_none() {
            match kind {
                LiquidKind::Water => blocks::wash_block(world, pos, state),
                LiquidKind::Lava => blocks::pop_block(world, pos, state),
            }
        }
        blocks::write_block(world, pos, source_state, false);
        crate::server::game::block_update::world_changed(world, pos, false);
    }
    wake_placed(world, pos);
    Some(Poured::Placed)
}

/// What an empty bucket does at `pos`: take a still source there (the block
/// itself, or water in a block's liquid layer). Returns the kind taken.
pub(crate) fn take_source(world: &mut World, pos: IVec3) -> Option<LiquidKind> {
    if !registry_ready(world) {
        return None;
    }
    let state = world.block_at(pos)?;
    let registry = Arc::clone(&world.resource::<BlockRegistryResource>().0);
    let air = *crate::world::chunk::blocks::AIR;
    if let Some(liquid) = registry.liquid_state(state) {
        if liquid.depth != 0 {
            return None;
        }
        blocks::set_block(world, pos, air, false);
        return Some(liquid.kind);
    }
    // A bucket gets no water out of kelp and seagrass (Java Edition).
    if registry.is(state, BlockId::KELP) || registry.is(state, BlockId::SEAGRASS) {
        return None;
    }
    let layer = blocks::layer_at(world, pos)?;
    let liquid = registry.liquid_state(layer)?;
    if liquid.depth != 0 {
        return None;
    }
    let chunk = blocks::store_layer(world, pos, air)?;
    let stored = blocks::Stored {
        chunk,
        block: state,
        layer: Some(air),
    };
    send_layer(world, &stored, pos);
    if registry.is(state, BlockId::BUBBLE_COLUMN) {
        // Nothing is left of it without its water.
        blocks::set_block(world, pos, air, false);
    } else {
        crate::server::game::block_update::world_changed(world, pos, false);
    }
    Some(liquid.kind)
}

/// Take the water at `pos` away, whatever its depth: the block itself, or what
/// is in a block's liquid layer. Whether there was some. The caller tells the
/// blocks around, once it has all it wants.
pub(crate) fn drain(world: &mut World, pos: IVec3) -> bool {
    if !registry_ready(world) {
        return false;
    }
    let is_water = |world: &World, state: u32| {
        let liquid = world.registry().liquid_state(state);
        liquid.is_some_and(|liquid| liquid.kind == LiquidKind::Water)
    };
    let air = *crate::world::chunk::blocks::AIR;
    let Some(state) = world.block_at(pos) else {
        return false;
    };
    if is_water(world, state) {
        blocks::write_block(world, pos, air, false);
        return true;
    }
    if !blocks::layer_at(world, pos).is_some_and(|layer| is_water(world, layer)) {
        return false;
    }
    let Some(chunk) = blocks::store_layer(world, pos, air) else {
        return false;
    };
    blocks::show_layer(world, chunk, pos);
    true
}

/// A source was just put at `pos` by a bucket or broken ice: it ticks after its delay
/// (lava touching water hardens at once).
pub(super) fn wake_placed(world: &mut World, pos: IVec3) {
    if !start_engine(world) {
        return;
    }
    with_engine(world, |liquids, live| {
        liquids.placed(live, pos);
        liquids.changed(live, pos);
    });
    flush(world);
}

/// Send the liquid layer of `stored` at `pos`, without its block, to the chunk's
/// viewers.
pub(crate) fn send_layer(world: &World, stored: &blocks::Stored, pos: IVec3) {
    let Some(layer) = stored.layer else {
        return;
    };
    let packet = SharedPacket::new(UpdateBlockPacket {
        block_position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        block_runtime_id: crate::server::game::types::block_network_ids(world).to_wire(layer),
        flags: FLAGS,
        layer: 1,
    });
    if let Some(viewers) = world.get::<ChunkViewers>(stored.chunk) {
        for viewer in viewers.iter() {
            if let Some(session) = world.get::<PlayerSession>(viewer) {
                let _ = session.share(&packet);
            }
        }
    }
}

/// The packets for this tick's changes, per subchunk in the order of each
/// subchunk's first change (see the module docs), with the chunk each
/// belongs to.
pub(crate) fn batch_packets(
    changes: &[Change],
    repeats: Repeats,
    to_wire: impl Fn(u32) -> u32,
) -> Vec<((i32, i32), McpePacket)> {
    let mut subchunks: Vec<Subchunk> = Vec::new();
    for change in changes {
        let origin = (change.pos >> 4) << 4;
        let index = match subchunks.iter().position(|s| s.origin == origin) {
            Some(index) => index,
            None => {
                subchunks.push(Subchunk {
                    origin,
                    changes: Vec::new(),
                    places: HashMap::new(),
                });
                subchunks.len() - 1
            }
        };
        subchunks[index].record(*change, repeats);
    }
    subchunks
        .iter()
        .map(|s| ((s.origin.x >> 4, s.origin.z >> 4), s.packet(&to_wire)))
        .collect()
}

/// Send the batched changes to each subchunk's chunk viewers, and where lava
/// hissed, unless they are held.
fn flush(world: &mut World) {
    if world
        .get_resource::<Batch>()
        .is_some_and(|batch| batch.held)
    {
        return;
    }
    let hisses = world
        .get_resource_mut::<Hisses>()
        .map(|mut hisses| std::mem::take(&mut hisses.0))
        .unwrap_or_default();
    for pos in hisses {
        let rng = &mut world.get_resource_or_init::<Flair>().0;
        let pitch = 2.6 + (rng.r#gen::<f32>() - rng.r#gen::<f32>()) * 0.8;
        crate::entity::mob::net::sound::level_event(
            world,
            pos.as_dvec3() + glam::DVec3::splat(0.5),
            LEVEL_EVENT_SOUND_FIZZ,
            (pitch * 1000.0) as i32,
        );
    }
    let Some(batch) = world
        .get_resource_mut::<Batch>()
        .map(|mut batch| std::mem::take(&mut batch.changes))
    else {
        return;
    };
    // While the changes were held a command or the circuit may have put something else
    // there, and told it: what is there now is sent, never what flowed there before.
    let batch: Vec<Change> = batch
        .into_iter()
        .filter_map(|change| {
            let layer = u8::try_from(change.layer).ok()?;
            let state = blocks::together::state_now(world, change.pos, layer)?;
            Some(Change { state, ..change })
        })
        .collect();
    if batch.is_empty() {
        return;
    }
    // What was held back is older than what flowed there since.
    blocks::together::tell(world);
    send_batch(world, &batch, Repeats::Merged);
}

/// Send `changes`, batched per subchunk, to the chunks' viewers.
pub(crate) fn send_batch(world: &World, changes: &[Change], repeats: Repeats) {
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return;
    };
    // Nothing is packed for chunks nobody sees.
    let seen = |pos: IVec3| {
        chunks
            .get_by_coords(pos.x >> 4, pos.z >> 4)
            .and_then(|chunk| world.get::<ChunkViewers>(chunk))
            .is_some_and(|viewers| !viewers.is_empty())
    };
    if !changes.iter().any(|change| seen(change.pos)) {
        return;
    }
    let network = crate::server::game::types::block_network_ids(world);
    for ((cx, cz), packet) in batch_packets(changes, repeats, |state| network.to_wire(state)) {
        let Some(chunk) = chunks.get_by_coords(cx, cz) else {
            continue;
        };
        if let Some(viewers) = world.get::<ChunkViewers>(chunk) {
            let packet = SharedPacket::new(packet);
            for viewer in viewers.iter() {
                if let Some(session) = world.get::<PlayerSession>(viewer) {
                    let _ = session.share(&packet);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::game::capture_replay::Replay;
    use crate::world::chunk::blocks::{STONE, WATER};

    /// A world may hold `flowing_lava`, which BDS never sets: it runs and burns out like
    /// lava, and what it lets out is lava.
    #[test]
    fn flowing_lava_of_an_old_world_runs_like_lava() {
        let runs = |name: &str| {
            let mut h = Replay::new();
            let at = IVec3::new(3, -60, 0);
            h.set(at, name);
            // It lies still until something beside it changes.
            note_change(h.world(), at + IVec3::Y);
            for _ in 0..95 {
                h.tick();
            }
            let depth = |h: &mut Replay, x: i32| {
                let world = h.world();
                let state = world.block_at(at + IVec3::X * x).unwrap();
                let liquid = world.registry().liquid_state(state)?;
                Some((liquid.kind == LiquidKind::Lava, liquid.depth))
            };
            [0, 1, 2, 3].map(|x| depth(&mut h, x))
        };
        let lava = runs("minecraft:lava");
        assert_eq!(lava[0], Some((true, 0)));
        assert!(lava[1].is_some());
        assert_eq!(runs("minecraft:flowing_lava"), lava);
    }

    /// The players around are told of a plant's own water by that name, as BDS tells them
    /// (`liquids_logged.json`, `self_watered`).
    #[test]
    fn clients_hear_the_name_of_a_plants_own_water() {
        use jolyne::valentine::McpePacketData;
        for plant in ["minecraft:kelp", "minecraft:seagrass"] {
            let mut h = Replay::new();
            h.drain();
            h.set(IVec3::new(3, -60, 0), plant);
            h.tick();
            let told: Vec<u32> = h
                .drain()
                .into_iter()
                .flat_map(|packet| match packet {
                    McpePacketData::UpdateBlockPacket(update) if update.layer == 1 => {
                        vec![update.block_runtime_id]
                    }
                    McpePacketData::UpdateSubChunkBlocksPacket(update) => {
                        let extras = &update.blocks_changed.blocks_changed_extras;
                        extras.iter().map(|change| change.runtime_id).collect()
                    }
                    _ => Vec::new(),
                })
                .collect();
            let own = *crate::world::chunk::blocks::FLOWING_WATER;
            let own = crate::server::game::types::block_network_ids(h.world()).to_wire(own);
            assert_eq!(told.last(), Some(&own), "{plant}");
        }
    }

    /// What the engine puts into a bubble column (lava that hardened) ends the
    /// bubbles above it, as any other block does.
    #[test]
    fn a_block_the_liquids_make_ends_a_bubble_column() {
        let mut h = Replay::new();
        let floor = IVec3::new(3, -61, 0);
        for up in 1..=4 {
            h.set(floor + IVec3::Y * up, "minecraft:water");
        }
        h.set(floor, "minecraft:soul_sand");
        let bubbles = |h: &mut Replay, up| {
            let world = h.world();
            let state = world.block_at(floor + IVec3::Y * up).unwrap();
            world.registry().is(state, BlockId::BUBBLE_COLUMN)
        };
        assert!((1..=4).all(|up| bubbles(&mut h, up)));
        Live(h.world()).write(floor + IVec3::Y * 2, *STONE);
        assert!(bubbles(&mut h, 1));
        for up in 3..=4 {
            let above = h.world().block_at(floor + IVec3::Y * up);
            assert_eq!(above, Some(*WATER));
        }
    }
}
