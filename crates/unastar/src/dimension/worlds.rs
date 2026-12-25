//! The worlds of a server, and going from one to another.

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use jolyne::valentine::McpePacket;

use super::{Dimension, scope};
use crate::command::exec::TickingAreas;
use crate::command::exec::structure::Builds;
use crate::entity::components::{Player, PlayerSession};
use crate::world::ecs::spawn_land::lands;
use crate::world::ecs::{ChunkManager, ColumnLoads};
use crate::world::search::Searches;

/// The world of the server that is the current one between ticks, and the
/// only one that runs what happens once per server tick (the clock, the
/// weather cycle, the console).
#[derive(Resource, Debug)]
pub struct Home;

/// The worlds that are not the current one, kept in the current one.
///
/// They hold no server-wide state, so nothing but this module gets hold of
/// one mutably: [`within`] makes it the current one first.
#[derive(Resource)]
pub struct ParkedWorlds {
    /// The dimensions this server runs, the home first.
    runs: Vec<Dimension>,
    worlds: Vec<World>,
    /// Builds a dimension's world, given the current one.
    build: fn(&World, Dimension) -> World,
}

impl ParkedWorlds {
    /// Nothing built yet, for a server that runs `runs`, the home first.
    /// `build` makes the others when they are first entered.
    pub fn new(runs: Vec<Dimension>, build: fn(&World, Dimension) -> World) -> Self {
        Self {
            runs,
            worlds: Vec::new(),
            build,
        }
    }
}

/// The connections of every player, in every dimension: [`broadcast`] for
/// systems.
#[derive(SystemParam)]
pub struct Everyone<'w, 's> {
    here: Query<'w, 's, &'static PlayerSession>,
    parked: Option<Res<'w, ParkedWorlds>>,
}

impl Everyone<'_, '_> {
    pub fn send(&self, packet: &McpePacket) {
        for session in &self.here {
            let _ = session.send(packet.clone());
        }
        for world in self.parked.iter().flat_map(|parked| &parked.worlds) {
            send_all(world, packet);
        }
    }
}

/// System condition: the world is the server's home (see [`Home`]).
pub fn at_home(home: Option<Res<Home>>) -> bool {
    home.is_some()
}

/// Whether `world` is its server's home. A world of its own (a tool's or a
/// unit test's) is.
pub fn is_home(world: &World) -> bool {
    world.contains_resource::<Home>() || !world.contains_resource::<ParkedWorlds>()
}

/// The server's home dimension.
pub fn home(world: &World) -> Dimension {
    world
        .get_resource::<ParkedWorlds>()
        .and_then(|parked| parked.runs.first().copied())
        .unwrap_or_else(|| Dimension::of(world))
}

/// Whether the server runs `dimension`.
pub fn runs(world: &World, dimension: Dimension) -> bool {
    world.get_resource::<ParkedWorlds>().map_or_else(
        || Dimension::of(world) == dimension,
        |parked| parked.runs.contains(&dimension),
    )
}

/// Every world there is: the current one, then the others.
///
/// For reading components. The others hold no server-wide resource.
pub fn worlds(world: &World) -> impl Iterator<Item = &World> {
    let parked = world.get_resource::<ParkedWorlds>();
    std::iter::once(world).chain(parked.into_iter().flat_map(|parked| &parked.worlds))
}

/// Runs `f` on every world there is, the current one first, without making
/// the others current: `f` finds no server-wide resource in them.
pub fn each_world(world: &mut World, mut f: impl FnMut(&mut World)) {
    f(world);
    if let Some(mut parked) = world.get_resource_mut::<ParkedWorlds>() {
        for world in &mut parked.worlds {
            f(world);
        }
    }
}

/// The world of `dimension` where it lies, if there is one by now. As with
/// [`each_world`], it does not become the current one.
pub(super) fn world_mut(world: &mut World, dimension: Dimension) -> Option<&mut World> {
    if Dimension::of(world) == dimension {
        return Some(world);
    }
    let parked = world.get_resource_mut::<ParkedWorlds>()?.into_inner();
    let mut worlds = parked.worlds.iter_mut();
    worlds.find(|world| Dimension::of(world) == dimension)
}

/// The dimensions there is a world for by now, the current one first.
pub fn opened(world: &World) -> Vec<Dimension> {
    worlds(world).map(Dimension::of).collect()
}

/// Sends `packet` to every player of the server, in every dimension.
pub fn broadcast(world: &World, packet: &McpePacket) {
    for world in worlds(world) {
        send_all(world, packet);
    }
}

fn send_all(world: &World, packet: &McpePacket) {
    // No player was ever in a world that does not know the component.
    let Some(mut sessions) = world.try_query::<&PlayerSession>() else {
        return;
    };
    for session in sessions.iter(world) {
        let _ = session.send(packet.clone());
    }
}

