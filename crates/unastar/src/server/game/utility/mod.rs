//! Blocks a player uses where they stand: campfires, lecterns, item frames,
//! composters, cauldrons, bells, note blocks, beehives and bee nests, shelves,
//! chiseled bookshelves, decorated pots, what a brush uncovers, and the banners'
//! block actors.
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
//! - [`tick`]: cooking food, turned pages and items, and changes that wait for
//!   their tick.
//!
//! Everyone around sees what these blocks hold, and a client chooses how often
//! it changes. So a block keeps an item only up to [`MAX_SHOWN_BYTES`]
//! ([`kept`]), a player moves few items a tick, however many pages or frames it
//! turns in a tick make one change each, and a changed actor goes out once a
//! tick at most, within what a chunk may send ([`show_changes`]).

mod banner;
pub(crate) mod bed;
mod beehive;
mod bell;
mod bookshelf;
mod brushable;
pub(super) mod campfire;
mod cauldron;
mod composter;
mod frame;
mod lectern;
mod note_block;
mod pot;
mod shelf;
#[cfg(test)]
mod tests;
mod vault;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3, Vec3};
use jolyne::valentine::McpePacket;
use zuri_nbt::{NBTTag, tag};

use super::block_actors;
use super::types::{BlockRegistryResource, ItemRegistryResource};
use crate::block_entity::item_from_nbt;
use crate::entity::components::{GameMode, MainInventory, Position};
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::user_data::{MAX_SHOWN_BYTES, fits};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::Chunk;
use crate::world::ecs::{BlockChanged, ChunkData, world_to_chunk_coords, world_to_local_coords};

pub(crate) use banner::dress as dress_banner;
pub(crate) use bed::dress as dress_bed;
pub(crate) use bell::ring_powered as ring_powered_bell;
pub(crate) use brushable::{brush, is_suspicious};
pub(crate) use cauldron::{holds_lava, is_mixed as is_mixed_cauldron};
pub(crate) use composter::{empty_composter, fill_composter};
pub(crate) use lectern::turn_page;
pub(crate) use note_block::play as play_note_block;
pub(crate) use pot::{dress as dress_pot, shattered};
pub(crate) use shelf::{is_shelf, powered as shelf_powered, unpowered as shelf_unpowered};
pub(crate) use vault::{
    fell_asleep as put_vault_to_sleep, pay as pay_from_vault, rewarded as rewarded_by_vault,
    show as show_vault,
};

/// `LevelEvent` of an item put on a campfire (captured) or in a frame.
const LEVEL_EVENT_ADD_ITEM: i32 = 1040;

/// How far from its eyes a player still turns a lectern's pages (ours: a
/// little more than the reach of a click, for a reader who drifted).
const READING_REACH: f64 = 8.0;

/// The largest actor sent again when it changes; one of an older world may hold
/// more, and is seen only with its chunk.
const MAX_ACTOR_BYTES: usize = 2 * MAX_SHOWN_BYTES;
/// Bytes of changed actors a chunk sends its viewers in a tick before the rest
/// waits: a full book goes out about twice a second.
const CHUNK_BYTES_PER_TICK: usize = 8 * 1024;
/// Items a player puts on or takes off these blocks in a tick; more clicks and
/// hits do nothing.
const MOVES_PER_TICK: u8 = 4;

/// Add what these blocks need to a server's world.
pub(crate) fn install(world: &mut World) {
    world.init_resource::<Loaded>();
    world.init_resource::<Readings>();
    world.add_observer(watch_loaded);
    world.add_observer(watch_hives);
    world.add_observer(forget_reading);
}

/// Campfires, lecterns, jukeboxes, hives and rotting composters of chunks loaded since
/// the last tick, and the blocks that became a hive in it.
#[derive(Resource, Debug, Default)]
struct Loaded {
    blocks: Vec<IVec3>,
    hives: Vec<IVec3>,
}

