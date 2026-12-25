//! Maps: empty ones that start a map, the drawing of the world on the one in a
//! hand, and what players are sent of the maps they see.
//!
//! - [`start`]: an empty map is used and becomes a filled one.
//! - [`tick`]: held maps are drawn on ([`draw`]), players on them are marked,
//!   and everyone who has a map in view gets what changed ([`views`]).
//! - [`requested`]: a client that lacks a map it shows asks for it.
//! - [`items`]: the map items and the work of the cartography table.
//! - [`frames`]: the item frames that show maps.
//! - [`explorer`]: maps to a structure.
//! - [`data`], [`record`]: the maps of the world and how they are saved.
//!
//! The server draws every pixel. `MapInfoRequest` carries pixels of the client
//! and `MapCreateLockedCopy` an id it chose; both are ignored, and only a map
//! the player sees is answered. What one player can cause in a tick has a
//! limit: requests and new maps per player, blocks looked at ([`READS`]) and
//! columns of pixels sent ([`COLUMNS`]) for all of them.
//!
//! No capture shows BDS drawing or sending a map; the parity row `player.maps`
//! lists the values that are ours.

pub mod data;
mod draw;
mod explorer;
mod frames;
pub mod items;
mod record;
#[cfg(test)]
mod tests;
mod views;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::MapInfoRequestPacket;

pub use data::{Maps, UnsavedMaps};
pub(crate) use explorer::explorer_map;

use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    GameMode, HeldSlot, MainInventory, OffhandSlot, PlayerSession, PlayerUi, Position, Rotation,
    RuntimeEntityId,
};
use crate::item::ItemStack;
use crate::world::ecs::ChunkManager;
use data::MapData;
use draw::Terrain;
use frames::FramedMaps;
use items::{Shown, shown};
use views::{MapViews, Marker};

/// Blocks looked at in a tick for all maps held; further holders wait for the
/// next.
const READS: usize = 32 * 1024;
/// Columns of pixels (512 bytes each) sent in a tick, to one player and to all.
const PLAYER_COLUMNS: usize = 64;
const COLUMNS: usize = 1024;
/// Ticks between two looks at where the players and frames on a map are.
const MARKER_TICKS: u64 = 5;
/// Marks a map shows, at most.
const MAX_MARKERS: usize = 128;
/// Ticks between two looks at whether a player still sees its maps.
const SIGHT_TICKS: u64 = 40;

/// The marks of every map someone sees marks on.
#[derive(Resource, Debug, Default)]
struct Markers(HashMap<i64, Arc<[Marker]>>);

/// Add what maps need to a server's world.
pub(crate) fn install(world: &mut World) {
    world.init_resource::<Maps>();
    world.init_resource::<Markers>();
    world.init_resource::<FramedMaps>();
    world.add_observer(frames::note_loaded);
    world.add_observer(frames::note_changed);
}

/// The item frame at `pos` was given an item or lost it.
pub(crate) fn frame_changed(world: &mut World, pos: IVec3) {
    frames::changed(world, pos);
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// The views of `player`, which gets them with the first map it sees.
fn views_of(world: &mut World, player: Entity) -> Option<Mut<'_, MapViews>> {
    if world.get::<MapViews>(player).is_none() {
        world
            .get_entity_mut(player)
            .ok()?
            .insert(MapViews::default());
    }
    world.get_mut::<MapViews>(player)
}

/// A new map of the world around `at`.
fn around(world: &World, at: DVec3) -> MapData {
    let dimension = world
        .get_resource::<ChunkManager>()
        .map_or(0, ChunkManager::dimension);
    MapData::around(at.x.floor() as i32, at.z.floor() as i32, 0, dimension)
}

/// `player` uses the empty map `stack` in hotbar `slot`: one of it becomes a
/// filled map of the part of the world around the player, which takes its
/// place or goes to the inventory when some are left (captured).
pub(crate) fn start(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    let tick = now(world);
    let Some(at) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    if !views_of(world, player).is_some_and(|mut views| views.may_start(tick)) {
        return;
    }
    let map = around(world, at);
    let mut maps = world.get_resource_or_init::<Maps>();
    let id = maps.free_id();
    maps.insert(id, map);
    let index = maps.count();
    let Some(filled) = world
        .get_resource::<crate::server::game::inventory::stations::StationRules>()
        .map(|rules| rules.maps.started(stack, id, index))
    else {
        return;
    };
    let rest = if world.get::<GameMode>(player) == Some(&GameMode::Creative) {
        stack.clone()
    } else {
        stack.grow(-1)
    };
    if rest.is_empty() {
        super::item_use::set_slot(world, player, slot, filled);
    } else {
        super::item_use::set_slot(world, player, slot, rest);
        super::item_use::give_or_drop(world, player, filled);
    }
}