/// The dimensions that have something to simulate, in tick order: the home
/// always and first, another one while it holds a player or a chunk, loads or
/// writes one, searches for a place, or has a ticking area or a player's spawn point (BDS 1.26.51 runs those without a player,
/// `docs/research/dimensions-bds-1.26.51.md`, Q19).
pub fn awake(world: &World) -> Vec<Dimension> {
    let here = [Dimension::of(world)];
    let runs = world
        .get_resource::<ParkedWorlds>()
        .map_or(here.as_slice(), |parked| parked.runs.as_slice());
    let stirring: Vec<Dimension> = worlds(world)
        .filter(|world| stirs(world))
        .map(Dimension::of)
        .collect();
    let areas = world.get_resource::<TickingAreas>();
    let lands: Vec<Dimension> = lands(world).map(|land| land.dimension()).collect();
    let kept = |dimension: Dimension| {
        lands.contains(&dimension)
            || areas.is_some_and(|areas| areas.kept_chunks(dimension.wire()).next().is_some())
    };
    let home = runs[0];
    runs.iter()
        .copied()
        .filter(|&dimension| dimension == home || stirring.contains(&dimension) || kept(dimension))
        .collect()
}

/// Whether anything in `world` changes by itself.
fn stirs(world: &World) -> bool {
    world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| !chunks.is_empty())
        || world
            .get_resource::<ColumnLoads>()
            .is_some_and(|loads| !loads.is_idle())
        || world
            .get_resource::<Searches>()
            .is_some_and(|searches| !searches.is_idle())
        || world
            .get_resource::<Builds>()
            .is_some_and(|builds| !builds.is_idle())
        || is_placing(world)
        || world
            .try_query_filtered::<(), With<Player>>()
            .is_some_and(|mut players| players.iter(world).next().is_some())
}

/// Whether a structure of `/place` waits for its chunks in `world`.
#[cfg(feature = "bedrock-worldgen")]
fn is_placing(world: &World) -> bool {
    world
        .get_resource::<crate::server::game::placing::Placings>()
        .is_some_and(|placings| !placings.is_idle())
}

#[cfg(not(feature = "bedrock-worldgen"))]
fn is_placing(_: &World) -> bool {
    false
}

/// Runs `f` in `dimension`'s world, with the server-wide state there;
/// `None` when the server does not run that dimension. The dimension's world
/// is built when it is entered for the first time.
///
/// It nests, and is no more than a call of `f` when the world is that
/// dimension already.
///
/// # What to know when you call it
///
/// - It moves every server-wide resource there and back. Never call it per
///   packet, actor or block: group them by dimension first.
/// - `f` gets another world: an `Entity` or a `QueryState` from outside does
///   not belong in it (bevy panics on the query). Hand it an
///   [`ActorRef`](super::ActorRef).
/// - Do not call it while a server-wide resource is taken out of its world
///   (`World::resource_scope`): `f` would not find it.
/// - **Change detection.** A resource that was moved looks added and changed
///   to every reader afterwards, in both worlds. The ticks are not taken
///   along, because they are counters of one world and say nothing in
///   another. So a system may use `is_changed` of a server-wide resource to
///   skip work it would do again with the same outcome, but never to learn
///   that something happened. Components stay in their world and are not
///   affected.
/// - The panic of `f` leaves the worlds swapped. A server does not go on after
///   a panic in its tick.
pub fn within<R>(
    world: &mut World,
    dimension: Dimension,
    f: impl FnOnce(&mut World) -> R,
) -> Option<R> {
    let back = enter(world, dimension)?;
    let result = f(world);
    let returned = enter(world, back);
    debug_assert_eq!(returned, Some(dimension), "`f` left the dimension");
    Some(result)
}

/// Makes `dimension` the current world, in place: `world` is that dimension
/// afterwards. Returns the dimension it was, to go back to; `None`, and
/// nothing happens, when the server does not run `dimension`.
///
/// For [`within`], and for code that cannot use a closure over the world.
/// Whoever calls it goes back before it returns.
pub(crate) fn enter(world: &mut World, dimension: Dimension) -> Option<Dimension> {
    let left = Dimension::of(world);
    if left == dimension {
        return Some(left);
    }
    if !runs(world, dimension) {
        return None;
    }
    // Commands that hooks and observers queued belong to the world they ran in.
    world.flush();
    let mut parked = world.remove_resource::<ParkedWorlds>()?;
    let built = parked
        .worlds
        .iter()
        .position(|world| Dimension::of(world) == dimension);
    let mut other = match built {
        Some(index) => parked.worlds.swap_remove(index),
        None => (parked.build)(world, dimension),
    };
    scope::carry(world, &mut other);
    std::mem::swap(world, &mut other);
    parked.worlds.push(other);
    world.insert_resource(parked);
    Some(left)
}