/// Whether the block state `state` is a beehive or bee nest.
fn is_hive(blocks: &BlockRegistry, state: u32) -> bool {
    [BlockId::BEEHIVE, BlockId::BEE_NEST]
        .into_iter()
        .filter_map(|id| blocks.get(id.0))
        .any(|hive| (hive.min_state_id..=hive.max_state_id).contains(&state))
}

/// Whether the block state `state` is a hive or a composter that rots.
fn waits_without_actor(blocks: &BlockRegistry, state: u32) -> bool {
    is_hive(blocks, state)
        || blocks
            .get(BlockId::COMPOSTER.0)
            .filter(|block| (block.min_state_id..=block.max_state_id).contains(&state))
            .is_some_and(|block| composter::is_rotting(block, state))
}

/// Every hive and rotting composter of `chunk`: the generators leave nests without
/// an actor and composters have none, so they are found by their block, in the
/// sections whose palette has one.
fn waiting_of(chunk: &Chunk, blocks: &BlockRegistry, out: &mut Vec<IVec3>) {
    let sections = chunk.block_bounds().step_by(16);
    for bottom in sections {
        if !chunk.section_may_contain(bottom, |state| waits_without_actor(blocks, state)) {
            continue;
        }
        for y in bottom..bottom + 16 {
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                let pos = IVec3::new(chunk.x * 16 + x, y, chunk.z * 16 + z);
                let (local_x, local_y, local_z) = world_to_local_coords(pos.x, pos.y, pos.z);
                if waits_without_actor(blocks, chunk.get_block(local_x, local_y, local_z)) {
                    out.push(pos);
                }
            }
        }
    }
}

/// Observer: note a block that became a hive.
fn watch_hives(
    changed: On<BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut loaded: ResMut<Loaded>,
) {
    let Some(blocks) = blocks else {
        return;
    };
    let change = changed.event();
    let became = |is: fn(&BlockRegistry, u32) -> bool| {
        is(&blocks.0, change.new_block) && !is(&blocks.0, change.old_block)
    };
    if became(is_hive) {
        loaded.hives.push(change.block_pos);
    }
}

/// Observer: note the campfires, lecterns, jukeboxes, hives and rotting composters of a chunk
/// that loads.
fn watch_loaded(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut loaded: ResMut<Loaded>,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(add.entity), blocks) else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let [x, y, z] = actor.position();
        let (local_x, local_y, local_z) = world_to_local_coords(x, y, z);
        let state = chunk.inner.get_block(local_x, local_y, local_z);
        let wakes = blocks.0.get_by_runtime_id(state).is_some_and(|block| {
            block.block_id() == BlockId::JUKEBOX
                || matches!(Kind::of(block), Some(Kind::Campfire | Kind::Lectern))
                || is_suspicious(block)
        });
        if wakes {
            loaded.blocks.push(IVec3::new(x, y, z));
        }
    }
    waiting_of(&chunk.inner, &blocks.0, &mut loaded.blocks);
}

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
    Shelf,
    Bookshelf,
    Pot,
    Vault,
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
            BlockId::CHISELED_BOOKSHELF => Self::Bookshelf,
            BlockId::DECORATED_POT => Self::Pot,
            BlockId::VAULT => Self::Vault,
            _ if is_shelf(&block.string_id) => Self::Shelf,
            _ => return None,
        })
    }
}

