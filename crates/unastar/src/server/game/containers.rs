//! Container blocks in the world (I8/I9): chests (single and double),
//! trapped chests, barrels, ender chests, furnaces, blast furnaces, smokers
//! and hoppers; brewing stands ([`brewing`]), shulker boxes ([`shulker`]),
//! copper chests ([`copper`]), dispensers and droppers ([`dispenser`]) and
//! crafters ([`crafter`]). Hoppers also work with minecarts and boats that
//! carry one ([`actors`]).
//!
//! The chunk's block actor NBT stays the source of truth for persistence and
//! chunk sends: every committed change re-encodes the actor
//! ([`BlockContainer::encode`]) into the chunk and marks it dirty. The times
//! of a burning furnace follow in steps ([`FURNACE_SAVE_EVERY`]).
//! [`BlockContainers`] caches decoded actors of loaded chunks so ticks and
//! windows do not decode NBT, and holds the runtime-only state BDS keeps
//! outside the save: who views which container and the furnace values each
//! viewer was last sent.
//!
//! BDS 1.26.51 rules implemented here (research notes in
//! `docs/quirks/bds.md` and the items research doc):
//! - Opening allocates the next window id and sends `ContainerOpen
//!   {id, type, clicked position, actor -1}` followed by `InventoryContent`
//!   for that id (container name byte 0). Double chests show 54 slots, the
//!   pair lead's 27 first, whichever half was clicked.
//! - The first viewer opens the lid (`BlockEvent {lead, 1, 1}` plus the open
//!   sound), the last one closes it (`{lead, 1, 0}`); the barrel flips its
//!   `open_bit` instead. While open the event is repeated every 80 ticks.
//! - A placed chest pairs with an unpaired neighbour of the same chest type
//!   and cardinal direction along the axis perpendicular to its facing; the
//!   existing chest becomes the lead. Breaking either half unpairs both and
//!   closes their viewers with a server-initiated close.
//! - Breaking drops chest, barrel and hopper contents in random 10..30 item
//!   chunks; a furnace drops whole stacks.
//! - Furnaces tick once per game tick: refuel when burn time
//!   runs out and the input can smelt, cook interval 200 (furnace) or 100
//!   (blast furnace, smoker), progress decays by 2 while not burning, the
//!   lit/unlit block swaps in the tick burning starts or stops, and viewers get
//!   `ContainerSetData` ids 0 cook, 1 burn time, 2 burn duration, 3 stored XP
//!   whenever a value changed.
//! - Taking from a furnace's result slot pays `count x XP multiplier` plus the
//!   stored XP, rounded up with probability equal to the fraction.
//!
//! Not modelled: chest obstruction, trapped-chest redstone, hopper
//! redstone power other than an existing `toggle_bit`, and XP
//! orbs (smelting XP goes straight to the taking player).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{
    ActorUniqueId, BlockEventPacket, BlockPos, ContainerClosePacket, ContainerOpenPacket,
    ContainerSetDataPacket, InventoryContentPacket, InventorySlotPacket, LevelSoundEventPacket,
    McpePacket, Vec3,
};
use rand::Rng;
use rustc_hash::FxHashMap;
use tracing::warn;

use crate::block_entity::{BlockContainer, ContainerKind, Pair, burn_ticks, is_shulker_box};
use crate::entity::components::{
    BlockScreen, ContainerWindows, EnderChestInventory, Experience, Inventory, ItemEntityStack,
    PlayerSession, RuntimeEntityId, ScreenKind,
};
use crate::entity::item_drop::EntityRandom;
use crate::item::ItemStack;
use crate::network::outbound::SharedPacket;
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::registry::tables::Tables;
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::{
    ChunkData, ChunkManager, ChunkStateFlags, ChunkViewers, world_to_chunk_coords,
    world_to_local_coords,
};

use super::chunk_work::{Column, column_of};
use super::types::{BlockRegistryResource, ItemRegistryResource, RecipeRegistryResource};
use super::vibration::{GameEvent, at_block};

mod actors;
mod brewing;
mod copper;
mod crafter;
mod dispenser;
pub(crate) mod golem;
mod lid;
mod shulker;

pub(crate) use actors::{carried_signal, unpack_carried};
pub(super) use brewing::{is_bottle, is_fuel};
pub(super) use crafter::toggle_slot;
pub(super) use dispenser::triggered;
pub(super) use shulker::washed;

/// Ticks between hopper transfers.
const HOPPER_COOLDOWN: i32 = 8;
/// BDS repeats the open-lid block event this often while viewed.
const LID_KEEPALIVE_TICKS: u64 = 80;
/// `BlockEvent` type that sets a chest's lid state.
const CHEST_LID_EVENT: i32 = 1;

/// Decoded container actors of loaded chunks and their viewers.
#[derive(Resource, Default)]
pub struct BlockContainers {
    live: HashMap<IVec3, BlockContainer>,
    /// Viewers per lid position (a double chest's lead).
    viewers: HashMap<IVec3, Vec<Viewer>>,
    /// The trapped chests the circuit was told of, by lid, and their other half.
    trapped: HashMap<IVec3, Option<IVec3>>,
    /// Mobs that look in, likewise ([`golem`]).
    lookers: HashMap<IVec3, Vec<Entity>>,
    /// Furnaces, hoppers and brewing stands to tick, in a stable order.
    ticking: BTreeSet<[i32; 3]>,
    tick: u64,
    /// Sounds to play once [`Self::tick`] reaches their tick.
    sounds: Vec<DueSound>,
    /// Copper chests that became another block since the last tick.
    reaged: Vec<IVec3>,
    /// Dispensers, droppers and crafters to fire, by tick.
    firing: BTreeMap<u64, BTreeSet<[i32; 3]>>,
    /// Crafters that show they crafted, by the tick they are done.
    crafting: BTreeMap<u64, BTreeSet<[i32; 3]>>,
    /// The lids of shulker boxes that are not shut.
    lids: lid::Lids,
    /// The actors and items hoppers reach.
    nearby: actors::Nearby,
}

impl BlockContainers {
    /// What the lids of shulker boxes that are not shut fill: ground and wall to a
    /// player.
    pub(crate) fn open_lids(&self) -> Vec<crate::registry::collision::Aabb> {
        let facing =
            |pos: IVec3| crate::server::game::placement::face_offset(self.live.get(&pos)?.facing);
        self.lids.solids(facing)
    }

    /// Fire what stands at `pos` in tick `due`, unless it is about to already.
    fn fire_at(&mut self, due: u64, pos: [i32; 3]) {
        if !self.firing.values().any(|due| due.contains(&pos)) {
            self.firing.entry(due).or_default().insert(pos);
        }
    }

    /// The crafter at `pos` stops showing that it crafted in tick `done`.
    fn show_crafting_until(&mut self, done: u64, pos: [i32; 3]) {
        self.crafting.entry(done).or_default().insert(pos);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct DueSound {
    due: u64,
    at: DVec3,
    name: &'static str,
    data: i32,
}

#[derive(Debug, Clone, Copy)]
struct Viewer {
    player: Entity,
    window: u8,
    /// Values last sent (`ContainerSetData` ids 0..=3, [`window_data`]).
    sent: [i32; 4],
}

// ── World access ────────────────────────────────────────────────────────────

fn chunk_entity(world: &World, pos: IVec3) -> Option<Entity> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    world.get_resource::<ChunkManager>()?.get_by_coords(cx, cz)
}

/// The container kind of the block at `pos` and its runtime id.
pub(super) fn kind_at(world: &World, pos: IVec3) -> Option<(ContainerKind, u32)> {
    let runtime_id = super::blocks::block_at(world, (pos.x, pos.y, pos.z))?;
    let entry = world
        .get_resource::<BlockRegistryResource>()?
        .0
        .get_by_runtime_id(runtime_id)?;
    Some((ContainerKind::from_block(&entry.string_id)?, runtime_id))
}

fn state_value(world: &World, pos: IVec3, property: &str) -> Option<StateValue> {
    let runtime_id = super::blocks::block_at(world, (pos.x, pos.y, pos.z))?;
    world
        .get_resource::<BlockRegistryResource>()?
        .0
        .get_by_runtime_id(runtime_id)?
        .state_value(runtime_id, property)
}

/// What a comparator reads from the container at `pos`: 0 when it is empty,
/// else 1 + 14 x the average fullness of its slots, rounded down (BDS
/// 1.26.51, `redstone_comparators.json`); `None` when there is no container.
pub(crate) fn comparator_signal(world: &mut World, pos: IVec3) -> Option<u8> {
    if load(world, pos)? == ContainerKind::Crafter {
        return crafter::signal(world, pos);
    }
    let container = world.resource::<BlockContainers>().live.get(&pos)?;
    Some(reading(&container.items))
}

/// What a comparator reads from a container that holds `slots`.
fn reading(slots: &Inventory) -> u8 {
    crate::server::game::redstone::container_reading(
        slots.size(),
        slots
            .slots()
            .iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| (u32::from(stack.count), u32::from(stack.max_stack_size()))),
    )
}

/// Decode (or create) the actor at `pos` into the cache. `None` when the
/// block is not a container, its chunk is not loaded, or its saved actor
/// cannot be read (it is then left untouched rather than overwritten).
pub(super) fn load(world: &mut World, pos: IVec3) -> Option<ContainerKind> {
    let (kind, _) = kind_at(world, pos)?;
    if world
        .resource::<BlockContainers>()
        .live
        .get(&pos)
        .is_some_and(|container| container.kind == kind)
    {
        return Some(kind);
    }
    let chunk = chunk_entity(world, pos)?;
    let actor = world
        .get::<ChunkData>(chunk)?
        .inner
        .block_entities()
        .iter()
        .find(|actor| actor.position() == pos.to_array())
        .cloned();
    let container = match actor.as_ref().map(BlockEntity::bedrock_compound) {
        None => BlockContainer::new(kind, pos),
        Some(None) => return None,
        Some(Some(Err(error))) => {
            warn!(?pos, %error, "unreadable container block actor");
            return None;
        }
        Some(Some(Ok(compound))) => {
            let items = &world.resource::<ItemRegistryResource>().0;
            let blocks = &world.resource::<BlockRegistryResource>().0;
            BlockContainer::decode(kind, pos, compound, items, blocks)
        }
    };
    let mut containers = world.resource_mut::<BlockContainers>();
    if kind.ticks() {
        containers.ticking.insert(pos.to_array());
    }
    containers.live.insert(pos, container);
    Some(kind)
}

