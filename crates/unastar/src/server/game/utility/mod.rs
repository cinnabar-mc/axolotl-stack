//! Blocks a player uses where they stand: campfires, lecterns, item frames,
//! composters, cauldrons, bells, note blocks, beehives and bee nests, and the
//! banners' block actors.
//!
//! What these blocks hold is in their state and in the block actor of their
//! chunk ([`super::block_actors`]), so it is saved and sent like every other
//! actor. Clicks, sounds, events and timings marked "captured" are compared
//! with BDS 1.26.51 in `tests.rs` (`testdata/bds-1.26.51-utility.json`).
//!
//! - [`used`]: a click on the block, before the held item is placed or used.
//! - [`punched`]: a player starts to break it (a lectern's book or a frame's
//!   item comes off first).
//! - [`breaking`]: the block goes; what it holds drops, and a banner drops as
//!   the banner it was.
//! - [`comparator_signal`]: what a comparator reads from the block actor.
//! - [`tick`]: cooking food and changes that wait for their tick.

mod banner;
mod beehive;
mod bell;
mod campfire;
mod cauldron;
mod composter;
mod frame;
mod lectern;
mod note_block;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacket;
use zuri_nbt::{NBTTag, tag};

use super::block_actors;
use super::types::{BlockRegistryResource, ItemRegistryResource};
use crate::block_entity::item_from_nbt;
use crate::entity::components::{GameMode, MainInventory, Position};
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::BlockChanged;

pub(crate) use banner::dress as dress_banner;
pub(crate) use bell::ring_powered as ring_powered_bell;
pub(crate) use campfire::{
    Campfires, announce as announce_campfire, watch_loaded as watch_loaded_campfires,
};
pub(crate) use lectern::turn_page;
pub(crate) use note_block::play as play_note_block;

/// `LevelEvent` of an item put on a campfire (captured) or in a frame.
const LEVEL_EVENT_ADD_ITEM: i32 = 1040;

/// How far from its eyes a player still turns a lectern's pages (ours: a
/// little more than the reach of a click, for a reader who drifted).
const READING_REACH: f64 = 8.0;

/// The group of a block of this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Campfire,
    Lectern,
    Frame,
    Composter,
    Cauldron,
    Bell,
    NoteBlock,
    Hive,
    Banner,
}

impl Kind {
    fn of(block: &BlockEntry) -> Option<Self> {
        Some(match block.block_id() {
            BlockId::CAMPFIRE | BlockId::SOUL_CAMPFIRE => Self::Campfire,
            BlockId::LECTERN => Self::Lectern,
            BlockId::FRAME | BlockId::GLOW_FRAME => Self::Frame,
            BlockId::COMPOSTER => Self::Composter,
            BlockId::CAULDRON => Self::Cauldron,
            BlockId::BELL => Self::Bell,
            BlockId::NOTEBLOCK => Self::NoteBlock,
            BlockId::BEEHIVE | BlockId::BEE_NEST => Self::Hive,
            BlockId::STANDING_BANNER | BlockId::WALL_BANNER => Self::Banner,
            _ => return None,
        })
    }
}

/// A click on one of these blocks.
struct Click {
    player: Entity,
    pos: IVec3,
    face: u8,
    block: BlockEntry,
    state: u32,
    held: Option<ItemStack>,
}

impl Click {
    fn int(&self, property: &str) -> i32 {
        int(&self.block, self.state, property)
    }
}

/// A click on the block at `pos`: `None` when the block does not react (the
/// click goes on to what is held), else whether BDS sends the click
/// corrections: after an item was used on the block, not after an empty hand
/// changed it (captured).
pub(crate) fn used(world: &mut World, player: Entity, pos: IVec3, face: u8) -> Option<bool> {
    let (block, state) = at(world, pos)?;
    let kind = Kind::of(&block)?;
    let click = Click {
        player,
        pos,
        face,
        block,
        state,
        held: super::item_use::held(world, player).map(|(_, stack)| stack),
    };
    match kind {
        Kind::Campfire => campfire::used(world, &click),
        Kind::Lectern => lectern::used(world, &click),
        Kind::Frame => frame::used(world, &click),
        Kind::Composter => composter::used(world, &click),
        Kind::Cauldron => cauldron::used(world, &click),
        Kind::Bell => bell::used(world, &click),
        Kind::NoteBlock => note_block::used(world, &click),
        Kind::Hive => beehive::used(world, &click),
        Kind::Banner => None,
    }
}