/// The maps among the items a client of `player` can show: those in its hands,
/// its inventory, on its cursor and in a table it has open.
fn carried(world: &World, player: Entity) -> impl Iterator<Item = Shown> + '_ {
    let main = world.get::<MainInventory>(player).map(|slots| &slots.0);
    let ui = world.get::<PlayerUi>(player).map(|slots| &slots.0);
    let offhand = world.get::<OffhandSlot>(player).map(|slot| &slot.0);
    main.into_iter()
        .chain(ui)
        .flat_map(|slots| slots.slots())
        .chain(offhand)
        .filter_map(shown)
}

/// Map `id` as `player` sees it on an item: with players when one of the items
/// shows them.
fn sight(world: &World, player: Entity, id: i64) -> Option<Shown> {
    let framed = world
        .get_resource::<FramedMaps>()
        .and_then(|frames| frames.seen_by(world, player, id))
        .map(|players| Shown {
            id,
            players,
            leads_to: None,
        });
    carried(world, player)
        .filter(|map| map.id == id)
        .chain(framed)
        .reduce(|one, other| Shown {
            players: one.players || other.players,
            ..one
        })
}

/// A client asks for a map it has an item of but no pixels. The pixels it
/// claims to know are not looked at.
pub(crate) fn requested(world: &mut World, player: Entity, packet: &MapInfoRequestPacket) {
    let tick = now(world);
    if !views_of(world, player).is_some_and(|mut views| views.may_ask(tick)) {
        return;
    }
    let id = packet.map_unique_id.actor_unique_id;
    let Some(map) = sight(world, player, id) else {
        return;
    };
    let Some(at) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    if !ensure(world, player, map, at) {
        return;
    }
    if let Some(mut views) = views_of(world, player) {
        views.ask(id, map.players, tick);
    }
}

/// Whether there is the map an item shows, or will be soon. An item can name one
/// that was never drawn (loot, `/give`): it is started around `player`, at `at`,
/// who sees it first, and an explorer map where it leads.
fn ensure(world: &mut World, player: Entity, map: Shown, at: DVec3) -> bool {
    let Shown { id, leads_to, .. } = map;
    let maps = world.get_resource_or_init::<Maps>();
    if maps.sought.contains(&id) {
        return true;
    }
    if !maps.is_free(id) {
        return maps.get(id).is_some();
    }
    if let Some(destination) = leads_to
        && crate::world::search::makes(world, destination)
    {
        return explorer::seek(world, player, id, destination, at);
    }
    let map = around(world, at);
    world.resource_mut::<Maps>().insert(id, map);
    true
}

/// A player with a map in a hand.
struct Holder {
    player: Entity,
    map: Shown,
    at: DVec3,
}

type Hands = (
    Entity,
    &'static MainInventory,
    &'static HeldSlot,
    &'static OffhandSlot,
    &'static Position,
);
type Viewers = (Entity, &'static PlayerSession, &'static mut MapViews);

/// System (exclusive: reads chunks and items), once a server tick.
pub(crate) fn tick(
    world: &mut World,
    hands: &mut QueryState<Hands, With<PlayerSession>>,
    viewers: &mut QueryState<Viewers>,
) {
    let tick = now(world);
    frames::refresh(world, tick);
    let mut holders: Vec<Holder> = hands
        .iter(world)
        .flat_map(|(player, main, held, offhand, at)| {
            [main.0.item(usize::from(held.0)), Some(&offhand.0)]
                .into_iter()
                .flatten()
                .filter_map(shown)
                .map(move |map| Holder {
                    player,
                    map,
                    at: at.0,
                })
        })
        .collect();
    holders.retain(|holder| {
        ensure(world, holder.player, holder.map, holder.at)
            && views_of(world, holder.player).is_some_and(|mut views| {
                views.see(holder.map.id, holder.map.players, tick);
                views.views.contains_key(&holder.map.id)
            })
    });
    if !holders.is_empty() {
        let first = tick as usize % holders.len();
        holders.rotate_left(first);
    }
    draw(world, &holders);
    if tick.is_multiple_of(SIGHT_TICKS) {
        look_again(world, viewers);
    }
    if tick.is_multiple_of(MARKER_TICKS) {
        mark(world, viewers, &holders);
    }
    send(world, viewers, tick);
}

/// Draw on the maps in the players' hands until enough blocks were looked at.
fn draw(world: &mut World, holders: &[Holder]) {
    let mut reads = 0;
    for holder in holders {
        if reads >= READS {
            return;
        }
        let id = holder.map.id;
        let Some(mut pen) = world
            .get::<MapViews>(holder.player)
            .and_then(|views| views.views.get(&id))
            .map(|view| view.pen)
        else {
            continue;
        };
        let columns = {
            // An explorer map may still be on its way.
            let (Some(mut terrain), Some(map)) = (
                Terrain::of(world),
                world.get_resource::<Maps>().and_then(|maps| maps.get(id)),
            ) else {
                continue;
            };
            if map.locked || map.dimension != terrain.dimension() {
                continue;
            }
            let at = [holder.at.x, holder.at.z];
            let columns = draw::columns(&mut terrain, map, at, &mut pen);
            reads += terrain.reads;
            columns
        };
        if let Some(view) = world
            .get_mut::<MapViews>(holder.player)
            .as_mut()
            .and_then(|views| views.views.get_mut(&id))
        {
            view.pen = pen;
        }
        if let Some(map) = world.resource_mut::<Maps>().get_mut(id) {
            for (x, colors) in &columns {
                map.draw(*x, colors);
            }
        }
    }
}