/// The actor of the container at `pos` as it is saved, with what is in it now;
/// a new one's where none is stored. `None` when no container stands there.
pub(super) fn saved_actor(world: &World, pos: IVec3) -> Option<zuri_nbt::tag::Compound> {
    let (kind, _) = kind_at(world, pos)?;
    let live = world
        .get_resource::<BlockContainers>()
        .and_then(|containers| containers.live.get(&pos))
        .filter(|container| container.kind == kind);
    if let Some(container) = live {
        return Some(container.encode());
    }
    let stored = super::block_actors::read(world, pos);
    Some(stored.unwrap_or_else(|| BlockContainer::new(kind, pos).encode()))
}

/// Write the cached actor at `pos` back into its chunk.
fn save(world: &mut World, pos: IVec3) {
    let Some(compound) = world
        .resource::<BlockContainers>()
        .live
        .get(&pos)
        .map(BlockContainer::encode)
    else {
        return;
    };
    let actor = match BlockEntity::from_bedrock_compound(compound) {
        Ok(actor) => actor,
        Err(error) => {
            warn!(?pos, %error, "container actor failed to encode");
            return;
        }
    };
    let Some(chunk) = chunk_entity(world, pos) else {
        return;
    };
    if let Some(mut data) = world.get_mut::<ChunkData>(chunk) {
        data.inner.set_block_entity(actor);
    }
    if let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk) {
        flags.mark_dirty();
    }
}

/// The slots of the container block at `pos` (`/replaceitem block`), or
/// `None` when the block holds no container.
pub fn command_container_slots(world: &mut World, pos: IVec3) -> Option<Vec<ItemStack>> {
    load(world, pos)?;
    container(world, pos).map(|c| c.items.slots().to_vec())
}

/// Puts `stack` into `slot` of the container block at `pos`, saves it and
/// shows it to the players who have it open. Returns whether it was placed.
pub fn command_set_container_slot(
    world: &mut World,
    pos: IVec3,
    slot: usize,
    stack: ItemStack,
) -> bool {
    let Some(kind) = load(world, pos) else {
        return false;
    };
    if kind == ContainerKind::ShulkerBox && is_shulker_box(stack.item_id()) {
        return false;
    }
    let placed =
        container_mut(world, pos).is_some_and(|mut c| c.items.set_item(slot, stack).is_ok());
    if placed {
        save(world, pos);
        brewing::show_bottles(world, pos);
        refresh_viewers(world, pos, None);
    }
    placed
}

fn container(world: &World, pos: IVec3) -> Option<&BlockContainer> {
    world.resource::<BlockContainers>().live.get(&pos)
}

fn container_mut(world: &mut World, pos: IVec3) -> Option<Mut<'_, BlockContainer>> {
    let containers = world.resource_mut::<BlockContainers>();
    if !containers.live.contains_key(&pos) {
        return None;
    }
    Some(containers.map_unchanged(|c| c.live.get_mut(&pos).unwrap()))
}

fn pair_pos(container: &BlockContainer) -> Option<IVec3> {
    container
        .pair
        .map(|pair| IVec3::new(pair.x, container.position.y, pair.z))
}

/// A double chest's halves as (lead, other), after dropping a pair whose
/// partner no longer pairs back.
fn halves(world: &mut World, pos: IVec3) -> Option<(IVec3, Option<IVec3>)> {
    let kind = load(world, pos)?;
    let Some(other) = container(world, pos).and_then(pair_pos) else {
        return Some((pos, None));
    };
    // The other half may just not be loaded: the pair stays.
    if chunk_entity(world, other).is_none() {
        return Some((pos, None));
    }
    let valid = kind.pairs()
        && load(world, other) == Some(kind)
        && container(world, other).and_then(pair_pos) == Some(pos);
    if !valid {
        container_mut(world, pos)?.pair = None;
        save(world, pos);
        send_client_state(world, pos);
        return Some((pos, None));
    }
    if container(world, pos)?.pair?.lead {
        Some((pos, Some(other)))
    } else {
        Some((other, Some(pos)))
    }
}

/// Where the lid animates and viewers are tracked.
fn lid(world: &mut World, pos: IVec3) -> Option<IVec3> {
    halves(world, pos).map(|(lead, _)| lead)
}

/// The slots a window on `pos` shows, `None` if the block cannot hold them.
fn view(world: &mut World, pos: IVec3) -> Option<(ContainerKind, Inventory)> {
    let (lead, other) = halves(world, pos)?;
    unpack_loot(world, lead);
    if let Some(other) = other {
        unpack_loot(world, other);
    }
    let first = container(world, lead)?;
    let kind = first.kind;
    let mut slots = first.items.slots().to_vec();
    if let Some(other) = other {
        slots.extend_from_slice(container(world, other)?.items.slots());
    }
    Some((kind, Inventory::from_slots(slots)))
}

/// The slots of [`view`] where they lie, those of the lead first. `None` without a
/// container, and when a view would have to make something ready first: read the actor,
/// roll its loot or part a pair.
fn settled_view(world: &World, pos: IVec3) -> Option<(ContainerKind, [&[ItemStack]; 2])> {
    let (kind, _) = kind_at(world, pos)?;
    let settled =
        |pos| container(world, pos).filter(|half| half.kind == kind && !half.has_loot_table());
    let half = settled(pos)?;
    let loaded = |other: &IVec3| chunk_entity(world, *other).is_some();
    let Some(other) = pair_pos(half).filter(loaded) else {
        return Some((kind, [half.items.slots(), &[]]));
    };
    let pairs = kind.pairs() && kind_at(world, other)?.0 == kind;
    let second = settled(other).filter(|other| pairs && pair_pos(other) == Some(pos))?;
    let mut halves = [half.items.slots(), second.items.slots()];
    if !half.pair?.lead {
        halves.reverse();
    }
    Some((kind, halves))
}

/// Store a view back into the halves it came from and save them.
fn store_view(world: &mut World, pos: IVec3, slots: &Inventory) {
    let Some((lead, other)) = halves(world, pos) else {
        return;
    };
    let size = container(world, lead).map_or(0, |c| c.items.size());
    for (half, range) in [(Some(lead), 0..size), (other, size..slots.size())] {
        let Some(half) = half else {
            continue;
        };
        if let Some(mut container) = container_mut(world, half) {
            for (index, slot) in range.enumerate() {
                if let Some(stack) = slots.item(slot) {
                    let _ = container.items.set_item(index, stack.clone());
                }
            }
        }
        save(world, half);
        brewing::show_bottles(world, half);
    }
}

/// A generated container's loot table is unpacked the first time it is
/// opened, broken or reached by a hopper: items are rolled from the table
/// with the saved seed and spread over random empty slots, splitting stacks
/// while slots remain (the Java `LootTable.fill` algorithm; BDS's random
/// sequence is not reproduced, so the same seed gives different contents).
fn unpack_loot(world: &mut World, pos: IVec3) {
    let Some((path, seed)) = container_mut(world, pos).and_then(|mut c| c.take_loot_table()) else {
        return;
    };
    let Some(mut slots) = container(world, pos).map(|container| container.items.clone()) else {
        return;
    };
    let seed = loot_seed(world, seed);
    roll_loot(world, &path, seed, pos, &mut slots);
    if let Some(mut container) = container_mut(world, pos) {
        container.items = slots;
    }
    save(world, pos);
}

/// The name a saved loot table path has in the packs.
fn loot_name(path: &str) -> &str {
    let name = path.strip_prefix("loot_tables/").unwrap_or(path);
    name.strip_suffix(".json").unwrap_or(name)
}

/// The seed a loot table is rolled with: the saved one, or a new one where none was
/// saved. A saved 0 is none too, as in Java Edition: every such chest would have
/// the same in it.
pub(super) fn loot_seed(world: &mut World, saved: i64) -> i64 {
    if saved != 0 {
        return saved;
    }
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    rng.r#gen()
}

/// Roll the loot table `path` with `seed` for a container at `pos` and spread
/// what it gives over the empty of `slots`.
pub(super) fn roll_loot(world: &World, path: &str, seed: i64, pos: IVec3, slots: &mut Inventory) {
    let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(seed as u64);
    let stacks = roll_stacks(world, path, pos, &mut rng);
    fill(slots, stacks, &mut rng);
}

/// What the loot table `path` gives with `seed` at `pos`, as whole stacks.
pub(super) fn rolled_loot(world: &World, path: &str, seed: i64, pos: IVec3) -> Vec<ItemStack> {
    let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(seed as u64);
    roll_stacks(world, path, pos, &mut rng)
}

fn roll_stacks(
    world: &World,
    path: &str,
    pos: IVec3,
    rng: &mut rand::rngs::StdRng,
) -> Vec<ItemStack> {
    let name = loot_name(path);
    let items = world
        .get_resource::<super::types::ItemRegistryResource>()
        .map(|items| items.0.clone());
    let context = super::loot::LootContext {
        level: super::loot::LootLevel::of(world),
        items: items.as_deref(),
        biome_tags: super::loot::biome_tags_at(world, pos),
        ..Default::default()
    };
    match Tables::of(world).loot_table(name) {
        Some(table) => {
            match unastar_rules::loot::roll(Tables::of(world).loot, table, &context, rng) {
                Ok(drops) => super::block_drops::loot_stacks(world, drops),
                Err(error) => {
                    warn!(table = name, %error, "container loot table cannot be evaluated");
                    Vec::new()
                }
            }
        }
        None => {
            warn!(table = name, ?pos, "container names an unknown loot table");
            Vec::new()
        }
    }
}

