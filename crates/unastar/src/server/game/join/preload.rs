//! Tells a player that joins while ticking areas with `preload` still load.
//!
//! BDS 1.26.51 sends `TickingAreasLoadStatus` twice to a player that joins just
//! after the server started: waiting with its first view, and done when the
//! areas are loaded (three joins recorded, one in `testdata/bds-rejoin.json`).
//! A player that joins once they are loaded is told nothing.

use bevy_ecs::prelude::{Component, Entity, Query, Res, World};
use jolyne::valentine::{McpePacket, TickingAreasLoadStatusPacket};

use crate::command::exec::TickingAreas;
use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerSession;
use crate::world::ecs::{ChunkData, ChunkManager};

/// The longest a client is left waiting, in ticks (ours; BDS was done within
/// a tick): a chunk that never loads keeps nobody.
const LONGEST_WAIT: u64 = 200;

/// A player that was told to wait for the areas, since this tick.
#[derive(Component, Debug)]
pub(crate) struct WaitsForAreas(u64);

fn status(waiting_for_preload: bool) -> McpePacket {
    TickingAreasLoadStatusPacket {
        waiting_for_preload,
    }
    .into()
}

/// Whether a chunk of an area with `preload` is not loaded.
fn still_loading(
    areas: &TickingAreas,
    chunks: &ChunkManager,
    is_loaded: impl Fn(Entity) -> bool,
) -> bool {
    areas
        .preloaded_chunks(chunks.dimension())
        .any(|(x, z)| !chunks.get_by_coords(x, z).is_some_and(&is_loaded))
}

/// `player` joins: it is told when areas still load.
pub(crate) fn joined(world: &mut World, player: Entity) {
    let waits = world
        .get_resource::<TickingAreas>()
        .zip(world.get_resource::<ChunkManager>())
        .is_some_and(|(areas, chunks)| {
            still_loading(areas, chunks, |chunk| {
                world.get::<ChunkData>(chunk).is_some()
            })
        });
    if !waits
        || !world
            .get::<PlayerSession>(player)
            .is_some_and(|session| session.send(status(true)))
    {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    world.entity_mut(player).insert(WaitsForAreas(now));
}

/// System: tells the players that wait when the areas are loaded.
pub(crate) fn end_waits(
    mut commands: bevy_ecs::prelude::Commands,
    waiting: Query<(Entity, &PlayerSession, &WaitsForAreas)>,
    areas: Option<Res<TickingAreas>>,
    chunks: Res<ChunkManager>,
    loaded: Query<(), bevy_ecs::prelude::With<ChunkData>>,
    tick: Res<TickCounter>,
) {
    if waiting.is_empty() {
        return;
    }
    let loading =
        areas.is_some_and(|areas| still_loading(&areas, &chunks, |chunk| loaded.contains(chunk)));
    for (player, session, since) in &waiting {
        let over = !loading || tick.current.saturating_sub(since.0) > LONGEST_WAIT;
        if over && session.send(status(false)) {
            commands.entity(player).remove::<WaitsForAreas>();
        }
    }
}
