//! Maps: empty ones that start a map, the drawing of the world on the one in a
//! hand, and what players are sent of the maps they see.
//!
//! - [`start`]: an empty map is used and becomes a filled one.
//! - [`tick`]: held maps are drawn on ([`draw`]), players who carry them are marked,
//!   and everyone who has a map in view gets what changed ([`views`], [`watch`]).
//! - [`requested`]: a client that lacks a map it shows asks for it.
//! - [`items`]: the map items and the work of the cartography table.
//! - [`frames`]: the item frames that show maps.
//! - [`explorer`]: maps to a structure.
//! - [`data`], [`record`]: the maps of the world and how they are saved.
//!
//! The server draws every pixel. `MapInfoRequest` carries pixels of the client
//! and `MapCreateLockedCopy` an id it chose; both are ignored, and only a map
//! the player sees is answered. An item can name any id (a creative client makes
//! its own): one without a map stays blank, only the server starts maps.
//!
//! What players can cause has limits: requests and new maps per player
//! ([`views`]), blocks looked at ([`READS`]) and columns of pixels sent
//! ([`COLUMNS`]) for all of them in a tick, and maps read at once ([`data`]).
//!
//! [`Maps`], [`Budget`] and [`NewMaps`] belong to the whole server, the rest to one dimension
//! ([`install`], [`install_dimension`]). A player takes its [`MapViews`] along.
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
mod watch;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{MapCreateLockedCopyPacket, MapInfoRequestPacket};
use unastar_data::structure_names;

pub use data::{Maps, UnsavedMaps, Wanted};
pub(crate) use explorer::{explorer_map, leads_somewhere, unmade, unmade_leads_to};
pub(crate) use views::{MapViews, NewMaps};

use super::inventory::stations::StationRules;
use crate::dimension::ActorRef;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    GameMode, HeldSlot, MainInventory, OffhandSlot, PlayerSession, PlayerUi, PlayerUuid, Position,
    Rotation, RuntimeEntityId,
};
use crate::item::ItemStack;
use crate::world::ecs::{ChunkManager, ChunkViewers, world_to_chunk_coords};
use data::MapData;
use draw::Terrain;
use frames::FramedMaps;
use items::{NewMap, Shown, shown};
use views::Marker;
use watch::{Markers, Watch};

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
/// Ticks between two looks at which maps a player sees. Each tick looks after
/// another part of the players.
const SIGHT_TICKS: u64 = 40;
/// Ticks between two looks for maps nobody wants any more.
const TIDY_TICKS: u64 = 100;

/// What the maps of all dimensions may still cost in this tick.
#[derive(Resource, Debug, Default)]
pub(crate) struct Budget {
    tick: Option<u64>,
    reads: usize,
    columns: usize,
}

impl Budget {
    fn of_tick(&mut self, now: u64) -> &mut Self {
        if self.tick != Some(now) {
            *self = Self {
                tick: Some(now),
                reads: READS,
                columns: COLUMNS,
            };
        }
        self
    }
}

/// Add what maps need to a server, once for all dimensions.
pub(crate) fn install(world: &mut World) {
    world.init_resource::<Maps>();
    world.init_resource::<Budget>();
    world.init_resource::<NewMaps>();
}

/// Add what maps need to the world of one dimension.
pub(crate) fn install_dimension(world: &mut World) {
    world.init_resource::<Watch>();
    world.init_resource::<Markers>();
    world.init_resource::<FramedMaps>();
    world.add_observer(frames::note_loaded);
    world.add_observer(frames::note_changed);
    world.add_observer(watch::note_viewer);
    world.add_observer(watch::forget_viewer);
}

/// The maps to write before any player or chunk of `world` is written.
pub(crate) fn without_record(world: &World) -> UnsavedMaps {
    world
        .get_resource::<Maps>()
        .map(Maps::without_record)
        .unwrap_or_default()
}

/// The item frame at `pos` was given an item or lost it.
pub(crate) fn frame_changed(world: &mut World, pos: IVec3) {
    frames::changed(world, pos);
}