/// Spread `items` over random empty slots of `slots`, splitting stacks in
/// two at random while more empty slots remain than items.
fn fill(slots: &mut Inventory, items: Vec<ItemStack>, rng: &mut impl Rng) {
    use rand::seq::SliceRandom;
    let mut free: Vec<usize> = (0..slots.size())
        .filter(|&slot| slots.item(slot).is_some_and(ItemStack::is_empty))
        .collect();
    free.shuffle(rng);
    let (mut splittable, mut placed): (Vec<_>, Vec<_>) = items
        .into_iter()
        .filter(|stack| !stack.is_empty())
        .partition(|stack| stack.count > 1);
    while free.len() > placed.len() + splittable.len() && !splittable.is_empty() {
        let mut stack = splittable.swap_remove(rng.gen_range(0..splittable.len()));
        let take = rng.gen_range(1..=stack.count / 2);
        let (part, rest) = stack.split(take);
        stack = rest;
        for piece in [stack, part] {
            if piece.count > 1 && rng.r#gen::<bool>() {
                splittable.push(piece);
            } else {
                placed.push(piece);
            }
        }
    }
    placed.extend(splittable);
    placed.shuffle(rng);
    for stack in placed {
        let Some(slot) = free.pop() else {
            warn!("loot does not fit the container; the rest is discarded (Java fill)");
            break;
        };
        let _ = slots.set_item(slot, stack.with_net_id(0).into_slot());
    }
}

// ── Packets ─────────────────────────────────────────────────────────────────

fn block_pos(pos: IVec3) -> BlockPos {
    BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

/// Send to every player that has the chunk of `pos` in view.
fn broadcast(world: &World, pos: IVec3, packet: McpePacket) {
    let Some(chunk) = chunk_entity(world, pos) else {
        return;
    };
    let Some(viewers) = world.get::<ChunkViewers>(chunk) else {
        return;
    };
    let packet = SharedPacket::new(packet);
    for viewer in viewers.iter() {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.share(&packet);
        }
    }
}

fn send(world: &World, player: Entity, packet: impl Into<McpePacket>) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet.into());
    }
}

fn window_content(
    window: u8,
    slots: &Inventory,
    block_ids: crate::registry::block::BlockNetworkIds,
) -> Option<InventoryContentPacket> {
    Some(InventoryContentPacket {
        container_id: window.into(),
        slots: slots
            .slots()
            .iter()
            .map(|stack| super::inventory::wire_item(stack, block_ids))
            .collect::<Option<Vec<_>>>()?,
        full_container_name: super::inventory::UNNAMED_CONTAINER,
        storage_item: Default::default(),
    })
}

/// `BlockActorData` with the client-side state BDS sends after pair changes.
fn client_state_packet(world: &World, pos: IVec3) -> Option<McpePacket> {
    let state = container(world, pos)?.client_state();
    let actor = BlockEntity::from_bedrock_compound(state).ok()?;
    Some(super::block_actors::data_packet(pos, &actor))
}

fn send_client_state(world: &World, pos: IVec3) {
    if let Some(packet) = client_state_packet(world, pos) {
        broadcast(world, pos, packet);
    }
}

/// What those who see the container at `pos` are told of it, never what it holds.
pub(super) fn shown(world: &mut World, pos: IVec3) -> Option<McpePacket> {
    if !world.contains_resource::<BlockContainers>() {
        return None;
    }
    match load(world, pos)? {
        ContainerKind::Crafter => crafter::state_packet(world, pos),
        _ => client_state_packet(world, pos),
    }
}

/// The wire id of a block state, as sounds about a block carry it.
fn wire_block(world: &World, state: u32) -> i32 {
    super::types::block_network_ids(world).to_wire(state) as i32
}

/// Play `name` at `at`. A container's sound carries its block's wire id (BDS
/// 1.26.51 sends `chest.open`/`chest.closed` with the chest's hash).
fn play_sound(world: &World, at: DVec3, name: &str, data: i32) {
    let pos = at.floor().as_ivec3();
    broadcast(
        world,
        pos,
        McpePacket::from(LevelSoundEventPacket {
            sound_event: name.into(),
            position: Vec3 {
                x: at.x as f32,
                y: at.y as f32,
                z: at.z as f32,
            },
            data,
            actor_identifier: "".into(),
            is_baby: false,
            is_global: false,
            actor_unique_id: -1,
            fire_at_position: None,
        }),
    );
}

/// Play a sound `delay` ticks from now; one already waiting is not doubled.
fn queue_sound(world: &mut World, delay: u64, at: DVec3, name: &'static str, data: i32) {
    let mut containers = world.resource_mut::<BlockContainers>();
    let sound = DueSound {
        due: containers.tick + delay,
        at,
        name,
        data,
    };
    if !containers.sounds.contains(&sound) {
        containers.sounds.push(sound);
    }
}

fn play_due_sounds(world: &mut World) {
    let mut containers = world.resource_mut::<BlockContainers>();
    if containers.sounds.is_empty() {
        return;
    }
    let now = containers.tick;
    let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut containers.sounds)
        .into_iter()
        .partition(|sound| sound.due <= now);
    containers.sounds = later;
    for sound in due {
        play_sound(world, sound.at, sound.name, sound.data);
    }
}

/// Send every viewer of the container at `pos` its `slots`, one
/// `InventorySlot` each, in that order.
fn send_slots(world: &World, pos: IVec3, slots: &[usize]) {
    let containers = world.resource::<BlockContainers>();
    let (Some(viewers), Some(container)) =
        (containers.viewers.get(&pos), containers.live.get(&pos))
    else {
        return;
    };
    let ids = super::types::block_network_ids(world);
    for &slot in slots {
        let Some(item) = container
            .items
            .item(slot)
            .and_then(|stack| super::inventory::wire_item(stack, ids))
        else {
            continue;
        };
        for viewer in viewers {
            send(
                world,
                viewer.player,
                InventorySlotPacket {
                    container_id: viewer.window,
                    slot: slot as u32,
                    full_container_name: None,
                    storage_item: None,
                    item: item.clone(),
                },
            );
        }
    }
}

/// Lid open/close for the first/last viewer.
fn set_lid(world: &mut World, kind: ContainerKind, lid: IVec3, open: bool) {
    let Some((_, runtime_id)) = kind_at(world, lid) else {
        return;
    };
    if kind.has_lid() {
        broadcast(
            world,
            lid,
            McpePacket::from(BlockEventPacket {
                block_position: block_pos(lid),
                event_type: CHEST_LID_EVENT,
                event_value: i32::from(open),
            }),
        );
    } else if kind == ContainerKind::Barrel {
        let state = world
            .resource::<BlockRegistryResource>()
            .0
            .get_by_runtime_id(runtime_id)
            .and_then(|entry| {
                entry.with_state_value(runtime_id, "open_bit", StateValue::Byte(u8::from(open)))
            });
        if let Some(state) = state.filter(|state| *state != runtime_id) {
            super::blocks::set_block(world, lid, state, false);
            save(world, lid);
        }
    }
    let Some((open_sound, close_sound)) = kind.viewer_sounds() else {
        return;
    };
    let mut centre = lid.as_dvec3() + DVec3::splat(0.5);
    if let Some(other) = container(world, lid).and_then(pair_pos) {
        centre = (lid.as_dvec3() + other.as_dvec3()) * 0.5 + DVec3::splat(0.5);
    }
    let name = if open { open_sound } else { close_sound };
    let data = wire_block(world, runtime_id);
    if kind == ContainerKind::ShulkerBox {
        queue_sound(world, shulker::lid_sound_delay(open), centre, name, data);
        let mut containers = world.resource_mut::<BlockContainers>();
        containers.lids.turn(lid, open);
    } else {
        play_sound(world, centre, name, data);
    }
}

// ── Windows ─────────────────────────────────────────────────────────────────

/// Open the container block at `clicked` for `player`. Returns whether the
/// click was a container use (consumed even when nothing could open).
pub(crate) fn open(world: &mut World, player: Entity, clicked: IVec3) -> bool {
    let Some((kind, _)) = kind_at(world, clicked) else {
        return false;
    };
    if world
        .get::<ContainerWindows>(player)
        .is_none_or(|windows| windows.open_id().is_some())
    {
        return true;
    }
    let slots = if kind == ContainerKind::EnderChest {
        if load(world, clicked).is_none() {
            return true;
        }
        match world.get::<EnderChestInventory>(player) {
            Some(ender) => ender.0.clone(),
            None => return true,
        }
    } else {
        match view(world, clicked) {
            Some((_, slots)) => slots,
            None => return true,
        }
    };
    // An open lid is in its place already.
    let viewed = |world: &World| {
        let viewers = &world.resource::<BlockContainers>().viewers;
        viewers
            .get(&clicked)
            .is_some_and(|viewers| !viewers.is_empty())
    };
    if kind == ContainerKind::ShulkerBox && !viewed(world) && shulker::lid_blocked(world, clicked) {
        return true;
    }
    let screen = BlockScreen {
        kind,
        at: clicked,
        size: slots.size() as u8,
    };
    let window = world
        .get_mut::<ContainerWindows>(player)
        .expect("checked above")
        .open(ScreenKind::Block(screen));
    let values = container(world, clicked).map_or([0; 4], window_data);
    // A brewing stand's values come before the window, zeros included; a
    // furnace's follow its content.
    if kind == ContainerKind::BrewingStand {
        for (id, value) in values.into_iter().enumerate().take(brewing::VALUES) {
            send(world, player, set_data(window, id, value));
        }
    }
    send(
        world,
        player,
        ContainerOpenPacket {
            container_id: window,
            container_type: kind.wire_type() as u8,
            position: block_pos(clicked),
            target_actor_id: ActorUniqueId {
                actor_unique_id: -1,
            },
        },
    );
    if let Some(content) = window_content(window, &slots, super::types::block_network_ids(world)) {
        send(world, player, content);
    }
    let Some(lid) = lid(world, clicked) else {
        return true;
    };
    let viewer = Viewer {
        player,
        window,
        sent: values,
    };
    if kind.smelter().is_some() {
        for (id, value) in values.into_iter().enumerate() {
            if value != 0 {
                send(world, player, set_data(window, id, value));
            }
        }
    }
    let first = {
        let mut containers = world.resource_mut::<BlockContainers>();
        let viewers = containers.viewers.entry(lid).or_default();
        viewers.retain(|v| v.player != player);
        viewers.push(viewer);
        viewers.len() == 1 && !containers.lookers.contains_key(&lid)
    };
    if first {
        at_block(world, clicked, GameEvent::ContainerOpen, Some(player));
    }
    tell_circuit(world, lid);
    if first && kind.viewer_sounds().is_some() {
        set_lid(world, kind, lid, true);
    }
    true
}

