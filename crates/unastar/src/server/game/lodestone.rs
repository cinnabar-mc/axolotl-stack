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
//! BDS counts the numbers up and keeps the list in the world's own records.
//! Here a lodestone is known once its chunk has been loaded, and numbers are
//! drawn at random ([`Lodestones::fresh_handle`]), so that a new lodestone never takes the
//! number of one whose chunk has not been loaded since the server started.

use std::collections::{HashMap, VecDeque};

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
use crate::dimension::worlds;
use crate::ecs::TickCounter;
use crate::entity::components::{
    ContainerWindows, GameMode, Inventory, MainInventory, OffhandSlot, PlayerSession, PlayerUi,
    ScreenKind,
};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::registry::block::BlockId;
use crate::world::ecs::{BlockChanged, ChunkData, ChunkManager, world_to_local_coords};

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

/// The numbered lodestones of one dimension's chunks loaded since the server
/// started.
#[derive(Resource, Debug, Default)]
pub(crate) struct Lodestones {
    blocks: HashMap<i32, IVec3>,
    handles: HashMap<IVec3, i32>,
}

impl Lodestones {
    /// Whether the lodestone at `pos` has the number `handle` now; no when
    /// another one has it (a copied block actor).
    fn note(&mut self, handle: i32, pos: IVec3) -> bool {
        if self.blocks.contains_key(&handle) || self.handles.contains_key(&pos) {
            return false;
        }
        self.blocks.insert(handle, pos);
        self.handles.insert(pos, handle);
        true
    }

    fn forget(&mut self, pos: IVec3) -> Option<i32> {
        let handle = self.handles.remove(&pos)?;
        self.blocks.remove(&handle);
        Some(handle)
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
    world.init_resource::<Lodestones>();
    world.add_observer(note_loaded);
    world.add_observer(note_replaced);
}

/// Observer: the numbered lodestones of a chunk that loads. A client that
/// asked before was told there is none.
fn note_loaded(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut lodestones: ResMut<Lodestones>,
    mut commands: Commands,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(add.entity), blocks) else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let [x, y, z] = actor.position();
        let (local_x, local_y, local_z) = world_to_local_coords(x, y, z);
        let state = chunk.inner.get_block(local_x, local_y, local_z);
        if !blocks.0.is(state, BlockId::LODESTONE) {
            continue;
        }
        let Some(Ok(fields)) = actor.bedrock_compound() else {
            continue;
        };
        let pos = IVec3::new(x, y, z);
        if let Some(NBTTag::Int(handle)) = fields.0.get(TRACKING_HANDLE)
            && lodestones.note(handle.0, pos)
        {
            let handle = handle.0;
            commands.queue(move |world: &mut World| tell(world, Action::Update, handle, pos));
        }
    }
}

/// Observer: a numbered lodestone that became another block. A lodestone put
/// in its place gets a number of its own.
fn note_replaced(
    changed: On<BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut lodestones: ResMut<Lodestones>,
    mut commands: Commands,
) {
    let event = changed.event();
    let pos = event.block_pos;
    if !lodestones.handles.contains_key(&pos)
        || blocks.is_some_and(|blocks| blocks.0.is(event.new_block, BlockId::LODESTONE))
    {
        return;
    }
    if let Some(handle) = lodestones.forget(pos) {
        commands.queue(move |world: &mut World| tell(world, Action::Destroy, handle, pos));
    }
}

/// The number of the lodestone at `pos`, which it gets with its first compass.
fn handle_of(world: &mut World, pos: IVec3) -> Option<i32> {
    let lodestones = world.resource::<Lodestones>();
    if let Some(&handle) = lodestones.handles.get(&pos) {
        return Some(handle);
    }
    let handle = lodestones.fresh_handle();
    let mut fields = block_actors::header(ACTOR, pos);
    fields.insert(TRACKING_HANDLE.into(), int(handle));
    block_actors::write(world, pos, tag::Compound(fields))?;
    world.resource_mut::<Lodestones>().note(handle, pos);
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
    let found = knows(world, player, handle)
        .then(|| {
            worlds(world).find_map(|world| {
                let pos = *world.get_resource::<Lodestones>()?.blocks.get(&handle)?;
                broadcast_packet(world, Action::Update, handle, pos)
            })
        })
        .flatten();
    // One it may not know of is as one that is not there.
    let packet = found.or_else(|| broadcast_packet(world, Action::Notfound, handle, IVec3::ZERO));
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

/// Tell the players who know the lodestone at `pos` what became of it; those
/// in other dimensions if they asked for it before.
fn tell(world: &mut World, action: Action, handle: i32, pos: IVec3) {
    let Some(packet) = broadcast_packet(world, action, handle, pos) else {
        return;
    };
    let mut sessions = world.query_filtered::<Entity, With<PlayerSession>>();
    let players: Vec<Entity> = sessions.iter(world).collect();
    for player in players {
        if knows(world, player, handle) {
            block_actors::send(world, player, packet.clone());
        }
    }
    for world in worlds(world).skip(1) {
        let Some(mut others) = world.try_query::<(&PlayerSession, &Asked)>() else {
            continue;
        };
        for (session, asked) in others.iter(world) {
            if asked.0.contains(&handle) {
                let _ = session.send(packet.clone());
            }
        }
    }
}

/// The server's word on the lodestone with the number `handle`.
fn broadcast_packet(world: &World, action: Action, handle: i32, pos: IVec3) -> Option<McpePacket> {
    let dimension = world
        .get_resource::<ChunkManager>()
        .map_or(0, ChunkManager::dimension);
    let status = if action == Action::Update {
        STATUS_FOUND
    } else {
        STATUS_GONE
    };
    let fields = HashMap::from([
        ("version".to_owned(), byte(1)),
        ("dim".to_owned(), int(dimension)),
        ("id".to_owned(), string(&format!("0x{handle:08X}"))),
        (
            "pos".to_owned(),
            NBTTag::List(tag::List(pos.to_array().map(int).to_vec())),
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
