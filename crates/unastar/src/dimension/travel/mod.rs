//! Going from one dimension to another.
//!
//! [`begin`] is the only way to ask for it. The actor then stays where it is,
//! in its old world, until the place it goes to is in memory. [`run`], between
//! two ticks, moves it in one step ([`player`]): there is no moment in which it
//! is in no world or in two. What its client is told, in BDS's order, and what
//! holds until the client has answered, is in [`exchange`].
//!
//! Everything may still go wrong before that step: the player disconnects,
//! dies or the terrain cannot be read. Then it simply has not left.

pub mod exchange;
mod player;

#[cfg(test)]
mod tests;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacket;

use super::{Dimension, awake, home, runs, within};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{Player, PlayerSession};
use crate::entity::player_life::respawn::PlayerSpawnPoint;
use crate::entity::player_life::{Dead, respawn};
use crate::world::ecs::{ColumnRequest, request_column, world_to_chunk_coords};
use exchange::Arriving;

/// How long a destination may take to load before the player stays after all.
const LOADING_TICKS: u64 = 400;

/// How many change dimension in one tick at most; the others wait.
const MOVES_PER_TICK: usize = 64;

/// Wants to leave its dimension, and waits for the destination.
#[derive(Component, Debug)]
pub struct Departing {
    to: Dimension,
    arrival: Arrival,
    /// The server tick it was asked for.
    since: u64,
    /// For the player once it has left, or when it stays after all.
    afterwards: Vec<McpePacket>,
}

/// Where in the other dimension somebody comes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arrival {
    /// With its feet at a place somebody named (`/tp`).
    At { feet: DVec3, yaw: f32, pitch: f32 },
    /// A dead player, at its spawn point or the world's.
    Respawn,
}

/// Why somebody stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("this server does not run that dimension")]
    NotRun,
    #[error("only players change dimension yet")]
    NotAPlayer,
    #[error("the player is changing dimension already")]
    OnTheWay,
    #[error("a dead player only goes where it respawns")]
    Dead,
}

/// `actor`, of the current dimension, wants to go to `to`. It leaves as soon
/// as `arrival` is in memory, at the end of this tick at the earliest.
pub fn begin(
    world: &mut World,
    actor: Entity,
    to: Dimension,
    arrival: Arrival,
) -> Result<(), Refusal> {
    if !runs(world, to) {
        return Err(Refusal::NotRun);
    }
    let since = world.resource::<TickCounter>().current;
    let Ok(mut actor) = world.get_entity_mut(actor) else {
        return Err(Refusal::NotAPlayer);
    };
    if !actor.contains::<Player>() {
        return Err(Refusal::NotAPlayer);
    }
    if actor.contains::<Departing>() || actor.contains::<Arriving>() {
        return Err(Refusal::OnTheWay);
    }
    if actor.contains::<Dead>() != (arrival == Arrival::Respawn) {
        return Err(Refusal::Dead);
    }
    actor.insert(Departing {
        to,
        arrival,
        since,
        afterwards: Vec::new(),
    });
    Ok(())
}

/// Sends `packet` to a departing `player` after it left, as BDS sends the
/// message of the `/tp` that moved it.
pub fn send_afterwards(world: &mut World, player: Entity, packet: McpePacket) {
    if let Some(mut departing) = world.get_mut::<Departing>(player) {
        departing.afterwards.push(packet);
    }
}

/// The dimension dead players come back in: the Overworld, or the one the
/// server runs.
pub fn respawn_dimension(world: &World) -> Dimension {
    home(world)
}

/// Moves everybody whose destination is ready. Between two ticks, after the
/// plugins had the tick's events: those still name the actor in its old world.
pub fn run(world: &mut World) {
    let mut moves = 0;
    for from in awake(world) {
        let departing = within(world, from, |world| {
            let mut departing = world.query::<(Entity, &Departing)>();
            let mut all: Vec<_> = departing
                .iter(world)
                .map(|(player, departing)| (departing.since, player))
                .collect();
            all.sort_unstable();
            all
        });
        for (_, player) in departing.unwrap_or_default() {
            if moves == MOVES_PER_TICK {
                return;
            }
            moves += usize::from(step(world, from, player));
        }
    }
}

/// What a tick does for one that waits.
enum Verdict {
    Wait,
    Go,
    Stay,
}

/// One tick of the departing `player` in `from`; whether it left.
fn step(world: &mut World, from: Dimension, player: Entity) -> bool {
    let plan = within(world, from, |world| {
        let departing = world.get::<Departing>(player)?;
        let now = world.resource::<TickCounter>().current;
        Some((
            departing.to,
            departing.arrival,
            now.saturating_sub(departing.since) >= LOADING_TICKS,
            // The death ended it; the respawn is another journey.
            world.get::<Dead>(player).is_some() && departing.arrival != Arrival::Respawn,
            world.get::<PlayerSpawnPoint>(player).copied(),
        ))
    });
    let Some((to, arrival, late, died, point)) = plan.flatten() else {
        return false;
    };
    let blocks = match arrival {
        Arrival::At { feet, .. } => vec![feet.floor().as_ivec3()],
        Arrival::Respawn => point.map_or_else(Vec::new, |point| respawn::point_blocks(&point)),
    };
    let verdict = match (request(world, to, &blocks), arrival) {
        _ if died => Verdict::Stay,
        (ColumnRequest::Loaded, _) => Verdict::Go,
        (ColumnRequest::Loading, _) if !late => Verdict::Wait,
        // It cannot stay dead: the respawn copes with what is missing.
        (_, Arrival::Respawn) => Verdict::Go,
        (_, Arrival::At { feet, .. }) => {
            tracing::warn!(%to, ?feet, "The destination of a player did not load; it stays");
            Verdict::Stay
        }
    };
    match verdict {
        Verdict::Wait => false,
        Verdict::Stay => {
            within(world, from, |world| stay(world, player));
            false
        }
        Verdict::Go => {
            player::cross(world, from, player, to, arrival);
            true
        }
    }
}

/// Asks for the columns of `blocks` in `dimension`; the worst answer.
fn request(world: &mut World, dimension: Dimension, blocks: &[IVec3]) -> ColumnRequest {
    let worst = within(world, dimension, |world| {
        blocks
            .iter()
            .map(|block| request_column(world, world_to_chunk_coords(block.x, block.z)))
            .fold(ColumnRequest::Loaded, Ord::max)
    });
    worst.unwrap_or(ColumnRequest::Failed)
}

/// `player` does not go after all.
fn stay(world: &mut World, player: Entity) {
    let Some(departing) = world.entity_mut(player).take::<Departing>() else {
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(player) {
        for packet in departing.afterwards {
            let _ = session.send(packet);
        }
    }
}