/// Tell the circuit how many players look into the trapped chest whose lid is at
/// `lid`: both halves of a double one give that much power, up to 15 (public
/// reference; not measured on BDS). A chest whose last viewer goes stops, also when
/// its chunk was unloaded meanwhile.
fn tell_circuit(world: &mut World, lid: IVec3) {
    let is_trapped = kind_at(world, lid).map(|(kind, _)| kind) == Some(ContainerKind::TrappedChest);
    let other = container(world, lid).and_then(pair_pos);
    let mut containers = world.resource_mut::<BlockContainers>();
    let players = containers.viewers.get(&lid).map_or(0, Vec::len);
    let halves = if is_trapped && players > 0 {
        containers.trapped.insert(lid, other);
        other
    } else {
        let Some(told) = containers.trapped.remove(&lid) else {
            return;
        };
        told
    };
    let power = if is_trapped { players.min(15) as u8 } else { 0 };
    for half in [Some(lid), halves].into_iter().flatten() {
        super::redstone::give_out(world, half, power);
    }
}

/// The player closed (or lost) a block window.
pub(super) fn stop_viewing(world: &mut World, player: Entity, screen: BlockScreen) {
    let Some(lid) = lid(world, screen.at) else {
        return;
    };
    let last = {
        let mut containers = world.resource_mut::<BlockContainers>();
        let Some(viewers) = containers.viewers.get_mut(&lid) else {
            return;
        };
        let before = viewers.len();
        viewers.retain(|viewer| viewer.player != player);
        let last = before > 0 && viewers.is_empty();
        if viewers.is_empty() {
            containers.viewers.remove(&lid);
        }
        last && !containers.lookers.contains_key(&lid)
    };
    if last {
        at_block(world, screen.at, GameEvent::ContainerClose, Some(player));
    }
    tell_circuit(world, lid);
    if last && screen.kind.viewer_sounds().is_some() {
        set_lid(world, screen.kind, lid, false);
    }
}

/// Slots of the open block window for an ItemStackRequest, `None` when the
/// window no longer matches its block (a chest paired or unpaired meanwhile).
pub(super) fn window_slots(
    world: &mut World,
    player: Entity,
    screen: BlockScreen,
) -> Option<Inventory> {
    let slots = if screen.kind == ContainerKind::EnderChest {
        world.get::<EnderChestInventory>(player)?.0.clone()
    } else {
        let (kind, slots) = view(world, screen.at)?;
        (kind == screen.kind).then_some(slots)?
    };
    (slots.size() == usize::from(screen.size)).then_some(slots)
}

fn same_stack(a: &ItemStack, b: &ItemStack) -> bool {
    a.is_empty() && b.is_empty()
        || (a.item_id() == b.item_id()
            && a.count == b.count
            && a.damage == b.damage
            && a.nbt() == b.nbt()
            && a.net_id == b.net_id)
}

/// Commit what a request did to an open block window.
pub(super) fn commit_window(
    world: &mut World,
    player: Entity,
    screen: BlockScreen,
    before: &Inventory,
    after: Inventory,
) {
    if before
        .slots()
        .iter()
        .zip(after.slots())
        .all(|(a, b)| same_stack(a, b))
    {
        return;
    }
    if screen.kind == ContainerKind::EnderChest {
        if let Some(mut ender) = world.get_mut::<EnderChestInventory>(player) {
            ender.0 = after;
        }
        return;
    }
    if screen.kind.smelter().is_some() {
        let (input_before, input_after) = (before.item(0).unwrap(), after.item(0).unwrap());
        // A different (or emptied/filled) input restarts cooking.
        let input_changed = !(input_after.same_kind(input_before)
            || input_after.is_empty() && input_before.is_empty());
        let taken = taken_output(before.item(2).unwrap(), after.item(2).unwrap());
        if input_changed && let Some(mut container) = container_mut(world, screen.at) {
            container.furnace.cook_time = 0;
        }
        if let Some(taken) = taken {
            pay_smelting_xp(world, player, screen.at, &taken);
        }
    }
    if screen.kind == ContainerKind::BrewingStand {
        brewing::ingredient_changed(world, screen.at, before, &after);
    }
    store_view(world, screen.at, &after);
    if screen.kind == ContainerKind::Crafter {
        crafter::filled_by_player(world, screen.at);
    }
    refresh_viewers(world, screen.at, Some(player));
}

/// The stack a request removed from a furnace's result slot, if any.
fn taken_output(before: &ItemStack, after: &ItemStack) -> Option<ItemStack> {
    if before.is_empty() {
        return None;
    }
    let remaining = if after.is_empty() {
        0
    } else if after.item_id() == before.item_id() && after.damage == before.damage {
        after.count
    } else {
        0
    };
    (remaining < before.count).then(|| before.clone().with_count(before.count - remaining))
}

/// Send each viewer (except `skip`) the window's current content.
fn refresh_viewers(world: &mut World, pos: IVec3, skip: Option<Entity>) {
    let Some(lid) = lid(world, pos) else {
        return;
    };
    let viewers: Vec<Viewer> = world
        .resource::<BlockContainers>()
        .viewers
        .get(&lid)
        .cloned()
        .unwrap_or_default();
    if viewers.is_empty() {
        return;
    }
    let Some((_, slots)) = view(world, lid) else {
        return;
    };
    for viewer in viewers {
        if Some(viewer.player) == skip {
            continue;
        }
        if let Some(content) = window_content(
            viewer.window,
            &slots,
            super::types::block_network_ids(world),
        ) {
            send(world, viewer.player, content);
        }
    }
}

/// Close every window on the container at `pos` from the server side.
fn close_viewers(world: &mut World, pos: IVec3, kind: ContainerKind) {
    let Some(lid) = lid(world, pos) else {
        return;
    };
    let viewers = world
        .resource_mut::<BlockContainers>()
        .viewers
        .remove(&lid)
        .unwrap_or_default();
    tell_circuit(world, lid);
    for viewer in viewers {
        let Some(mut windows) = world.get_mut::<ContainerWindows>(viewer.player) else {
            continue;
        };
        if windows.open_id() != Some(viewer.window) {
            continue;
        }
        windows.close();
        send(
            world,
            viewer.player,
            ContainerClosePacket {
                container_id: viewer.window,
                container_type: kind.wire_type() as u8,
                server_initiated_close: true,
            },
        );
    }
}

// ── Furnace XP ──────────────────────────────────────────────────────────────

/// XP per smelted item: fixed values for terracotta (0.35), sponge (0.15) and
/// the stone, glass, sandstone, quartz and deepslate results below (0.1),
/// else the result item's furnace XP multiplier.
fn xp_multiplier(stack: &ItemStack) -> f32 {
    const TENTH: &[&str] = &[
        "minecraft:stone",
        "minecraft:stone_bricks",
        "minecraft:mossy_stone_bricks",
        "minecraft:cracked_stone_bricks",
        "minecraft:chiseled_stone_bricks",
        "minecraft:glass",
        "minecraft:smooth_stone",
        "minecraft:sandstone",
        "minecraft:chiseled_sandstone",
        "minecraft:cut_sandstone",
        "minecraft:smooth_sandstone",
        "minecraft:red_sandstone",
        "minecraft:chiseled_red_sandstone",
        "minecraft:cut_red_sandstone",
        "minecraft:smooth_red_sandstone",
        "minecraft:quartz_block",
        "minecraft:chiseled_quartz_block",
        "minecraft:quartz_pillar",
        "minecraft:smooth_quartz",
        "minecraft:deepslate",
        "minecraft:smooth_basalt",
        "minecraft:cracked_deepslate_tiles",
        "minecraft:cracked_deepslate_bricks",
        "minecraft:leaf_litter",
    ];
    match stack.item_id() {
        "minecraft:hardened_clay" => 0.35,
        "minecraft:sponge" => 0.15,
        id if TENTH.contains(&id) => 0.1,
        _ => stack
            .item()
            .map_or(0.0, |item| item.data().furnace_xp_multiplier),
    }
}

/// `floor(value)`, plus one with probability equal to the fraction.
fn probabilistic_round(world: &mut World, value: f32) -> i32 {
    let floor = value.floor();
    let fraction = value - floor;
    let up = fraction > 0.0
        && world
            .get_resource_or_init::<EntityRandom>()
            .0
            .r#gen::<f32>()
            < fraction;
    floor as i32 + i32::from(up)
}

fn pay_smelting_xp(world: &mut World, player: Entity, pos: IVec3, taken: &ItemStack) {
    let mut points = probabilistic_round(world, f32::from(taken.count) * xp_multiplier(taken));
    let stored = container_mut(world, pos).map_or(0, |mut container| {
        std::mem::take(&mut container.furnace.stored_xp)
    });
    points += probabilistic_round(world, stored as f32 / 100.0);
    grant_experience(world, player, points);
}