/// Forget the maps players no longer see.
fn look_again(world: &mut World, viewers: &mut QueryState<Viewers>) {
    let world_now: &World = world;
    let seen: Vec<(Entity, HashMap<i64, bool>)> = viewers
        .iter(world_now)
        .map(|(player, _, views)| {
            let mut own: HashMap<i64, bool> = HashMap::new();
            for map in carried(world_now, player) {
                *own.entry(map.id).or_default() |= map.players;
            }
            let frames = world_now.get_resource::<FramedMaps>();
            let seen = views.views.keys().filter_map(|id| {
                let framed = frames.and_then(|frames| frames.seen_by(world_now, player, *id));
                let own = own.get(id).copied();
                (framed.is_some() || own.is_some())
                    .then_some((*id, framed == Some(true) || own == Some(true)))
            });
            (player, seen.collect())
        })
        .collect();
    for (player, seen) in seen {
        let Some(mut views) = world.get_mut::<MapViews>(player) else {
            continue;
        };
        views.views.retain(|id, view| match seen.get(id) {
            Some(players) => {
                view.players = *players;
                true
            }
            None => false,
        });
    }
}

/// Work out the marks of the maps someone sees marks on: the players who hold
/// one that shows players, and the frames such a map hangs in.
fn mark(world: &mut World, viewers: &mut QueryState<Viewers>, holders: &[Holder]) {
    let wanted: HashSet<i64> = viewers
        .iter(world)
        .flat_map(|(_, _, views)| views.views.iter())
        .filter(|(_, view)| view.players)
        .map(|(id, _)| *id)
        .collect();
    let (Some(maps), Some(frames), Some(chunks)) = (
        world.get_resource::<Maps>(),
        world.get_resource::<FramedMaps>(),
        world.get_resource::<ChunkManager>(),
    ) else {
        return;
    };
    let mut marks: HashMap<i64, Vec<Marker>> = HashMap::new();
    for id in &wanted {
        if let Some(map) = maps.get(*id)
            && let Some(destination) = &map.destination
        {
            marks.insert(*id, vec![Marker::destination(map, destination)]);
        }
    }
    for holder in holders.iter().filter(|holder| holder.map.players) {
        let id = holder.map.id;
        let Some(map) = maps
            .get(id)
            .filter(|map| map.dimension == chunks.dimension() && wanted.contains(&id))
        else {
            continue;
        };
        let yaw = world.get::<Rotation>(holder.player).map_or(0.0, |r| r.yaw);
        let actor = world.get::<RuntimeEntityId>(holder.player);
        let marker = actor.and_then(|actor| Marker::player(map, actor.0, holder.at, yaw));
        let marks = marks.entry(id).or_default();
        // One mark for a player with the map in both hands.
        if let Some(marker) = marker
            && marks.len() < MAX_MARKERS
            && !marks.contains(&marker)
        {
            marks.push(marker);
        }
    }
    for id in wanted {
        if let Some(map) = maps.get(id) {
            let marks = marks.entry(id).or_default();
            let room = MAX_MARKERS.saturating_sub(marks.len());
            if map.dimension == chunks.dimension() {
                marks.extend(frames.markers(id, map).take(room));
            }
        }
    }
    let marks: HashMap<i64, Arc<[Marker]>> = marks
        .into_iter()
        .map(|(id, marks)| (id, marks.into()))
        .collect();
    world.insert_resource(Markers(marks));
}

/// Send players what is new of the maps they see. A different one comes first
/// each tick, so that nobody waits for the others for long.
fn send(world: &mut World, viewers: &mut QueryState<Viewers>, tick: u64) {
    let mut order: Vec<Entity> = viewers.iter(world).map(|(player, ..)| player).collect();
    if order.is_empty() {
        return;
    }
    let first = tick as usize % order.len();
    order.rotate_left(first);
    world.resource_scope(|world, maps: Mut<Maps>| {
        world.resource_scope(|world, markers: Mut<Markers>| {
            let none: Arc<[Marker]> = Arc::default();
            let mut columns = COLUMNS;
            for player in order {
                let Ok((_, session, mut views)) = viewers.get_mut(world, player) else {
                    continue;
                };
                let most = PLAYER_COLUMNS.min(columns);
                let mut left = most;
                for (id, view) in &mut views.views {
                    let Some(map) = maps.get(*id) else {
                        continue;
                    };
                    let marks = markers.0.get(id).filter(|_| view.players).unwrap_or(&none);
                    view.show(session, (*id, map), marks, &mut left);
                }
                columns -= most - left;
            }
        });
    });
}
