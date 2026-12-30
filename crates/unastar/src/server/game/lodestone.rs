//! Lodestones and the compasses that point to them.
//!
//! A compass used on a lodestone becomes a lodestone compass whose item data
//! names the lodestone by a number, `trackingHandle`; the lodestone keeps the
//! same number in its block actor (both tags as public documentation lists
//! them). A client that shows such a compass asks for the number
//! (`PositionTrackingDBClientRequest`) and is told where the lodestone is, or
//! that there is none ([`answer`]); when one comes or goes, those who know its
//! number hear it. Where a lodestone is, only a player with its compass is
//! told ([`knows`]): the numbers of a BDS world count from 1.
//! The answer's fields are those public server software sends.
//!
//! The list of the numbered lodestones of every dimension is saved with the
//! world, in a record of ours (`unastar_lodestones`, `world::level_data`), so that
//! one is known wherever it is. BDS keeps such a list too, in a layout that was
//! never recorded. A lodestone of a world it saved is known once its chunk has been loaded.
//! BDS counts the numbers up; here they are drawn at random
//! ([`Lodestones::fresh_handle`]), so that a new lodestone never takes the number of
//! one of those.
//!
//! What a chunk holds has the last word: a lodestone that is listed and not
//! there when its chunk loads is forgotten.

use std::collections::{BTreeMap, HashMap, VecDeque};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::bedrock::codec::Nbt;
use jolyne::valentine::types::{
    EnumsPositionTrackingDbClientRequestPacketPayloadAction as Request,
    EnumsPositionTrackingDbServerBroadcastPacketPayloadAction as Action, PositionTrackingId,
};
use jolyne::valentine::{
    McpePacket, PositionTrackingDbClientRequestPacket, PositionTrackingDbServerBroadcastPacket,
};
use zuri_nbt::{NBTTag, encoding::NetworkLittleEndian, tag};

use super::block_actors::{self, byte, int, string};
use super::containers;
use super::item_use::{give_or_drop, set_slot};
use super::types::BlockRegistryResource;
use crate::dimension::{Dimension, worlds};
use crate::ecs::TickCounter;
use crate::entity::components::{
    ContainerWindows, GameMode, Inventory, MainInventory, OffhandSlot, PlayerSession, PlayerUi,
    ScreenKind,
};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::network::outbound::SharedPacket;
use crate::registry::block::BlockId;
use crate::storage::level::nbt::{Tag, read_record, write_record};
use crate::world::ecs::{
    BlockChanged, ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords,
};

/// The compass that points to a lodestone.
pub(crate) const LODESTONE_COMPASS: &str = "minecraft:lodestone_compass";

/// The number of a lodestone in its compass and its block actor.
const TRACKING_HANDLE: &str = "trackingHandle";

/// The lodestone's block actor.
const ACTOR: &str = "Lodestone";

const LINK_SOUND: &str = "lodestone_compass.link_compass_to_lodestone";

/// Numbers are drawn from here to `i32::MAX`: above any that BDS counted.
const FIRST_HANDLE: i32 = 1 << 30;

/// Requests of one player answered in a tick: more than the compasses a
/// client can come to see at once (its inventory and a double chest).
const MAX_REQUESTS: u16 = 128;

/// Numbers remembered of the compasses a player asked for; the oldest goes
/// first.
const MAX_ASKED: usize = 256;

/// The `status` of a lodestone that is there and of one that is not.
const STATUS_FOUND: u8 = 0;
const STATUS_GONE: u8 = 2;

/// Where a lodestone is; those of a chunk follow one another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    dimension: i32,
    column: (i32, i32),
    block: [i32; 3],
}

impl Place {
    fn new(dimension: i32, pos: IVec3) -> Self {
        Self {
            dimension,
            column: world_to_chunk_coords(pos.x, pos.z),
            block: pos.to_array(),
        }
    }

    /// At `pos` of the current dimension.
    fn here(world: &World, pos: IVec3) -> Self {
        Self::new(dimension_of(world.get_resource::<ChunkManager>()), pos)
    }
}

fn dimension_of(chunks: Option<&ChunkManager>) -> i32 {
    chunks.map_or(0, ChunkManager::dimension)
}

/// The numbered lodestones of every dimension.
#[derive(Resource, Debug, Default)]
pub(crate) struct Lodestones {
    blocks: HashMap<i32, Place>,
    handles: BTreeMap<Place, i32>,
}