/// XP points needed to go from `level` to the next (Bedrock curve).
fn level_cost(level: i32) -> i32 {
    match level {
        ..16 => 2 * level + 7,
        16..31 => 5 * level - 38,
        _ => 9 * level - 158,
    }
}

/// Add XP points and resend the level and progress attributes.
pub(super) fn grant_experience(world: &mut World, player: Entity, points: i32) {
    if points <= 0 {
        return;
    }
    let Some(mut experience) = world.get_mut::<Experience>(player) else {
        return;
    };
    let mut total = experience.progress * level_cost(experience.level) as f32 + points as f32;
    while total >= level_cost(experience.level) as f32 {
        total -= level_cost(experience.level) as f32;
        experience.level += 1;
    }
    experience.progress = (total / level_cost(experience.level) as f32).clamp(0.0, 1.0);
    let (level, progress) = (experience.level, experience.progress);
    let Some(runtime_id) = world.get::<RuntimeEntityId>(player).map(|id| id.0) else {
        return;
    };
    let attribute = |name: &str, current: f32, max: f32| jolyne::valentine::AttributeData {
        min_value: 0.0,
        max_value: max,
        current_value: current,
        default_min_value: 0.0,
        default_max_value: max,
        default_value: 0.0,
        name: name.into(),
        modifiers: vec![],
    };
    let tick = crate::entity::components::input_tick_of(world, player);
    send(
        world,
        player,
        jolyne::valentine::UpdateAttributesPacket {
            target_runtime_id: jolyne::valentine::ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            attribute_list: vec![
                attribute("minecraft:player.level", level as f32, 24_791.0),
                attribute("minecraft:player.experience", progress, 1.0),
            ],
            tick,
        },
    );
}

// ── Placement and breaking ──────────────────────────────────────────────────

/// The neighbours a chest facing `direction` may pair with, the first choice
/// first: the one clockwise of where it faces. BDS 1.26.51 pairs a chest that
/// faces north, set between two others, with the one to the east
/// (`block_surroundings.json`). Provisional: the other three, which follow
/// Java Edition.
fn pair_candidates(pos: IVec3, direction: &str) -> [IVec3; 2] {
    let first = match direction {
        "east" => IVec3::Z,
        "south" => IVec3::NEG_X,
        "west" => IVec3::NEG_Z,
        _ => IVec3::X,
    };
    [pos + first, pos - first]
}

/// A block was placed at `pos`, from `item` on the clicked face: create its
/// container actor, pair chests and fill a shulker box with what the item
/// holds.
pub(super) fn placed(world: &mut World, pos: IVec3, item: Option<(&ItemStack, u8)>) {
    let Some((kind, _)) = kind_at(world, pos) else {
        return;
    };
    world.resource_mut::<BlockContainers>().live.remove(&pos);
    // A fresh actor replaces whatever stale actor data the position had.
    if let Some(chunk) = chunk_entity(world, pos)
        && let Some(mut data) = world.get_mut::<ChunkData>(chunk)
    {
        data.inner.remove_block_entity(pos.x, pos.y, pos.z);
    }
    if load(world, pos).is_none() {
        return;
    }
    if let Some((item, face)) = item
        && kind == ContainerKind::ShulkerBox
    {
        shulker::unpack(world, pos, item, face);
    }
    // BDS announces a new chest, trapped chest, ender chest or barrel with
    // its client-side state (`{BlockEntityVersion, id, x, y, z}`), not a
    // furnace, blast furnace, smoker or hopper (placement capture,
    // `tools/bds-sweep/scripts/containers-flint.txt`), nor a dispenser,
    // dropper or brewing stand (the recordings of 2026-10-30 behind
    // `testdata/bds-dispensers.json` and `bds-brewing.jsonl`). That a copper
    // chest is announced like a chest is assumed.
    if announced_on_placement(kind) {
        send_client_state(world, pos);
    }
    if kind == ContainerKind::Crafter {
        crafter::show(world, pos);
    }
    if kind.pairs() {
        try_pair(world, pos, kind);
    }
    save(world, pos);
}

/// Whether BDS sends a placed container's actor data right away.
pub(super) fn announced_on_placement(kind: ContainerKind) -> bool {
    matches!(
        kind,
        ContainerKind::Chest
            | ContainerKind::TrappedChest
            | ContainerKind::EnderChest
            | ContainerKind::Barrel
            | ContainerKind::ShulkerBox
            | ContainerKind::CopperChest
    )
}

fn try_pair(world: &mut World, pos: IVec3, kind: ContainerKind) {
    let Some(StateValue::Str(direction)) = state_value(world, pos, "minecraft:cardinal_direction")
    else {
        return;
    };
    for other in pair_candidates(pos, direction) {
        if kind_at(world, other).map(|(k, _)| k) != Some(kind)
            || state_value(world, other, "minecraft:cardinal_direction")
                != Some(StateValue::Str(direction))
            || load(world, other).is_none()
            || halves(world, other).is_none_or(|(_, paired)| paired.is_some())
        {
            continue;
        }
        // The other chest's window grows from 27 to 54 slots.
        close_viewers(world, other, kind);
        if let Some(mut existing) = container_mut(world, other) {
            existing.pair = Some(Pair {
                x: pos.x,
                z: pos.z,
                lead: true,
            });
        }
        if let Some(mut placed) = container_mut(world, pos) {
            placed.pair = Some(Pair {
                x: other.x,
                z: other.z,
                lead: false,
            });
        }
        save(world, other);
        save(world, pos);
        if kind == ContainerKind::CopperChest {
            copper::join(world, other, pos);
        }
        send_client_state(world, other);
        send_client_state(world, pos);
        return;
    }
}

/// What breaking a container block leaves behind.
pub(super) struct BrokenContainer {
    /// Stacks to scatter, and whether they split into random 10..30 chunks.
    pub drops: Vec<ItemStack>,
    pub randomize: bool,
    /// `drops` has the block itself, holding its contents (a filled shulker
    /// box): the block drops nothing else.
    pub has_block: bool,
    /// Experience nobody has collected yet.
    pub experience: i32,
}

impl BrokenContainer {
    /// Whether the broken block's own drops are already in the container's.
    pub(super) fn is_whole(broken: Option<&Self>) -> bool {
        broken.is_some_and(|broken| broken.has_block)
    }
}

/// Before the block at `pos` is removed: close its windows, unpair a double
/// chest and take its contents out.
pub(super) fn breaking(world: &mut World, pos: IVec3) -> Option<BrokenContainer> {
    let kind = load(world, pos)?;
    let state = kind_at(world, pos)?.1;
    unpack_loot(world, pos);
    close_viewers(world, pos, kind);
    if let Some((_, Some(_))) = halves(world, pos) {
        let other = container(world, pos).and_then(pair_pos)?;
        if let Some(mut partner) = container_mut(world, other) {
            partner.pair = None;
        }
        save(world, other);
        send_client_state(world, other);
    }
    let mut containers = world.resource_mut::<BlockContainers>();
    containers.ticking.remove(&pos.to_array());
    let container = containers.live.remove(&pos)?;
    if kind == ContainerKind::ShulkerBox {
        return Some(shulker::pack(world, &container, state));
    }
    let experience = kind
        .smelter()
        .map_or(0, |_| uncollected_experience(world, &container));
    Some(BrokenContainer {
        drops: container
            .items
            .slots()
            .iter()
            .filter(|stack| !stack.is_empty())
            .cloned()
            .collect(),
        randomize: kind.smelter().is_none() && kind != ContainerKind::BrewingStand,
        has_block: false,
        experience,
    })
}

/// What a furnace still owes for its smelting: for what hoppers took from it and
/// for what lies in its output. That it comes out when the furnace breaks is
/// Java Edition's rule.
fn uncollected_experience(world: &mut World, furnace: &BlockContainer) -> i32 {
    let output = furnace
        .items
        .item(2)
        .map_or(0.0, |stack| f32::from(stack.count) * xp_multiplier(stack));
    let stored = furnace.furnace.stored_xp.max(0) as f32 / 100.0;
    probabilistic_round(world, output + stored)
}

/// Before a piston moves the container at `pos`: close its windows and
/// unpair a double chest; the chunk actor, contents and all, moves along.
pub(crate) fn moving(world: &mut World, pos: IVec3) {
    if !world.contains_resource::<BlockContainers>() {
        return;
    }
    let Some(kind) = load(world, pos) else {
        return;
    };
    close_viewers(world, pos, kind);
    // What was to happen here does not move along.
    if let Some(mut container) = container_mut(world, pos) {
        container.fires = false;
    }
    if let Some((_, Some(_))) = halves(world, pos)
        && let Some(other) = container(world, pos).and_then(pair_pos)
    {
        if let Some(mut partner) = container_mut(world, other) {
            partner.pair = None;
        }
        save(world, other);
        send_client_state(world, other);
        if let Some(mut own) = container_mut(world, pos) {
            own.pair = None;
        }
    }
    save(world, pos);
    let mut containers = world.resource_mut::<BlockContainers>();
    containers.ticking.remove(&pos.to_array());
    containers.live.remove(&pos);
}

/// After a container actor was stored at `pos` by another path (a piston
/// setting a moved chest down): send its client state as BDS does. `false`
/// when no container stands there.
pub(crate) fn announce(world: &mut World, pos: IVec3) -> bool {
    reload(world, pos);
    show_state(world, pos)
}

/// A container actor was stored at `pos` by another path: what was known of
/// the one before is forgotten.
pub(crate) fn reload(world: &mut World, pos: IVec3) {
    if let Some(mut containers) = world.get_resource_mut::<BlockContainers>() {
        containers.live.remove(&pos);
    }
}

