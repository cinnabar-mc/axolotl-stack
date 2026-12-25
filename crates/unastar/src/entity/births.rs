//! When clients hear that an actor came or went.
//!
//! BDS 1.26.51 announces actors at the start of a tick, before any of them
//! moves. An actor made in tick T, by a player's click, a command, a mob, a
//! block or another actor's end, therefore has no tick of its own in T: its
//! `AddActor` goes out in T + 1 as it was made, and its first move follows in
//! the same batch. One that went in T is taken from the clients in T + 1. What
//! happened stays in T: the changed block, the particles of a hit. (A player's
//! click at input 45 of `item_use/testdata/bds-throwables.jsonl` gives the
//! snowball's `AddActor` at 46; the drop of a block follows its `UpdateBlock`
//! by a tick, a bottle's orbs its splash, a creeper's removal its explosion.)
//!
//! [`Newborn`] marks an actor from when it is made until the start of the next
//! tick, and the systems that move or age actors leave those alone. Made
//! between two ticks, an actor is announced and has its first tick in the next.
//!
//! A falling block is the exception: it was a block of the tick, and falls in
//! that tick already (its recorded `AddActor` is 0.04 below the block and at
//! 0.0392 a tick, `falling/testdata/bds-falling-block.json`). It is announced a
//! tick late as all others are.
//!
//! A world without [`Departures`] (tests of single systems) runs no ticks and
//! tells both at once.

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use jolyne::valentine::McpePacket;

use super::components::{Player, PlayerSession};
use super::definition::DefinitionState;
use super::evocation_fang::EvocationFang;
use super::projectile::ProjectileFlight;
use super::projectile::cloud::AreaEffectCloud;
use crate::ecs::resources::TickCounter;
use crate::server::broadcast::build_remove_actor_packet;

/// An actor no client was told of yet and that has not had a tick.
#[derive(Component, Debug, Clone, Copy)]
#[component(storage = "SparseSet")]
pub struct Newborn {
    /// The tick it was made in, or the next one when none ran.
    since: u64,
}

/// The actors gone since the start of this tick, with the players that still
/// have them.
#[derive(Resource, Debug, Default)]
pub struct Departures(Vec<(i64, Vec<Entity>)>);

/// Hook of `ActorViewers`: an actor came. Players are shown by
/// `server::player_view`.
pub(in crate::entity) fn came(mut world: DeferredWorld<'_>, context: HookContext) {
    if !world.contains_resource::<Departures>() || world.get::<Player>(context.entity).is_some() {
        return;
    }
    let since = world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current);
    world
        .commands()
        .entity(context.entity)
        .try_insert(Newborn { since });
}

/// Hook of `ActorViewers`: the actor `unique_id` went, which `viewers` have.
pub(in crate::entity) fn went(world: &mut DeferredWorld<'_>, unique_id: i64, viewers: Vec<Entity>) {
    if viewers.is_empty() {
        return;
    }
    if let Some(mut departures) = world.get_resource_mut::<Departures>() {
        departures.0.push((unique_id, viewers));
        return;
    }
    for viewer in viewers {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.send(McpePacket::from(build_remove_actor_packet(unique_id)));
        }
    }
}

/// The actor `unique_id` is already gone; `viewers` hear of it in the next tick.
pub(crate) fn depart(world: &mut World, unique_id: i64, viewers: Vec<Entity>) {
    if !viewers.is_empty() {
        world
            .get_resource_or_init::<Departures>()
            .0
            .push((unique_id, viewers));
    }
}

/// System (first in the tick, after the newborn were announced): take the
/// actors gone in the last tick from the clients.
pub fn tell_departures(mut departures: ResMut<Departures>, sessions: Query<&PlayerSession>) {
    if departures.0.is_empty() {
        return;
    }
    for (unique_id, viewers) in departures.0.drain(..) {
        let packet = McpePacket::from(build_remove_actor_packet(unique_id));
        for viewer in viewers {
            if let Ok(session) = sessions.get(viewer) {
                let _ = session.send(packet.clone());
            }
        }
    }
}

/// System (after [`tell_departures`]): the newborn have their first tick now,
/// and what counts an actor's own ticks counts from here.
#[allow(clippy::type_complexity)]
pub fn begin_lives(
    mut commands: Commands,
    tick: Res<TickCounter>,
    mut newborn: Query<(
        Entity,
        &Newborn,
        Option<&mut ProjectileFlight>,
        Option<&mut EvocationFang>,
        Option<&mut DefinitionState>,
        // Counts from the tick it was made in.
        Has<AreaEffectCloud>,
    )>,
) {
    for (actor, newborn, flight, fang, definition, cloud) in &mut newborn {
        // Its AI has not run since it was made: it still has to build its goals.
        if let Some(mut definition) = definition {
            definition.set_changed();
        }
        let waited = tick.current.saturating_sub(newborn.since);
        if waited > 0 {
            if let Some(mut flight) = flight.filter(|_| !cloud) {
                flight.launched_tick += waited;
            }
            if let Some(mut fang) = fang {
                fang.spawned_tick += waited;
            }
        }
        commands.entity(actor).remove::<Newborn>();
    }
}

/// What the schedule does first in a tick, for tests of single systems.
#[cfg(test)]
pub fn begin_tick(world: &mut World) {
    use bevy_ecs::system::RunSystemOnce;
    world
        .run_system_once(crate::server::broadcast::announce_actors)
        .unwrap();
    world.run_system_once(tell_departures).unwrap();
    world.run_system_once(begin_lives).unwrap();
}