/// A click on one of these blocks.
struct Click {
    player: Entity,
    pos: IVec3,
    face: u8,
    /// Where on the block, from its lowest corner.
    point: Vec3,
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
pub(crate) fn used(
    world: &mut World,
    player: Entity,
    pos: IVec3,
    (face, point): (u8, Vec3),
) -> Option<bool> {
    let (block, state) = at(world, pos)?;
    let kind = Kind::of(&block)?;
    let click = Click {
        player,
        pos,
        face,
        point,
        block,
        state,
        held: super::item_use::held(world, player).map(|(_, stack)| stack),
    };
    let used = match kind {
        Kind::Campfire => campfire::used(world, &click),
        Kind::Lectern => lectern::used(world, &click),
        Kind::Frame => frame::used(world, &click),
        Kind::Composter => composter::used(world, &click),
        Kind::Cauldron => cauldron::used(world, &click),
        Kind::Bell => bell::used(world, &click),
        Kind::NoteBlock => note_block::used(world, &click),
        Kind::Hive => beehive::used(world, &click),
        Kind::Shelf => shelf::used(world, &click),
        Kind::Bookshelf => bookshelf::used(world, &click),
        Kind::Pot => pot::used(world, &click),
        Kind::Vault => vault::used(world, &click),
        Kind::Banner => None,
    };
    let changed = match kind {
        Kind::Campfire | Kind::Composter | Kind::Cauldron => used.is_some(),
        Kind::Shelf | Kind::Bookshelf | Kind::Pot | Kind::Vault => used == Some(true),
        _ => false,
    };
    if changed {
        use super::vibration::{GameEvent, at_block};
        at_block(world, pos, GameEvent::BlockChange, Some(player));
    }
    used
}

/// Whether a click may change the block at `pos` for good: it takes an item, turns or
/// is tuned. A bell only rings, a vault pays who has its key and a lectern with a book
/// is read.
pub(crate) fn changed_by_click(world: &World, pos: IVec3) -> bool {
    match at(world, pos).and_then(|(block, _)| Kind::of(&block)) {
        None | Some(Kind::Bell | Kind::Vault | Kind::Banner) => false,
        Some(Kind::Lectern) => lectern::book(world, pos).is_none(),
        Some(_) => true,
    }
}

/// What the item frame at `pos` shows.
pub(crate) fn framed_item(world: &World, pos: IVec3) -> Option<ItemStack> {
    frame::item(world, pos)
}

/// `player` starts to break the block at `pos`: whether something came off it
/// instead (that hit does not begin to break the block).
pub(crate) fn punched(world: &mut World, player: Entity, pos: IVec3) -> bool {
    if !holds_item(world, pos) {
        return false;
    }
    if !may_move_item(world, player) {
        return true;
    }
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
    /// Who lived in it, and the block's item with them inside: they go with
    /// one of the two, never both.
    bees: Vec<beehive::Occupant>,
    with_bees: Option<ItemStack>,
}

impl Broken {
    /// Drop what the block at `pos` held.
    pub(crate) fn spill(self, world: &mut World, pos: IVec3) {
        for stack in self.contents {
            super::block_drops::pop_resource(world, pos, stack);
        }
        beehive::spill(world, pos, &self.bees);
    }