/// The list in its record, five ints for each: number, dimension, x, y, z.
const LIST: &str = "Lodestones";

impl Lodestones {
    /// Whether the lodestone at `place` has the number `handle` now; no when
    /// another one has it (a copied block actor).
    fn note(&mut self, handle: i32, place: Place) -> bool {
        if self.blocks.contains_key(&handle) || self.handles.contains_key(&place) {
            return false;
        }
        self.blocks.insert(handle, place);
        self.handles.insert(place, handle);
        true
    }

    fn forget(&mut self, place: Place) -> Option<i32> {
        let handle = self.handles.remove(&place)?;
        self.blocks.remove(&handle);
        Some(handle)
    }

    /// The lodestones listed for a chunk.
    fn in_column(&self, dimension: i32, column: (i32, i32)) -> impl Iterator<Item = Place> + '_ {
        let end = |y: i32| Place {
            dimension,
            column,
            block: [y; 3],
        };
        self.handles
            .range(end(i32::MIN)..=end(i32::MAX))
            .map(|(place, _)| *place)
    }

    /// The record of the list; `None` when it is empty.
    pub(crate) fn to_record(&self) -> Option<Vec<u8>> {
        let list = self.handles.iter().flat_map(|(place, handle)| {
            let [x, y, z] = place.block;
            [*handle, place.dimension, x, y, z]
        });
        (!self.handles.is_empty()).then(|| {
            let list = Tag::IntArray(list.collect());
            write_record(&BTreeMap::from([(LIST.to_owned(), list)]))
        })
    }

    /// The list of a record; `None` when any of it is unreadable.
    pub(crate) fn from_record(record: &[u8]) -> Option<Self> {
        let root = read_record(record).ok()?;
        let Some(Tag::IntArray(list)) = root.get(LIST) else {
            return None;
        };
        let (rows, rest) = list.as_chunks::<5>();
        let mut lodestones = Self::default();
        let sound = rows.iter().all(|&[handle, dimension, x, y, z]| {
            Dimension::try_from(dimension).is_ok()
                && lodestones.note(handle, Place::new(dimension, IVec3::new(x, y, z)))
        });
        (sound && rest.is_empty()).then_some(lodestones)
    }

    /// A number no known lodestone has.
    fn fresh_handle(&self) -> i32 {
        loop {
            let handle = (rand::random::<i32>() & i32::MAX) | FIRST_HANDLE;
            if !self.blocks.contains_key(&handle) {
                return handle;
            }
        }
    }
}

/// What a player asked for this tick.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct Requests {
    tick: u64,
    count: u16,
}

/// The numbers a player asked for while it had their compass: its client goes
/// on showing them.
#[derive(Component, Debug, Default)]
pub(crate) struct Asked(VecDeque<i32>);

/// Add what lodestones need to a server's world.
pub(crate) fn install(world: &mut World) {
    world.add_observer(note_loaded);
    world.add_observer(note_replaced);
}

/// Observer: the numbered lodestones of a chunk that loads. One that was not
/// listed is told to those who asked before, and so is one that is gone.
fn note_loaded(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    manager: Option<Res<ChunkManager>>,
    lodestones: Option<Res<Lodestones>>,
    mut commands: Commands,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(add.entity), blocks) else {
        return;
    };
    let dimension = dimension_of(manager.as_deref());
    let is_lodestone = |[x, y, z]: [i32; 3]| {
        let (x, y, z) = world_to_local_coords(x, y, z);
        blocks
            .0
            .is(chunk.inner.get_block(x, y, z), BlockId::LODESTONE)
    };
    if let Some(lodestones) = &lodestones {
        let column = (chunk.inner.x, chunk.inner.z);
        for place in lodestones.in_column(dimension, column) {
            if !is_lodestone(place.block) {
                commands.queue(move |world: &mut World| lose(world, place));
            }
        }
    }
    for actor in chunk.inner.block_entities() {
        let block = actor.position();
        if !is_lodestone(block) {
            continue;
        }
        let Some(Ok(fields)) = actor.bedrock_compound() else {
            continue;
        };
        if let Some(NBTTag::Int(handle)) = fields.0.get(TRACKING_HANDLE) {
            let (handle, place) = (handle.0, Place::new(dimension, IVec3::from_array(block)));
            commands.queue(move |world: &mut World| {
                if world
                    .get_resource_or_init::<Lodestones>()
                    .note(handle, place)
                {
                    tell(world, Action::Update, handle, place);
                }
            });
        }
    }
}