/// `player` starts to break the block at `pos`: whether something came off it
/// instead (that hit does not begin to break the block).
pub(crate) fn punched(world: &mut World, pos: IVec3) -> bool {
    match at(world, pos).and_then(|(block, _)| Kind::of(&block)) {
        Some(Kind::Lectern) => lectern::take_book(world, pos),
        Some(Kind::Frame) => frame::take_item(world, pos),
        _ => false,
    }
}

/// What a block about to go leaves behind.
#[derive(Default)]
pub(crate) struct Broken {
    /// The stack the block's own item drops as (a banner's colour and
    /// patterns).
    pub own: Option<ItemStack>,
    /// What it held.
    contents: Vec<ItemStack>,
}

impl Broken {
    /// Drop what the block at `pos` held.
    pub(crate) fn spill(self, world: &mut World, pos: IVec3) {
        for stack in self.contents {
            super::block_drops::pop_resource(world, pos, stack);
        }
    }
}

/// Before the block at `pos` and its actor go.
pub(crate) fn breaking(world: &mut World, pos: IVec3) -> Broken {
    let contents = match at(world, pos).and_then(|(block, _)| Kind::of(&block)) {
        Some(Kind::Campfire) => campfire::take_all(world, pos),
        Some(Kind::Lectern) => lectern::book(world, pos)
            .map(|(book, _)| book)
            .into_iter()
            .collect(),
        Some(Kind::Frame) => frame::item(world, pos).into_iter().collect(),
        Some(Kind::Banner) => {
            return Broken {
                own: banner::item(world, pos),
                contents: Vec::new(),
            };
        }
        _ => Vec::new(),
    };
    Broken {
        own: None,
        contents,
    }
}

/// What comparators read from block actors, kept until the block or its actor
/// changes: a comparator asks every tick, and the actor of a lectern holds a
/// whole book.
#[derive(Resource, Debug, Default)]
pub(crate) struct Readings(HashMap<IVec3, u8>);

/// Ticks after which all readings are worked out again, which forgets those of
/// unloaded chunks.
const READINGS_KEPT: u64 = 200;

/// Observer: a changed block is read again.
pub(crate) fn forget_reading(changed: On<BlockChanged>, mut readings: ResMut<Readings>) {
    readings.0.remove(&changed.event().block_pos);
}

/// What a comparator reads from the actor of the block at `pos`; `None` for a
/// block without such a reading.
pub(crate) fn comparator_signal(world: &mut World, pos: IVec3) -> Option<u8> {
    let kind = Kind::of(&at(world, pos)?.0)?;
    if !matches!(kind, Kind::Lectern | Kind::Frame) {
        return None;
    }
    let known = world
        .get_resource_or_init::<Readings>()
        .0
        .get(&pos)
        .copied();
    let signal = known.unwrap_or_else(|| match kind {
        Kind::Lectern => lectern::signal(world, pos),
        _ => frame::signal(world, pos),
    });
    if known.is_none() {
        world
            .get_resource_or_init::<Readings>()
            .0
            .insert(pos, signal);
    }
    Some(signal)
}

/// A change that waits for its tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    ComposterReady,
    LecternOff,
}

#[derive(Resource, Debug, Default)]
struct Scheduled {
    now: u64,
    due: BTreeMap<u64, Vec<(IVec3, Due)>>,
}

/// Do `due` at `pos` in the `ticks`th [`tick`] from now; from a click, the one
/// of its own tick is the first (captured on a composter, as on buttons).
fn schedule(world: &mut World, pos: IVec3, ticks: u64, due: Due) {
    let mut scheduled = world.get_resource_or_init::<Scheduled>();
    let at = scheduled.now + ticks;
    scheduled.due.entry(at).or_default().push((pos, due));
}

/// System (exclusive: edits chunks), once a server tick: food cooks and
/// waiting changes happen.
pub(crate) fn tick(world: &mut World) {
    let due = {
        let mut scheduled = world.get_resource_or_init::<Scheduled>();
        scheduled.now += 1;
        let forget = scheduled.now.is_multiple_of(READINGS_KEPT);
        let next = scheduled.now + 1;
        let later = scheduled.due.split_off(&next);
        let due = std::mem::replace(&mut scheduled.due, later);
        if forget {
            world.get_resource_or_init::<Readings>().0.clear();
        }
        due
    };
    for (pos, due) in due.into_values().flatten() {
        match due {
            Due::ComposterReady => composter::ready(world, pos),
            Due::LecternOff => lectern::end_pulse(world, pos),
        }
    }
    campfire::tick(world);
}