    /// A player broke the block with `tool`: with silk touch the bees stay in
    /// the item.
    pub(crate) fn broken_with(&mut self, world: &World, tool: Option<&ItemStack>) {
        if beehive::takes_bees(world, tool)
            && let Some(item) = self.with_bees.take()
        {
            self.own = Some(item);
            self.bees.clear();
        }
    }
}

/// Before the block at `pos` and its actor go. Whatever breaks a block asks
/// here, so a jukebox and a flower pot give back what they hold too.
pub(crate) fn breaking(world: &mut World, pos: IVec3) -> Broken {
    super::jukebox::before_break(world, pos);
    let own = super::golem_statue::item(world, pos).or_else(|| bed::item(world, pos));
    if own.is_some() {
        return Broken {
            own,
            ..Broken::default()
        };
    }
    let contents = match at(world, pos).and_then(|(block, _)| Kind::of(&block)) {
        Some(Kind::Campfire) => campfire::take_all(world, pos),
        Some(Kind::Lectern) => lectern::book(world, pos).into_iter().collect(),
        Some(Kind::Frame) => frame::item(world, pos).into_iter().collect(),
        Some(Kind::Shelf) => shelf::breaking(world, pos),
        Some(Kind::Bookshelf) => bookshelf::take_all(world, pos),
        Some(Kind::Vault) => vault::contents(world, pos),
        Some(Kind::Pot) => {
            return Broken {
                own: pot::item(world, pos),
                contents: pot::held(world, pos).into_iter().collect(),
                ..Broken::default()
            };
        }
        Some(Kind::Banner) => {
            return Broken {
                own: banner::item(world, pos),
                ..Broken::default()
            };
        }
        Some(Kind::Hive) => {
            let (bees, with_bees) = beehive::take_all(world, pos);
            return Broken {
                bees,
                with_bees,
                ..Broken::default()
            };
        }
        _ => super::flower_pots::plant(world, pos).into_iter().collect(),
    };
    Broken {
        contents,
        ..Broken::default()
    }
}

/// Put `count` new bees into the nest at `pos`, which hangs on a tree that just
/// grew.
pub(crate) fn populate_nest(world: &mut World, pos: IVec3, count: usize) {
    beehive::populate(world, pos, count);
}

/// `bee` flew home to the hive at `pos`.
pub(crate) fn bee_returned(world: &mut World, bee: Entity, pos: IVec3) {
    beehive::returned(world, bee, pos);
}

/// The block `block` was placed at `pos` by `player`: a hive keeps the bees of
/// its item. Returns whether it is a hive.
pub(crate) fn placed_hive(
    world: &mut World,
    held: Option<&ItemStack>,
    pos: IVec3,
    block: &BlockEntry,
) -> bool {
    let hive = Kind::of(block) == Some(Kind::Hive);
    if hive {
        beehive::placed(world, pos, held);
    }
    hive
}

/// A dispenser uses `stack` on the hive in front of it: what is left of the
/// honey's container, `None` when there is no honey to take.
pub(crate) fn dispensed_at_hive(
    world: &mut World,
    pos: IVec3,
    stack: &ItemStack,
) -> Option<ItemStack> {
    match stack.item_id() {
        "minecraft:shears" => beehive::sheared_by_dispenser(world, pos).then(ItemStack::empty),
        "minecraft:glass_bottle" => beehive::bottled_by_dispenser(world, pos),
        _ => None,
    }
}

/// The composter at `pos` was filled or emptied by nobody.
fn composter_heard(world: &mut World, pos: IVec3) {
    use super::vibration::{GameEvent, at_block};
    at_block(world, pos, GameEvent::BlockChange, None);
}

/// A hopper or dropper puts one of `stack` into the composter, pot or jukebox at `pos`,
/// `from_above` or from a side; `None` when neither stands there, else whether it
/// took it. A composter is fed from above alone.
pub(crate) fn fed(
    world: &mut World,
    pos: IVec3,
    stack: &ItemStack,
    from_above: bool,
) -> Option<bool> {
    let Some(kind) = at(world, pos).and_then(|(block, _)| Kind::of(&block)) else {
        return super::jukebox::fed(world, pos, stack);
    };
    match kind {
        Kind::Composter => {
            let taken = from_above && composter::insert(world, pos, stack);
            if taken {
                composter_heard(world, pos);
            }
            Some(taken)
        }
        Kind::Pot => Some(pot::insert(world, pos, stack)),
        _ => None,
    }
}

/// A hopper takes one item out of the composter, pot or jukebox at `pos`, if `takes` has
/// room for it; `None` when neither stands there, else whether it did.
pub(crate) fn emptied(
    world: &mut World,
    pos: IVec3,
    takes: impl FnOnce(&ItemStack) -> bool,
) -> Option<bool> {
    let Some(kind) = at(world, pos).and_then(|(block, _)| Kind::of(&block)) else {
        return super::jukebox::emptied(world, pos, takes);
    };
    match kind {
        Kind::Composter => {
            let taken = composter::extract(world, pos, takes);
            if taken {
                composter_heard(world, pos);
            }
            Some(taken)
        }
        Kind::Pot => Some(pot::extract(world, pos, takes)),
        _ => None,
    }
}

/// What comparators read from block actors, kept until the block or its actor
/// changes: a comparator asks every tick, and the actor of a lectern holds a
/// whole book.
#[derive(Resource, Debug, Default)]
struct Readings(HashMap<IVec3, u8>);

/// Ticks after which all readings are worked out again, which forgets those of
/// unloaded chunks.
const READINGS_KEPT: u64 = 200;

/// Observer: a changed block is read again.
fn forget_reading(changed: On<BlockChanged>, mut readings: ResMut<Readings>) {
    readings.0.remove(&changed.event().block_pos);
}

/// Another actor was put at `pos`: its reading is taken again.
pub(crate) fn forget(world: &mut World, pos: IVec3) {
    if let Some(mut readings) = world.get_resource_mut::<Readings>() {
        readings.0.remove(&pos);
    }
}

/// What a comparator reads from the actor of the block at `pos`; `None` for a
/// block without such a reading.
pub(crate) fn comparator_signal(world: &mut World, pos: IVec3) -> Option<u8> {
    let kind = Kind::of(&at(world, pos)?.0)?;
    if !matches!(
        kind,
        Kind::Lectern | Kind::Frame | Kind::Shelf | Kind::Bookshelf | Kind::Pot
    ) {
        return None;
    }
    let known = world
        .get_resource_or_init::<Readings>()
        .0
        .get(&pos)
        .copied();
    let signal = known.unwrap_or_else(|| match kind {
        Kind::Lectern => lectern::signal(world, pos),
        Kind::Shelf => shelf::signal(world, pos),
        Kind::Bookshelf => bookshelf::signal(world, pos),
        Kind::Pot => pot::signal(world, pos),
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

/// Whether the lectern or frame at `pos` holds something, without reading it
/// again for every click.
fn holds_item(world: &mut World, pos: IVec3) -> bool {
    comparator_signal(world, pos).is_some_and(|signal| signal > 0)
}

/// Items each player moved since the last tick.
#[derive(Resource, Debug, Default)]
struct Moves(HashMap<Entity, u8>);

/// Count an item `player` puts on or takes off a block; whether it still may.
fn may_move_item(world: &mut World, player: Entity) -> bool {
    let mut moves = world.get_resource_or_init::<Moves>();
    let count = moves.0.entry(player).or_default();
    *count = count.saturating_add(1);
    *count <= MOVES_PER_TICK
}

/// One of `stack` as a block keeps it; `None` when its user data has more than
/// `max_bytes` or nests too deep.
fn kept(stack: &ItemStack, max_bytes: usize) -> Option<ItemStack> {
    stack
        .nbt()
        .is_none_or(|data| fits(data, max_bytes))
        .then(|| stack.clone().with_count(1).with_net_id(0))
}

/// Block actors whose viewers have not seen them as they are now.
#[derive(Resource, Debug, Default)]
struct Unseen {
    /// Oldest change first.
    queue: VecDeque<IVec3>,
    queued: HashSet<IVec3>,
    /// Bytes each chunk sent beyond what its ticks allowed.
    owed: HashMap<(i32, i32), usize>,
}

/// Send the actor at `pos` to its viewers with this tick's changes.
fn show(world: &mut World, pos: IVec3) {
    let mut unseen = world.get_resource_or_init::<Unseen>();
    if unseen.queued.insert(pos) {
        unseen.queue.push_back(pos);
    }
}

/// The actor of a campfire lit or put out goes to its viewers again, with what
/// lies on it (`tools/bds-sweep/scripts/containers-flint.txt`, `tool-use.txt`).
pub(crate) fn announce_campfire(world: &mut World, pos: IVec3) {
    show(world, pos);
}

/// Send the changed actors, each as it is now, until their chunk has sent
/// enough for this tick; the others wait for the next.
fn show_changes(world: &mut World) {
    let Unseen {
        queue, mut owed, ..
    } = std::mem::take(&mut *world.get_resource_or_init::<Unseen>());
    owed.retain(|_, bytes| {
        *bytes = bytes.saturating_sub(CHUNK_BYTES_PER_TICK);
        *bytes > 0
    });
    let mut waiting = Unseen::default();
    for pos in queue {
        let owes = owed.entry(world_to_chunk_coords(pos.x, pos.z)).or_default();
        if *owes < CHUNK_BYTES_PER_TICK {
            let wobbling = pot::show_wobble(world, pos);
            *owes += wobbling.unwrap_or_else(|| broadcast_actor(world, pos));
        } else {
            waiting.queued.insert(pos);
            waiting.queue.push_back(pos);
        }
    }
    waiting.owed = owed;
    world.insert_resource(waiting);
}

/// Send the actor at `pos` to its viewers; its size, 0 when nothing was sent. A
/// campfire set by a command has no actor yet and shows an empty one.
fn broadcast_actor(world: &World, pos: IVec3) -> usize {
    let fresh = || {
        let (block, _) = at(world, pos)?;
        if Kind::of(&block) != Some(Kind::Campfire) {
            return None;
        }
        let actor = block_actors::default_compound(campfire::TEMPLATE, pos)?;
        BlockEntity::from_bedrock_compound(actor).ok()
    };
    let Some(actor) = stored(world, pos).or_else(fresh) else {
        return 0;
    };
    let size = actor.network_nbt().0.len();
    if size > MAX_ACTOR_BYTES {
        return 0;
    }
    block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &actor), None);
    size
}

/// The actor stored at `pos`, not decoded.
fn stored(world: &World, pos: IVec3) -> Option<BlockEntity> {
    let chunk = block_actors::chunk_entity(world, pos)?;
    let actors = world.get::<ChunkData>(chunk)?.inner.block_entities();
    let actor = actors
        .iter()
        .find(|actor| actor.position() == pos.to_array());
    actor.cloned()
}

/// What those who see the block at `pos` are told of its actor `stored`: nothing of one of
/// these blocks that is too large to send again. A vault that is awake shows its item again
/// within a second.
pub(crate) fn shown(world: &World, pos: IVec3, stored: &BlockEntity) -> Option<McpePacket> {
    match at(world, pos).and_then(|(block, _)| Kind::of(&block)) {
        Some(Kind::Vault) => vault::shown(world, pos, None, &[]),
        Some(_) if stored.network_nbt().0.len() > MAX_ACTOR_BYTES => None,
        _ => Some(block_actors::data_packet(pos, stored)),
    }
}

/// Whether the actor stored at `pos` is too large to send again.
fn is_oversized(world: &World, pos: IVec3) -> bool {
    stored(world, pos).is_some_and(|actor| actor.network_nbt().0.len() > MAX_ACTOR_BYTES)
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

/// System (exclusive: edits chunks), before the chunks do their work: waiting changes
/// happen. Food cooks in the turn of its chunk ([`campfire::cook`]).
pub(crate) fn begin_tick(world: &mut World) {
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
    world.get_resource_or_init::<Moves>().0.clear();
    let loaded = std::mem::take(&mut *world.get_resource_or_init::<Loaded>());
    for pos in loaded.hives {
        beehive::appeared(world, pos);
    }
    for pos in loaded.blocks {
        if super::jukebox::loaded(world, pos) {
            continue;
        }
        match at(world, pos).and_then(|(block, _)| Kind::of(&block)) {
            Some(Kind::Campfire) => campfire::loaded(world, pos),
            Some(Kind::Lectern) => lectern::loaded(world, pos),
            Some(Kind::Hive) => beehive::loaded(world, pos),
            Some(Kind::Composter) => composter::loaded(world, pos),
            _ => brushable::loaded(world, pos),
        }
    }
    for (pos, due) in due.into_values().flatten() {
        match due {
            Due::ComposterReady => composter::ready(world, pos),
            Due::LecternOff => lectern::end_pulse(world, pos),
        }
    }
    lectern::turn_pages(world);
    frame::turn_items(world);
    beehive::tick(world);
    brushable::tick(world);
}

/// System (exclusive), after the chunks did their work: viewers see what changed.
pub(crate) fn end_tick(world: &mut World) {
    show_changes(world);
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

/// Store `actor` at `pos` and show it to everyone who sees the block.
fn store_actor(world: &mut World, pos: IVec3, actor: tag::Compound) {
    world.get_resource_or_init::<Readings>().0.remove(&pos);
    if block_actors::write(world, pos, actor).is_some() {
        show(world, pos);
    }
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
pub(super) fn reaches(world: &World, player: Entity, pos: IVec3, reach: f64) -> bool {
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