/// The lodestone at `place` is gone.
fn lose(world: &mut World, place: Place) {
    if let Some(handle) = world.get_resource_or_init::<Lodestones>().forget(place) {
        tell(world, Action::Destroy, handle, place);
    }
}

/// Observer: a numbered lodestone that became another block. A lodestone put
/// in its place gets a number of its own.
fn note_replaced(
    changed: On<BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    manager: Option<Res<ChunkManager>>,
    lodestones: Option<ResMut<Lodestones>>,
    mut commands: Commands,
) {
    let event = changed.event();
    let Some(mut lodestones) = lodestones else {
        return;
    };
    let place = Place::new(dimension_of(manager.as_deref()), event.block_pos);
    if !lodestones.handles.contains_key(&place)
        || blocks.is_some_and(|blocks| blocks.0.is(event.new_block, BlockId::LODESTONE))
    {
        return;
    }
    if let Some(handle) = lodestones.forget(place) {
        commands.queue(move |world: &mut World| tell(world, Action::Destroy, handle, place));
    }
}

/// The number of the lodestone at `pos`, which it gets with its first compass.
fn handle_of(world: &mut World, pos: IVec3) -> Option<i32> {
    let place = Place::here(world, pos);
    let lodestones = world.get_resource_or_init::<Lodestones>();
    if let Some(&handle) = lodestones.handles.get(&place) {
        return Some(handle);
    }
    let handle = lodestones.fresh_handle();
    let mut fields = block_actors::header(ACTOR, pos);
    fields.insert(TRACKING_HANDLE.into(), int(handle));
    block_actors::write(world, pos, tag::Compound(fields))?;
    world.resource_mut::<Lodestones>().note(handle, place);
    Some(handle)
}

/// `player` uses the compass `stack` in hotbar `slot` on the block at `pos`:
/// one of it points there now, when that is a lodestone. A creative player
/// keeps the compass and gets the new one as well.
pub(crate) fn link(
    world: &mut World,
    player: Entity,
    slot: u8,
    stack: &ItemStack,
    pos: IVec3,
) -> bool {
    let on_lodestone = world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::LODESTONE));
    if !on_lodestone {
        return false;
    }
    let Some(compass) = super::world_stack(world, LODESTONE_COMPASS, 1) else {
        return false;
    };
    let Some(handle) = handle_of(world, pos) else {
        return false;
    };
    // Its name and whatever else its data holds stay.
    let mut fields = item_tag(stack).unwrap_or_default();
    fields.0.insert(TRACKING_HANDLE.into(), int(handle));
    let linked = with_item_tag(&compass, fields);
    let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
    if !creative && stack.count <= 1 {
        set_slot(world, player, slot, linked);
    } else {
        if !creative {
            set_slot(world, player, slot, stack.grow(-1));
        }
        give_or_drop(world, player, linked);
    }
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, Some(player), centre, LINK_SOUND, -1);
    true
}

/// A client asks where the lodestone with a number is.
pub(crate) fn answer(
    world: &mut World,
    player: Entity,
    request: &PositionTrackingDbClientRequestPacket,
) {
    if request.action != Request::Query || !may_ask(world, player) {
        return;
    }
    let handle = request.id.value;
    // Whatever dimension it is in: the client compares that with its own.
    let place = knows(world, player, handle)
        .then(|| {
            let lodestones = world.get_resource::<Lodestones>()?;
            lodestones.blocks.get(&handle).copied()
        })
        .flatten();
    // One it may not know of is as one that is not there.
    let packet = match place {
        Some(place) => broadcast_packet(Action::Update, handle, place),
        None => broadcast_packet(Action::NotFound, handle, Place::here(world, IVec3::ZERO)),
    };
    if let Some(packet) = packet {
        block_actors::send(world, player, packet);
    }
}