/// Send the client state of the container at `pos`. `false` when none stands
/// there.
pub(crate) fn show_state(world: &mut World, pos: IVec3) -> bool {
    if kind_at(world, pos).is_none() || !world.contains_resource::<BlockContainers>() {
        return false;
    }
    if load(world, pos).is_some() {
        send_client_state(world, pos);
    }
    true
}

/// Scatter a broken container's contents: random 10..30 item chunks, or whole
/// stacks for furnaces.
pub(super) fn drop_contents(world: &mut World, pos: IVec3, broken: BrokenContainer) {
    for mut stack in broken.drops {
        while !stack.is_empty() {
            let chunk = if broken.randomize {
                let size = world
                    .get_resource_or_init::<EntityRandom>()
                    .0
                    .gen_range(10..=30);
                stack.count.min(size)
            } else {
                stack.count
            };
            let (part, rest) = stack.split(chunk);
            super::block_drops::pop_resource(world, pos, part.with_net_id(0).into_slot());
            stack = rest;
        }
    }
    if let Ok(experience @ 1..) = u32::try_from(broken.experience) {
        let middle = pos.as_dvec3() + DVec3::splat(0.5);
        crate::entity::xp_orb::spawn_experience(world, middle, experience);
    }
}

// ── Ticking ─────────────────────────────────────────────────────────────────

/// The values a window on `container` shows, by `ContainerSetData` id: a
/// furnace's cook time, burn time, burn duration and stored XP, or a brewing
/// stand's brew time, fuel left and fuel total.
fn window_data(container: &BlockContainer) -> [i32; 4] {
    if container.kind == ContainerKind::BrewingStand {
        let b = container.brewing;
        return [b.brew_time, b.fuel_amount, b.fuel_total, 0];
    }
    let f = container.furnace;
    [f.cook_time, f.lit_time, f.lit_duration, f.stored_xp]
}

fn set_data(window: u8, id: usize, value: i32) -> ContainerSetDataPacket {
    ContainerSetDataPacket {
        container_id: window,
        id: id as i32,
        value,
    }
}

/// Register the containers that tick of a chunk that just loaded.
pub fn register_chunk_tickers(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    containers: Option<ResMut<BlockContainers>>,
) {
    let (Ok(chunk), Some(blocks), Some(mut containers)) =
        (chunks.get(add.entity), blocks, containers)
    else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let [x, y, z] = actor.position();
        let (lx, ly, lz) = world_to_local_coords(x, y, z);
        let runtime_id = chunk.inner.get_block(lx, ly, lz);
        let kind = blocks
            .0
            .get_by_runtime_id(runtime_id)
            .and_then(|entry| ContainerKind::from_block(&entry.string_id));
        if kind.is_some_and(ContainerKind::ticks) {
            containers.ticking.insert([x, y, z]);
        }
        if kind == Some(ContainerKind::Crafter)
            && let Some(ticks) = crafter::ticks_left(actor)
        {
            let done = containers.tick + ticks;
            containers.show_crafting_until(done, [x, y, z]);
        }
        if kind.is_some_and(dispenser::fires) && dispenser::is_waiting(actor) {
            let due = containers.tick + dispenser::LOADED_DELAY;
            containers.fire_at(due, [x, y, z]);
        }
    }
}

/// System (exclusive), before the chunks do their work: what is due in this tick.
/// Sounds, copper chest halves, lids, dispensers and crafters.
pub(crate) fn begin_tick(world: &mut World) {
    let tick = {
        let mut containers = world.resource_mut::<BlockContainers>();
        containers.tick += 1;
        containers.tick
    };
    play_due_sounds(world);
    copper::match_halves(world);
    lid::tick(world);
    dispenser::fire_due(world, tick);
    crafter::finish_due(world, tick);
}

/// The furnaces, hoppers and brewing stands of each chunk.
pub(super) fn ticking_by_chunk(world: &World) -> FxHashMap<Column, Vec<IVec3>> {
    let mut out: FxHashMap<Column, Vec<IVec3>> = FxHashMap::default();
    if let Some(containers) = world.get_resource::<BlockContainers>() {
        for pos in &containers.ticking {
            let pos = IVec3::from_array(*pos);
            out.entry(column_of(pos)).or_default().push(pos);
        }
    }
    out
}

/// One tick of the furnace, hopper or brewing stand at `pos`. Hoppers act when
/// `hoppers_move`.
pub(super) fn tick_one(world: &mut World, pos: IVec3, hoppers_move: bool) {
    match load(world, pos) {
        Some(kind) if kind.smelter().is_some() => tick_furnace(world, pos, kind),
        Some(ContainerKind::Hopper) => tick_hopper(world, pos, hoppers_move),
        Some(ContainerKind::BrewingStand) => brewing::tick(world, pos),
        _ => {
            let mut containers = world.resource_mut::<BlockContainers>();
            containers.ticking.remove(&pos.to_array());
            containers.live.remove(&pos);
        }
    }
}

/// System (exclusive), after the chunks did their work: hoppers of minecarts, and the
/// upkeep of the viewers.
pub(crate) fn end_tick(world: &mut World) {
    let tick = world.resource::<BlockContainers>().tick;
    actors::tick_item_hoppers(world);
    upkeep_viewers(world, tick);
    if tick.is_multiple_of(200) {
        evict_unloaded(world);
    }
}

/// A tick of the containers alone, every one of them in order of position.
#[cfg(test)]
pub(crate) fn tick_block_containers(world: &mut World) {
    begin_tick(world);
    let ticking: Vec<[i32; 3]> = (world.resource::<BlockContainers>().ticking.iter())
        .copied()
        .collect();
    for pos in ticking {
        tick_one(world, IVec3::from_array(pos), true);
    }
    end_tick(world);
}

/// Drop viewers whose window closed without a close packet (disconnects),
/// send furnace value changes, and repeat the open-lid event.
fn upkeep_viewers(world: &mut World, tick: u64) {
    let mut lids: Vec<IVec3> = world
        .resource::<BlockContainers>()
        .viewers
        .keys()
        .copied()
        .collect();
    // Shutting a barrel changes a block: in the same order in every run of a seed.
    lids.sort_unstable_by_key(IVec3::to_array);
    for lid in lids {
        let viewers = world.resource::<BlockContainers>().viewers[&lid].clone();
        let kind = container(world, lid).map(|c| c.kind);
        let before = viewers.len();
        let mut kept = Vec::with_capacity(before);
        for mut viewer in viewers {
            let open = world
                .get::<ContainerWindows>(viewer.player)
                .is_some_and(|windows| {
                    windows.open_id() == Some(viewer.window)
                        && matches!(windows.screen(), ScreenKind::Block(_))
                });
            if !open {
                continue;
            }
            if let Some(container) = container(world, lid)
                .filter(|c| c.kind.smelter().is_some() || c.kind == ContainerKind::BrewingStand)
            {
                let values = window_data(container);
                for (id, (now, sent)) in values.iter().zip(viewer.sent).enumerate() {
                    if *now != sent {
                        send(world, viewer.player, set_data(viewer.window, id, *now));
                    }
                }
                viewer.sent = values;
            }
            kept.push(viewer);
        }
        let closed = kept.is_empty();
        let left = kept.len() < before;
        if closed {
            world.resource_mut::<BlockContainers>().viewers.remove(&lid);
        } else {
            world
                .resource_mut::<BlockContainers>()
                .viewers
                .insert(lid, kept);
        }
        if left {
            tell_circuit(world, lid);
        }
        let looked_into = world
            .resource::<BlockContainers>()
            .lookers
            .contains_key(&lid);
        match kind {
            Some(_) if closed && looked_into => {}
            Some(kind) if closed && kind.viewer_sounds().is_some() => {
                set_lid(world, kind, lid, false)
            }
            Some(kind) if !closed && kind.has_lid() && tick.is_multiple_of(LID_KEEPALIVE_TICKS) => {
                broadcast(
                    world,
                    lid,
                    McpePacket::from(BlockEventPacket {
                        block_position: block_pos(lid),
                        event_type: CHEST_LID_EVENT,
                        event_value: 1,
                    }),
                );
            }
            _ => {}
        }
    }
}

/// Forget the containers of unloaded chunks: those somebody used, and those that wait
/// for a turn, which they never had in a chunk that was loaded and did not tick.
fn evict_unloaded(world: &mut World) {
    let containers = world.resource::<BlockContainers>();
    let ticking = containers.ticking.iter().copied().map(IVec3::from_array);
    let stale: Vec<IVec3> = containers
        .live
        .keys()
        .copied()
        .chain(ticking)
        .filter(|&pos| chunk_entity(world, pos).is_none())
        .collect();
    let mut containers = world.resource_mut::<BlockContainers>();
    for pos in stale {
        containers.live.remove(&pos);
        containers.ticking.remove(&pos.to_array());
    }
}

fn result_stack(
    world: &World,
    station: unastar_data::recipes::SmeltingStation,
    input: &ItemStack,
) -> Option<ItemStack> {
    let recipes = &world.get_resource::<RecipeRegistryResource>()?.0;
    let result = recipes.smelting_result(station, input.item_id(), input.damage)?;
    let data = if result.data == 0x7fff {
        0
    } else {
        result.data
    };
    super::items::world_stack(world, &result.name, result.count)
        .map(|stack| stack.with_damage(data))
}

/// Whether the furnace can smelt now: the input has a smelting result that
/// differs from it, and the output slot is empty or holds the same item with
/// room for one more result.
fn can_burn(world: &World, container: &BlockContainer) -> bool {
    let smelter = container.kind.smelter().expect("furnace kinds smelt");
    let input = container.items.item(0).unwrap();
    if input.is_empty() {
        return false;
    }
    let Some(result) = result_stack(world, smelter.station, input) else {
        return false;
    };
    if result.item_id() == input.item_id() && result.damage == input.damage {
        return false;
    }
    let output = container.items.item(2).unwrap();
    if output.is_empty() {
        return true;
    }
    if output.item_id() != result.item_id()
        || output.damage != result.damage
        || output.nbt() != result.nbt()
    {
        return false;
    }
    if output.count < 64 && output.count < output.max_stack_size() {
        return true;
    }
    output.count < result.max_stack_size()
}