fn at(world: &World, pos: IVec3) -> Option<(BlockEntry, u32)> {
    let state = world.block_at(pos)?;
    let block = world
        .get_resource::<BlockRegistryResource>()?
        .0
        .get_by_runtime_id(state)?
        .clone();
    Some((block, state))
}

fn int(block: &BlockEntry, state: u32, property: &str) -> i32 {
    match block.state_value(state, property) {
        Some(StateValue::Int(value)) => value,
        _ => 0,
    }
}

fn bit(block: &BlockEntry, state: u32, property: &str) -> bool {
    matches!(block.state_value(state, property), Some(StateValue::Byte(value)) if value != 0)
}

/// Set `property` of the block `state` at `pos` to `value`.
fn set_state(world: &mut World, pos: IVec3, property: &str, value: StateValue) {
    let Some(next) =
        at(world, pos).and_then(|(block, state)| block.with_state_value(state, property, value))
    else {
        return;
    };
    super::blocks::set_block(world, pos, next, false);
}

/// The actor stored at `pos`, or the one BDS gives a freshly placed
/// `template`.
fn actor(world: &World, pos: IVec3, template: &str) -> Option<tag::Compound> {
    block_actors::read(world, pos).or_else(|| block_actors::default_compound(template, pos))
}

/// Store `actor` at `pos` and send it to everyone who sees the block.
fn store_actor(world: &mut World, pos: IVec3, actor: tag::Compound) {
    world.get_resource_or_init::<Readings>().0.remove(&pos);
    if let Some(stored) = block_actors::write(world, pos, actor) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
}

/// `BlockActorData` of the block at `pos` as stored, or as `template` is
/// placed.
fn actor_packet(world: &World, pos: IVec3, template: &str) -> Option<McpePacket> {
    let actor = BlockEntity::from_bedrock_compound(actor(world, pos, template)?).ok()?;
    Some(block_actors::data_packet(pos, &actor))
}

/// The stack `actor` keeps under `key`.
fn stack_in(world: &World, actor: &tag::Compound, key: &str) -> Option<ItemStack> {
    let Some(NBTTag::Compound(item)) = actor.0.get(key) else {
        return None;
    };
    item_from_nbt(
        item,
        &world.get_resource::<ItemRegistryResource>()?.0,
        &world.get_resource::<BlockRegistryResource>()?.0,
    )
}

/// Use up one of what `player` holds, outside creative. `result` takes its
/// place, or goes to the inventory when some of the stack is left. The answer
/// to the click shows the client its inventory.
fn exchange(world: &mut World, player: Entity, result: Option<ItemStack>) {
    if world.get::<GameMode>(player) == Some(&GameMode::Creative) {
        return;
    }
    let Some((slot, stack)) = super::item_use::held(world, player) else {
        return;
    };
    let rest = stack.grow(-1);
    let (kept, given) = if rest.is_empty() {
        (result.unwrap_or(rest), None)
    } else {
        (rest, result)
    };
    if let Some(mut inventory) = world.get_mut::<MainInventory>(player) {
        let _ = inventory.0.set_item(usize::from(slot), kept);
    }
    if let Some(given) = given {
        super::item_use::give_or_drop(world, player, given);
    }
}

/// Play the level sound `name` at `position`, made by no actor.
fn sound(world: &World, position: DVec3, name: &str, data: i32) {
    crate::entity::mob::net::sound::play_level_sound(world, None, position, name, data);
}

fn level_event(world: &World, position: DVec3, event: i32, data: i32) {
    crate::entity::mob::net::sound::level_event(world, position, event, data);
}

fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// Whether the eyes of `player`, alive, are within `reach` of the block at
/// `pos`.
fn reaches(world: &World, player: Entity, pos: IVec3, reach: f64) -> bool {
    let Some(eyes) = world.get::<Position>(player).map(|position| position.0) else {
        return false;
    };
    let block = pos.as_dvec3();
    world
        .get::<crate::entity::player_life::Dead>(player)
        .is_none()
        && eyes.is_finite()
        && eyes.distance_squared(eyes.clamp(block, block + DVec3::ONE)) <= reach * reach
}