/// Whether `player` may know where the lodestone `handle` is: it has a
/// compass with the number, in its inventory or the container it has open, or
/// asked for the number when it had one. That is remembered here.
fn knows(world: &mut World, player: Entity, handle: i32) -> bool {
    let asked = |asked: &Asked| asked.0.contains(&handle);
    if world.get::<Asked>(player).is_some_and(asked) {
        return true;
    }
    if !has_compass(world, player, handle) {
        return false;
    }
    let Ok(mut player) = world.get_entity_mut(player) else {
        return false;
    };
    if !player.contains::<Asked>() {
        player.insert(Asked::default());
    }
    if let Some(mut asked) = player.get_mut::<Asked>() {
        if asked.0.len() >= MAX_ASKED {
            asked.0.pop_front();
        }
        asked.0.push_back(handle);
    }
    true
}

/// Whether `player` sees a compass with the number `handle` in a slot of its
/// own or of the container it has open.
fn has_compass(world: &mut World, player: Entity, handle: i32) -> bool {
    let points_there = |stack: &ItemStack| {
        stack.item_id() == LODESTONE_COMPASS
            && item_tag(stack).is_some_and(|fields| {
                matches!(fields.0.get(TRACKING_HANDLE), Some(NBTTag::Int(there)) if there.0 == handle)
            })
    };
    let in_slots = |slots: &Inventory| slots.slots().iter().any(points_there);
    let carried = world
        .get::<MainInventory>(player)
        .is_some_and(|main| in_slots(&main.0))
        || world
            .get::<OffhandSlot>(player)
            .is_some_and(|offhand| points_there(&offhand.0))
        || world
            .get::<PlayerUi>(player)
            .is_some_and(|ui| in_slots(&ui.0));
    if carried {
        return true;
    }
    let screen = world
        .get::<ContainerWindows>(player)
        .map(ContainerWindows::screen);
    let Some(ScreenKind::Block(screen)) = screen else {
        return false;
    };
    containers::window_slots(world, player, screen).is_some_and(|slots| in_slots(&slots))
}

/// Counts a request of `player`: whether it is still answered this tick.
fn may_ask(world: &mut World, player: Entity) -> bool {
    let tick = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current);
    let count = match world.get::<Requests>(player) {
        Some(requests) if requests.tick == tick => requests.count,
        _ => 0,
    };
    if count >= MAX_REQUESTS {
        return false;
    }
    let Ok(mut player) = world.get_entity_mut(player) else {
        return false;
    };
    player.insert(Requests {
        tick,
        count: count + 1,
    });
    true
}

/// Tell the players who know the lodestone at `place` what became of it; those
/// in other dimensions if they asked for it before.
fn tell(world: &mut World, action: Action, handle: i32, place: Place) {
    let Some(packet) = broadcast_packet(action, handle, place) else {
        return;
    };
    let mut sessions = world.query_filtered::<Entity, With<PlayerSession>>();
    let players: Vec<Entity> = sessions.iter(world).collect();
    let packet = SharedPacket::new(packet);
    for player in players {
        if knows(world, player, handle)
            && let Some(session) = world.get::<PlayerSession>(player)
        {
            let _ = session.share(&packet);
        }
    }
    for world in worlds(world).skip(1) {
        let Some(mut others) = world.try_query::<(&PlayerSession, &Asked)>() else {
            continue;
        };
        for (session, asked) in others.iter(world) {
            if asked.0.contains(&handle) {
                let _ = session.share(&packet);
            }
        }
    }
}

/// The server's word on the lodestone with the number `handle`.
fn broadcast_packet(action: Action, handle: i32, place: Place) -> Option<McpePacket> {
    let status = if action == Action::Update {
        STATUS_FOUND
    } else {
        STATUS_GONE
    };
    let fields = HashMap::from([
        ("version".to_owned(), byte(1)),
        ("dim".to_owned(), int(place.dimension)),
        ("id".to_owned(), string(&format!("0x{handle:08X}"))),
        (
            "pos".to_owned(),
            NBTTag::List(tag::List(place.block.map(int).to_vec())),
        ),
        ("status".to_owned(), byte(status)),
    ]);
    let mut data = Vec::new();
    if let Err(error) =
        NBTTag::Compound(tag::Compound(fields)).write(&mut data, NetworkLittleEndian)
    {
        tracing::warn!(%error, handle, "a lodestone's position did not encode");
        return None;
    }
    Some(McpePacket::from(PositionTrackingDbServerBroadcastPacket {
        action,
        id: PositionTrackingId { value: handle },
        positiontrackingdata: Nbt(data.into()),
    }))
}

#[cfg(test)]
mod tests;