/// A burning furnace is saved whenever its burn time left is a multiple of
/// this, and with every change of its items or its flame: a chunk saved each
/// tick of a smelt would never rest. A reload takes a smelt back by less than
/// this, fuel and progress alike. Progress that runs back without a flame is
/// saved at the same steps, at the latest when none is left.
const FURNACE_SAVE_EVERY: i32 = 80;

/// The furnaces of a box are about to be copied from their block actors: brings those up
/// to this tick.
pub(crate) fn settle_furnaces(world: &mut World, min: IVec3, max: IVec3) {
    let Some(containers) = world.get_resource::<BlockContainers>() else {
        return;
    };
    let furnaces: Vec<IVec3> = containers
        .live
        .iter()
        .filter(|(pos, container)| {
            pos.cmpge(min).all() && pos.cmple(max).all() && container.kind.smelter().is_some()
        })
        .map(|(pos, _)| *pos)
        .collect();
    for pos in furnaces {
        save(world, pos);
    }
}

fn tick_furnace(world: &mut World, pos: IVec3, kind: ContainerKind) {
    let smelter = kind.smelter().expect("furnace kinds smelt");
    let cook = i32::from(smelter.cook_ticks);
    let Some(furnace) = container(world, pos) else {
        return;
    };
    let mut can = can_burn(world, furnace);
    if !can && furnace.furnace.lit_time == 0 && furnace.furnace.cook_time == 0 {
        return;
    }
    let snapshot = furnace.clone();
    let mut furnace = snapshot.clone();
    let was_lit = furnace.furnace.lit_time > 0;
    let mut slots_changed = false;
    if furnace.furnace.lit_time > 0 {
        furnace.furnace.lit_time -= 1;
    }
    if furnace.furnace.lit_time == 0 && can {
        let fuel = furnace.items.item(1).unwrap().clone();
        let duration = burn_ticks(&fuel, cook as u32) as i32;
        furnace.furnace.lit_time = duration;
        furnace.furnace.lit_duration = duration;
        if duration >= 1 && !fuel.is_empty() {
            let used = if fuel.item_id() == "minecraft:lava_bucket" {
                super::items::world_stack(world, "minecraft:bucket", 1)
                    .map_or_else(ItemStack::empty, ItemStack::into_slot)
            } else {
                fuel.grow(-1)
            };
            let _ = furnace.items.set_item(1, used);
            slots_changed = true;
        }
    }
    if furnace.furnace.lit_time > 0 && can {
        furnace.furnace.cook_time += 1;
        if furnace.furnace.cook_time == cook {
            furnace.furnace.cook_time = 0;
            can = can_burn(world, &furnace);
            if can {
                let input = furnace.items.item(0).unwrap().clone();
                let result =
                    result_stack(world, smelter.station, &input).expect("can_burn found a result");
                let output = furnace.items.item(2).unwrap().clone();
                let output = if output.is_empty() {
                    result.into_slot()
                } else {
                    output.grow(result.count as i16)
                };
                let _ = furnace.items.set_item(2, output);
                let fuel = furnace.items.item(1).unwrap();
                if input.item_id() == "minecraft:wet_sponge"
                    && fuel.item_id() == "minecraft:bucket"
                    && fuel.count == 1
                    && fuel.damage == 0
                    && let Some(water) =
                        super::items::world_stack(world, "minecraft:water_bucket", 1)
                {
                    let _ = furnace.items.set_item(1, water.into_slot());
                }
                let _ = furnace.items.set_item(0, input.grow(-1));
                slots_changed = true;
            }
        }
    } else if furnace.furnace.cook_time > 0 {
        furnace.furnace.cook_time = (furnace.furnace.cook_time - 2).clamp(0, cook);
    }
    let lit = furnace.furnace.lit_time > 0;
    if furnace.furnace == snapshot.furnace && !slots_changed && was_lit == lit {
        return;
    }
    let time = if lit {
        furnace.furnace.lit_time
    } else {
        furnace.furnace.cook_time
    };
    if let Some(mut live) = container_mut(world, pos) {
        *live = furnace;
    }
    if was_lit != lit {
        set_lit(world, pos, smelter, lit);
    }
    if slots_changed || was_lit != lit || time % FURNACE_SAVE_EVERY == 0 {
        save(world, pos);
    }
    if slots_changed {
        refresh_viewers(world, pos, None);
    }
}

/// Swap between the lit and unlit block, keeping the facing.
fn set_lit(world: &mut World, pos: IVec3, smelter: crate::block_entity::Smelter, lit: bool) {
    let blocks = world.resource::<BlockRegistryResource>().0.clone();
    let target = if lit { smelter.lit } else { smelter.unlit };
    let Some(entry) = blocks.get_by_name(target) else {
        return;
    };
    let mut state = entry.default_state_id;
    if let Some(direction) = state_value(world, pos, "minecraft:cardinal_direction") {
        state = entry
            .with_state_value(state, "minecraft:cardinal_direction", direction)
            .unwrap_or(state);
    }
    super::blocks::set_block(world, pos, state, false);
}

/// Hopper output direction from `facing_direction` (0 down, 2..5 horizontal).
fn hopper_target(world: &World, pos: IVec3) -> IVec3 {
    let facing = match state_value(world, pos, "facing_direction") {
        Some(StateValue::Int(value)) => value,
        _ => 0,
    };
    pos + match facing {
        2 => IVec3::NEG_Z,
        3 => IVec3::Z,
        4 => IVec3::NEG_X,
        5 => IVec3::X,
        _ => IVec3::NEG_Y,
    }
}

/// Insert one item of `stack` into `slots[range]`, merging first.
fn insert_one(slots: &mut Inventory, range: std::ops::Range<usize>, stack: &ItemStack) -> bool {
    let one = stack.clone().with_count(1);
    for slot in range.clone() {
        let target = slots.item(slot).unwrap();
        if !target.is_empty() && target.comparable(&one) && target.count < target.max_stack_size() {
            let grown = target.grow(1);
            let _ = slots.set_item(slot, grown);
            return true;
        }
    }
    for slot in range {
        if slots.item(slot).unwrap().is_empty() {
            let _ = slots.set_item(slot, one.with_net_id(0).into_slot());
            return true;
        }
    }
    false
}

/// Whether one item of `stack` finds room in `slots` ([`insert_one`]).
fn has_room<'a>(mut slots: impl Iterator<Item = &'a ItemStack>, stack: &ItemStack) -> bool {
    slots
        .any(|slot| slot.is_empty() || slot.count < slot.max_stack_size() && slot.comparable(stack))
}

/// Slots of a container a hopper may insert `stack` into, entering from
/// above (`from_above`) or a side.
fn insert_range(
    world: &World,
    kind: ContainerKind,
    size: usize,
    stack: &ItemStack,
    from_above: bool,
) -> Option<std::ops::Range<usize>> {
    match kind {
        ContainerKind::EnderChest => None,
        ContainerKind::ShulkerBox if is_shulker_box(stack.item_id()) => None,
        ContainerKind::BrewingStand => brewing::hopper_slots(world, stack, from_above),
        _ if kind.smelter().is_some() => {
            if from_above {
                Some(0..1)
            } else {
                (burn_ticks(stack, 200) > 0).then_some(1..2)
            }
        }
        _ => Some(0..size),
    }
}

/// Put one item of `stack` into `slots`, those of the container at `pos`, as
/// a hopper does that enters from above or a side.
fn insert_into(
    world: &World,
    (pos, kind): (IVec3, ContainerKind),
    slots: &mut Inventory,
    stack: &ItemStack,
    from_above: bool,
) -> bool {
    if kind == ContainerKind::Crafter {
        return crafter::insert(world, pos, slots, stack);
    }
    insert_range(world, kind, slots.size(), stack, from_above)
        .is_some_and(|range| insert_one(slots, range, stack))
}

/// Whether a hopper below may pull `stack` from `slot`.
fn gives(kind: ContainerKind, slot: usize, stack: &ItemStack) -> bool {
    match kind {
        ContainerKind::EnderChest => false,
        _ if kind.smelter().is_some() => {
            slot == 2 || slot == 1 && stack.item_id() == "minecraft:bucket"
        }
        ContainerKind::BrewingStand => brewing::BOTTLES.contains(&slot),
        _ => true,
    }
}

/// Slots a hopper below may pull from, in the order it does: what a furnace made first.
fn extract_slots(kind: ContainerKind, slots: &Inventory) -> Vec<usize> {
    let stacks = slots.slots().iter().enumerate();
    let mut out: Vec<usize> = stacks
        .filter(|(slot, stack)| gives(kind, *slot, stack))
        .map(|(slot, _)| slot)
        .collect();
    if kind.smelter().is_some() {
        out.reverse();
    }
    out
}

/// A hopper's cooldown runs in every tick; it moves items in every second one, when
/// `moves` (BDS 1.26.51, `technical/hoppers.json`).
fn tick_hopper(world: &mut World, pos: IVec3, moves: bool) {
    let disabled = matches!(
        state_value(world, pos, "toggle_bit"),
        Some(StateValue::Byte(1))
    );
    let Some(mut cooldown) = container(world, pos).map(|c| c.transfer_cooldown) else {
        return;
    };
    if cooldown > 0 {
        cooldown -= 1;
        if let Some(mut hopper) = container_mut(world, pos) {
            hopper.transfer_cooldown = cooldown;
        }
        if cooldown > 0 || disabled {
            if cooldown == 0 {
                save(world, pos);
            }
            return;
        }
    }
    if disabled || !moves {
        return;
    }
    let pushed = hopper_push(world, pos);
    let pulled = hopper_pull(world, pos);
    if pushed || pulled {
        if let Some(mut hopper) = container_mut(world, pos) {
            hopper.transfer_cooldown = HOPPER_COOLDOWN;
        }
        save(world, pos);
        refresh_viewers(world, pos, None);
    }
}