/// Forget which frames show maps, as a server that just started (tests).
#[cfg(test)]
pub(crate) fn forget_frames(world: &mut World) {
    world.insert_resource(FramedMaps::default());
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

// --- new maps -----------------------------------------------------------------

/// Maps `player` may start now, however it does.
pub(crate) fn new_maps_left(world: &World, player: Entity) -> u32 {
    let (Some(account), Some(new)) = (
        world.get::<PlayerUuid>(player),
        world.get_resource::<NewMaps>(),
    ) else {
        return 0;
    };
    new.left(account.0, now(world))
}

/// Start `map` as `id`, against the allowance of `who` if it is a player's doing,
/// in whatever dimension that is. Which map it is since the server started;
/// `None` when the player started too many.
fn begin(world: &mut World, who: Option<ActorRef>, id: i64, map: MapData) -> Option<i32> {
    let tick = now(world);
    if let Some(player) = who {
        let account = player.get(world)?.get::<PlayerUuid>()?.0;
        if !world.get_resource_or_init::<NewMaps>().take(account, tick) {
            return None;
        }
    }
    let index = world.get_resource_or_init::<Maps>().insert(id, map, tick);
    Some(index)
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
/// place or goes to the inventory when some are left (captured in survival; a
/// creative player keeps the empty map, which is ours).
pub(crate) fn start(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    let Some(at) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    let Some(items) = world
        .get_resource::<StationRules>()
        .map(|rules| rules.maps.clone())
    else {
        return;
    };
    let id = world.get_resource_or_init::<Maps>().free_id();
    let map = around(world, at);
    let who = ActorRef::of(world, player);
    let Some(index) = begin(world, Some(who), id, map) else {
        return;
    };
    let filled = items.started(stack, id, index);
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

/// Start the map `player` made at the cartography table. The table asked for its
/// allowance ([`new_maps_left`]) before it took anything.
pub(crate) fn make(world: &mut World, player: Entity, new: NewMap) {
    let made = world.get_resource::<Maps>().and_then(|maps| new.data(maps));
    if let Some((id, map)) = made {
        let who = ActorRef::of(world, player);
        begin(world, Some(who), id, map);
    }
}

/// Start the map a crafter made. `false` when it is made from one that is gone, or when
/// all crafters together started too many lately: nobody is known who did it, and each
/// map is a record that stays.
pub(crate) fn make_in_crafter(world: &mut World, new: NewMap) -> bool {
    /// The account of all crafters in [`NewMaps`]; no player has it.
    const CRAFTERS: uuid::Uuid = uuid::Uuid::max();
    let made = world.get_resource::<Maps>().and_then(|maps| new.data(maps));
    let Some((id, map)) = made else {
        return false;
    };
    let tick = now(world);
    if !world.get_resource_or_init::<NewMaps>().take(CRAFTERS, tick) {
        return false;
    }
    begin(world, None, id, map).is_some()
}

/// `who` started too many maps lately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooMany;

/// Start the map of `stack`, a filled map a command of `who` gives, around `at`.
/// One with the data value of an explorer map leads there; any other item needs
/// nothing.
pub(crate) fn start_given(
    world: &mut World,
    who: Option<ActorRef>,
    stack: &ItemStack,
    at: DVec3,
) -> Result<(), TooMany> {
    if let Some(map) = shown(stack) {
        let mut blank = around(world, at);
        blank.leads_to = structure_names::destination(stack.damage)
            .filter(|name| crate::world::search::makes(world, name))
            .map(str::to_owned);
        begin(world, who, map.id, blank).ok_or(TooMany)?;
    }
    Ok(())
}

// --- who sees what --------------------------------------------------------------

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

/// The maps in the hands of the other players that `player` sees: those in the
/// chunks it has in view.
fn in_others_hands(world: &World, player: Entity) -> impl Iterator<Item = Shown> + '_ {
    let chunks = world.get_resource::<ChunkManager>();
    let hands = world.get_resource::<Watch>().map(|watch| &watch.hands);
    hands
        .into_iter()
        .flatten()
        .filter(move |(holder, _, at)| {
            let (x, z) = world_to_chunk_coords(at.x.floor() as i32, at.z.floor() as i32);
            *holder != player
                && chunks
                    .and_then(|chunks| chunks.get_by_coords(x, z))
                    .and_then(|chunk| world.get::<ChunkViewers>(chunk))
                    .is_some_and(|viewers| viewers.contains(player))
        })
        .map(|(_, map, _)| *map)
}

/// Whether `player` sees map `id`, and whether an item it sees it on shows
/// players.
fn sight(world: &World, player: Entity, id: i64) -> Option<bool> {
    let framed = world
        .get_resource::<FramedMaps>()
        .and_then(|frames| frames.seen_by(world, player, id));
    carried(world, player)
        .chain(in_others_hands(world, player))
        .filter(|map| map.id == id)
        .map(|map| map.players)
        .chain(framed)
        .reduce(|one, other| one || other)
}

/// `player` sees map `id`: it is sent what it lacks from now on.
fn see(world: &mut World, player: Entity, id: i64, players: bool, tick: u64) {
    if views_of(world, player).is_some_and(|mut views| views.see(id, players, tick)) {
        world.get_resource_or_init::<Watch>().begin(player, id);
        if players {
            world.get_resource_or_init::<Markers>().stale.insert(id);
        }
    }
    explorer::seek(world, player, id);
}

/// A client asks for a locked copy of a map under an id of its own. Nothing is made; one
/// that names a map nobody has is thrown out, as BDS 1.26.51 does (`open-rows-map`). Not
/// while that is uncertain: storage is asked for a map that is not in memory, so only
/// naming it again ends the session, and never for a map on an item of the player's.
pub(crate) fn locked_copy_asked(
    world: &mut World,
    player: Entity,
    packet: &MapCreateLockedCopyPacket,
) {
    let (id, tick) = (packet.original_map_id.actor_unique_id, now(world));
    if carried(world, player).any(|map| map.id == id)
        || !views_of(world, player).is_some_and(|mut views| views.may_ask(tick))
    {
        return;
    }
    let mut maps = world.get_resource_or_init::<Maps>();
    maps.want(id, tick);
    if maps.has_none(id) {
        super::client_packets::throw_out(world, player);
    }
}

/// A client asks for a map it has an item of but no pixels. The pixels it
/// claims to know are not looked at.
pub(crate) fn requested(world: &mut World, player: Entity, packet: &MapInfoRequestPacket) {
    let tick = now(world);
    if !views_of(world, player).is_some_and(|mut views| views.may_ask(tick)) {
        return;
    }
    let id = packet.map_unique_id.actor_unique_id;
    let Some(players) = sight(world, player, id) else {
        return;
    };
    if world.get_resource_or_init::<Maps>().want(id, tick) == Wanted::Nothing {
        return;
    }
    see(world, player, id, players, tick);
    if let Some(mut views) = views_of(world, player) {
        views.ask(id, players, tick);
        world.get_resource_or_init::<Watch>().begin(player, id);
    }
}

/// Look again at which maps `player` sees: those in the frames around it, which
/// it may have come back to, and which of the others it still carries or sees in
/// somebody's hand.
fn look(world: &mut World, player: Entity, tick: u64) {
    let framed = world
        .get_resource::<FramedMaps>()
        .map(|frames| frames.in_view(world, player))
        .unwrap_or_default();
    if framed.is_empty() && world.get::<MapViews>(player).is_none() {
        return;
    }
    for (id, players) in &framed {
        see(world, player, *id, *players, tick);
    }
    let mut seen = framed;
    for map in carried(world, player).chain(in_others_hands(world, player)) {
        *seen.entry(map.id).or_default() |= map.players;
    }
    let mut changes = Vec::new();
    if let Some(mut views) = world.get_mut::<MapViews>(player) {
        for (id, view) in &mut views.views {
            let now_seen = seen.get(id).copied();
            let players = now_seen.unwrap_or(view.players);
            if (view.visible, view.players) != (now_seen.is_some(), players) {
                (view.visible, view.players) = (now_seen.is_some(), players);
                changes.push((*id, view.visible));
            }
        }
    }
    let mut watch = world.get_resource_or_init::<Watch>();
    for (id, visible) in changes {
        if visible {
            watch.begin(player, id);
        } else {
            watch.end(player, id);
        }
    }
}

// --- every tick -------------------------------------------------------------------

/// A player with a map in a hand, or among its items.
struct Holder {
    player: Entity,
    map: Shown,
    at: DVec3,
}

type Carrying = (
    Entity,
    &'static MainInventory,
    &'static HeldSlot,
    &'static OffhandSlot,
    &'static Position,
    Option<&'static PlayerUi>,
);
type Viewers = (&'static PlayerSession, &'static mut MapViews);

/// System (exclusive: reads chunks and items), once a server tick.
pub(crate) fn tick(
    world: &mut World,
    players: &mut QueryState<Carrying, With<PlayerSession>>,
    viewers: &mut QueryState<Viewers>,
) {
    let tick = now(world);
    world.get_resource_or_init::<Maps>().arrive(tick);
    frames::refresh(world, tick);
    let looking: Vec<Entity> = players
        .iter(world)
        .enumerate()
        .filter(|(at, _)| (tick + *at as u64).is_multiple_of(SIGHT_TICKS))
        .map(|(_, (player, ..))| player)
        .collect();
    for player in looking {
        look(world, player, tick);
    }
    let holders = holders(world, players, tick);
    draw(world, &holders, tick);
    if tick.is_multiple_of(MARKER_TICKS) {
        let bearers = bearers(world, players);
        mark(world, &bearers, tick);
    }
    send(world, viewers, tick);
    if tick.is_multiple_of(TIDY_TICKS) {
        world.resource_mut::<Maps>().tidy(tick);
    }
}

/// The players with a map in a hand, another one first each tick. Their maps, and
/// those in tables and crafting grids, are kept in memory.
fn holders(
    world: &mut World,
    players: &mut QueryState<Carrying, With<PlayerSession>>,
    tick: u64,
) -> Vec<Holder> {
    let mut on_tables = Vec::new();
    let mut holders = Vec::new();
    for (player, main, held, offhand, at, ui) in players.iter(world) {
        let table = ui.into_iter().flat_map(|ui| ui.0.slots());
        on_tables.extend(table.filter_map(shown).map(|map| map.id));
        let hands = [main.0.item(usize::from(held.0)), Some(&offhand.0)];
        let maps = hands.into_iter().flatten().filter_map(shown);
        holders.extend(maps.map(|map| Holder {
            player,
            map,
            at: at.0,
        }));
    }
    let mut maps = world.resource_mut::<Maps>();
    for id in on_tables {
        maps.want(id, tick);
    }
    holders.retain(|holder: &Holder| maps.want(holder.map.id, tick) != Wanted::Nothing);
    for holder in &holders {
        see(
            world,
            holder.player,
            holder.map.id,
            holder.map.players,
            tick,
        );
    }
    world.resource_mut::<Watch>().hands = holders
        .iter()
        .map(|holder| (holder.player, holder.map, holder.at))
        .collect();
    if !holders.is_empty() {
        let first = tick as usize % holders.len();
        holders.rotate_left(first);
    }
    holders
}

/// Everyone who carries a map that shows players, in a hand or not.
fn bearers(world: &World, players: &mut QueryState<Carrying, With<PlayerSession>>) -> Vec<Holder> {
    let mut bearers = Vec::new();
    for (player, .., at, _) in players.iter(world) {
        let maps = carried(world, player).filter(|map| map.players);
        bearers.extend(maps.map(|map| Holder {
            player,
            map,
            at: at.0,
        }));
    }
    bearers
}

/// Draw on the maps in the players' hands until enough blocks were looked at.
fn draw(world: &mut World, holders: &[Holder], tick: u64) {
    for holder in holders {
        let left = world.resource_mut::<Budget>().of_tick(tick).reads;
        if left == 0 {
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
        let (columns, reads) = {
            // A map may still be on its way from storage.
            let (Some(mut terrain), Some(map)) =
                (Terrain::of(world), world.resource::<Maps>().get(id))
            else {
                continue;
            };
            let fixed = map.locked || map.leads_to.is_some();
            if fixed || map.dimension != terrain.dimension() {
                continue;
            }
            let at = [holder.at.x, holder.at.z];
            let columns = draw::columns(&mut terrain, map, at, &mut pen);
            (columns, terrain.reads)
        };
        world.resource_mut::<Budget>().reads = left.saturating_sub(reads);
        if let Some(mut views) = world.get_mut::<MapViews>(holder.player)
            && let Some(view) = views.views.get_mut(&id)
        {
            view.pen = pen;
        }
        let mut maps = world.resource_mut::<Maps>();
        let Some(map) = maps.get_mut(id) else {
            continue;
        };
        let before = map.revision();
        for (x, colors) in &columns {
            map.draw(*x, colors);
        }
        if map.revision() != before {
            world.resource_mut::<Watch>().changed(id);
        }
    }
}

/// Work out the marks that may differ now: on the maps that show players and are
/// or were carried, those whose frames changed, and those someone just saw.
fn mark(world: &mut World, bearers: &[Holder], tick: u64) {
    let mut on_map: HashMap<i64, Vec<&Holder>> = HashMap::new();
    for bearer in bearers {
        on_map.entry(bearer.map.id).or_default().push(bearer);
    }
    let held: HashSet<i64> = on_map.keys().copied().collect();
    let moved = std::mem::take(&mut world.resource_mut::<FramedMaps>().moved);
    let stale = {
        let mut markers = world.resource_mut::<Markers>();
        let before = std::mem::replace(&mut markers.held, held.clone());
        let mut stale = std::mem::take(&mut markers.stale);
        stale.extend(before.into_iter().chain(held).chain(moved));
        stale
    };
    for id in stale {
        if !world.resource::<Watch>().is_watched(id) {
            world.resource_mut::<Markers>().lists.remove(&id);
            continue;
        }
        let wanted = world.resource_mut::<Maps>().want(id, tick);
        let on_it = on_map.get(&id).map_or(&[][..], Vec::as_slice);
        let Some(marks) = marks(world, on_it, id) else {
            if wanted == Wanted::Later {
                world.resource_mut::<Markers>().stale.insert(id);
            }
            continue;
        };
        let mut markers = world.resource_mut::<Markers>();
        let known = markers.lists.get(&id);
        if known.map_or(!marks.is_empty(), |known| **known != *marks) {
            markers.lists.insert(id, marks.into());
            world.resource_mut::<Watch>().changed(id);
        }
    }
}

/// The marks on map `id`: the players `on_it`, who carry one that shows players, and the
/// frames such a map hangs in. `None` when the map is not in memory.
fn marks(world: &World, on_it: &[&Holder], id: i64) -> Option<Vec<Marker>> {
    let map = world.resource::<Maps>().get(id)?;
    let destination = map.destination.as_ref();
    let mut marks: Vec<Marker> = destination
        .map(|place| Marker::destination(map, place))
        .into_iter()
        .collect();
    if map.dimension != world.get_resource::<ChunkManager>()?.dimension() {
        return Some(marks);
    }
    for holder in on_it.iter().take(MAX_MARKERS - 1) {
        let yaw = world.get::<Rotation>(holder.player).map_or(0.0, |r| r.yaw);
        let actor = world.get::<RuntimeEntityId>(holder.player);
        let marker = actor.and_then(|actor| Marker::player(map, actor.0, holder.at, yaw));
        // One mark for a player with the map more than once.
        marks.extend(marker.filter(|marker| !marks.contains(marker)));
    }
    let room = MAX_MARKERS - marks.len();
    marks.extend(world.resource::<FramedMaps>().markers(id, map).take(room));
    Some(marks)
}

/// Send players what they are owed of the maps they see. A different one comes
/// first each tick, so that nobody waits for the others for long.
fn send(world: &mut World, viewers: &mut QueryState<Viewers>, tick: u64) {
    let mut order: Vec<Entity> = world.resource::<Watch>().due.keys().copied().collect();
    if order.is_empty() {
        return;
    }
    let first = tick as usize % order.len();
    order.rotate_left(first);
    let none: Arc<[Marker]> = Arc::default();
    world.resource_scope(|world, mut watch: Mut<Watch>| {
        world.resource_scope(|world, mut maps: Mut<Maps>| {
            world.resource_scope(|world, markers: Mut<Markers>| {
                for player in order {
                    let most = world.resource_mut::<Budget>().of_tick(tick).columns;
                    let most = most.min(PLAYER_COLUMNS);
                    if most == 0 {
                        return;
                    }
                    let mut left = most;
                    let due = watch.due.get(&player).cloned().unwrap_or_default();
                    for id in due {
                        let Ok((session, mut views)) = viewers.get_mut(world, player) else {
                            watch.end(player, id);
                            continue;
                        };
                        let Some(view) = views.views.get_mut(&id) else {
                            watch.end(player, id);
                            continue;
                        };
                        let wanted = maps.want(id, tick);
                        let Some(map) = maps.get(id) else {
                            if wanted == Wanted::Nothing {
                                watch.settle(player, id);
                            }
                            continue;
                        };
                        let marks = markers
                            .lists
                            .get(&id)
                            .filter(|_| view.players)
                            .unwrap_or(&none);
                        if view.show(session, (id, map), marks, &mut left) {
                            watch.settle(player, id);
                        }
                    }
                    world.resource_mut::<Budget>().columns -= most - left;
                }
            });
        });
    });
}