/// Whether a hopper with `items` surely puts nothing into what is at `target`: most have
/// nothing to give, or stand over a full chest. Told without a copy of the slots.
fn pushes_nothing(world: &World, items: &Inventory, target: IVec3, from_above: bool) -> bool {
    let mut stacks = items.slots().iter().filter(|stack| !stack.is_empty());
    let Some((kind, slots)) = settled_view(world, target) else {
        return stacks.next().is_none() && kind_at(world, target).is_none();
    };
    let slots = || slots.into_iter().flatten();
    stacks.all(|stack| {
        // A crafter chooses the slot itself.
        kind != ContainerKind::Crafter
            && insert_range(world, kind, slots().count(), stack, from_above)
                .is_none_or(|range| !has_room(slots().take(range.end).skip(range.start), stack))
    })
}

/// Whether a hopper with `items` surely takes nothing out of the container at `above`.
fn pulls_nothing(world: &World, items: &Inventory, above: IVec3) -> bool {
    settled_view(world, above).is_some_and(|(kind, slots)| {
        (slots.into_iter().flatten().enumerate()).all(|(slot, stack)| {
            stack.is_empty() || !gives(kind, slot, stack) || !has_room(items.slots().iter(), stack)
        })
    })
}

fn hopper_push(world: &mut World, pos: IVec3) -> bool {
    let target = hopper_target(world, pos);
    let from_above = target == pos + IVec3::NEG_Y;
    let idle = |hopper: &BlockContainer| pushes_nothing(world, &hopper.items, target, from_above);
    !container(world, pos).is_none_or(idle) && push_into(world, pos, target, from_above)
}

/// Push one item of the hopper at `pos` into what is at `target`.
fn push_into(world: &mut World, pos: IVec3, target: IVec3, from_above: bool) -> bool {
    let Some((target_kind, mut target_slots)) =
        load(world, target).and_then(|_| view(world, target))
    else {
        return push_into_actor(world, pos, target);
    };
    let Some(mut hopper) = container(world, pos).map(|c| c.items.clone()) else {
        return false;
    };
    let wakes = target_kind == ContainerKind::Hopper
        && (0..target_slots.size()).all(|slot| target_slots.item(slot).unwrap().is_empty());
    for slot in 0..hopper.size() {
        let stack = hopper.item(slot).unwrap().clone();
        if stack.is_empty() {
            continue;
        }
        if insert_into(
            world,
            (target, target_kind),
            &mut target_slots,
            &stack,
            from_above,
        ) {
            let _ = hopper.set_item(slot, stack.grow(-1));
            if let Some(mut live) = container_mut(world, pos) {
                live.items = hopper;
            }
            store_view(world, target, &target_slots);
            // An empty hopper hands on what it gets a whole wait later, whichever of
            // the two has its turn first (`technical/hoppers.json`, the row).
            if wakes && let Some(mut next) = container_mut(world, target) {
                next.transfer_cooldown = HOPPER_COOLDOWN;
            }
            refresh_viewers(world, target, None);
            return true;
        }
    }
    false
}

/// Push one item of the hopper at `pos` into the composter or pot at `target`, or
/// the actor with a container there.
fn push_into_actor(world: &mut World, pos: IVec3, target: IVec3) -> bool {
    let Some(mut hopper) = container(world, pos).map(|c| c.items.clone()) else {
        return false;
    };
    for slot in 0..hopper.size() {
        let stack = hopper.item(slot).unwrap().clone();
        if stack.is_empty() {
            continue;
        }
        let from_above = target == pos + IVec3::NEG_Y;
        let taken = super::utility::fed(world, target, &stack, from_above)
            .or_else(|| actors::insert(world, target, &stack));
        match taken {
            None => return false,
            Some(false) => {}
            Some(true) => {
                let _ = hopper.set_item(slot, stack.grow(-1));
                if let Some(mut live) = container_mut(world, pos) {
                    live.items = hopper;
                }
                return true;
            }
        }
    }
    false
}

/// The block space above the hopper at `pos`, where items rest on it.
fn above_hopper(pos: IVec3) -> Aabb {
    Aabb {
        min: pos.as_dvec3() + DVec3::new(0.0, 0.5, 0.0),
        max: pos.as_dvec3() + DVec3::new(1.0, 2.0, 1.0),
    }
}

fn hopper_pull(world: &mut World, pos: IVec3) -> bool {
    let above = pos + IVec3::Y;
    if container(world, pos).is_none_or(|hopper| pulls_nothing(world, &hopper.items, above)) {
        return false;
    }
    let area = above_hopper(pos);
    if super::blocks::block_at(world, above.into()) == Some(*crate::world::chunk::blocks::AIR)
        && actors::none_in(world, above, area)
    {
        return false;
    }
    pull_from(world, pos, above, area)
}

/// Pull one item of the container at `above`, or the items in `area`, into the hopper at
/// `pos`.
fn pull_from(world: &mut World, pos: IVec3, above: IVec3, area: Aabb) -> bool {
    let Some(mut hopper) = container(world, pos).map(|c| c.items.clone()) else {
        return false;
    };
    let pulled = pull_from_container(world, above, &mut hopper, None)
        .unwrap_or_else(|| pull_items(world, area, &mut hopper));
    if pulled && let Some(mut live) = container_mut(world, pos) {
        live.items = hopper;
    }
    pulled
}

/// Move one item that fits from the container block at `above`, or the actor
/// with a container there, into `hopper`, which is the actor `itself`'s:
/// `None` when there is no container, else whether an item moved.
fn pull_from_container(
    world: &mut World,
    above: IVec3,
    hopper: &mut Inventory,
    itself: Option<Entity>,
) -> Option<bool> {
    let Some((source_kind, mut source)) = load(world, above).and_then(|_| view(world, above))
    else {
        let size = hopper.size();
        return super::utility::emptied(world, above, |stack| insert_one(hopper, 0..size, stack))
            .or_else(|| actors::extract(world, above, hopper, itself));
    };
    let size = hopper.size();
    for slot in extract_slots(source_kind, &source) {
        let stack = source.item(slot).unwrap().clone();
        if stack.is_empty() || !insert_one(hopper, 0..size, &stack) {
            continue;
        }
        let _ = source.set_item(slot, stack.grow(-1));
        if source_kind.smelter().is_some() && slot == 2 {
            let reward = (xp_multiplier(&stack) * 100.0) as i32;
            if let Some(mut furnace) = container_mut(world, above) {
                furnace.furnace.stored_xp += reward;
            }
        }
        store_view(world, above, &source);
        refresh_viewers(world, above, None);
        return Some(true);
    }
    Some(false)
}

/// Collect the dropped items in `area` into `hopper`. Returns whether it got
/// any.
fn pull_items(world: &mut World, area: Aabb, hopper: &mut Inventory) -> bool {
    let mut changed = false;
    for entity in actors::items_in(world, area) {
        let Some(stack) = actors::lying(world, entity) else {
            continue;
        };
        let (added, leftover) = hopper.add_item(stack);
        if added == 0 {
            continue;
        }
        changed = true;
        if leftover.is_empty() {
            world.despawn(entity);
        } else if let Some(mut item) = world.get_mut::<ItemEntityStack>(entity) {
            item.0 = leftover;
        }
    }
    changed
}

/// Forget the cached actor when another path replaced a container block with
/// a different kind (plugins, falling blocks); its chunk actor is gone too. A new
/// container that works by itself begins to.
pub fn forget_replaced(
    changed: On<crate::world::ecs::BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    containers: Option<ResMut<BlockContainers>>,
) {
    let (Some(blocks), Some(mut containers)) = (blocks, containers) else {
        return;
    };
    let event = changed.event();
    let entry = |runtime_id: u32| blocks.0.get_by_runtime_id(runtime_id);
    let kind = |runtime_id: u32| {
        entry(runtime_id).and_then(|entry| ContainerKind::from_block(&entry.string_id))
    };
    let (old, new) = (kind(event.old_block), kind(event.new_block));
    if old.is_none() && new.is_none() {
        return;
    }
    let same_block =
        entry(event.old_block).map(|entry| entry.id) == entry(event.new_block).map(|e| e.id);
    if old != new || !same_block && !new.is_some_and(ContainerKind::changes_block) {
        containers.live.remove(&event.block_pos);
        // A hopper that a command set works before anybody looks into it.
        if new.is_some_and(ContainerKind::ticks) {
            containers.ticking.insert(event.block_pos.to_array());
        } else {
            containers.ticking.remove(&event.block_pos.to_array());
        }
    } else if !same_block && new == Some(ContainerKind::CopperChest) {
        containers.reaged.push(event.block_pos);
    }
}

/// The actor of the container at `pos` when its block, `old`, is about to
/// become `new`, another block of the same container (a copper chest ages):
/// the chunk drops an actor whose block changes, so the caller stores this
/// one again.
pub(super) fn actor_kept(
    world: &World,
    chunk: Entity,
    pos: IVec3,
    old: u32,
    new: u32,
) -> Option<BlockEntity> {
    if old == new {
        return None;
    }
    let blocks = &world.get_resource::<BlockRegistryResource>()?.0;
    let kind = |state| ContainerKind::from_block(&blocks.get_by_runtime_id(state)?.string_id);
    let container = kind(old).filter(|kind| kind.changes_block())?;
    if kind(new) != Some(container) {
        return None;
    }
    let actors = world.get::<ChunkData>(chunk)?.inner.block_entities();
    actors
        .iter()
        .find(|actor| actor.position() == pos.to_array())
        .cloned()
}

#[cfg(test)]
mod tests;
