//! Going from one dimension to another.
//!
//! [`begin`] is the only way to ask for it. The actor then stays where it is,
//! in its old world, until the place it goes to is in memory. [`run`], between
//! two ticks, moves it in one step ([`player`]): there is no moment in which it
//! is in no world or in two. What its client is told, in BDS's order, and what
//! holds until the client has answered, is in [`exchange`].
//!
//! Everything but players goes through portals ([`send_through`]) or where a
//! command sends it ([`begin`]), by the same wait and the same step ([`actor`]).
//!
//! Everything may still go wrong before that step: the player disconnects,
//! dies or the terrain cannot be read. Then it simply has not left.

mod actor;
pub mod exchange;
mod player;

pub(super) use actor::may_go;

#[cfg(test)]
pub(super) use player::{CARRIED, LEFT_BEHIND};

#[cfg(test)]
mod tests;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacket;

use super::portal::end;
use super::portal::link::{self, Passage};
use super::portal::passers::CameThrough;
use super::{ActorRef, Dimension, home, runs, within, worlds};
use crate::ecs::resources::TickCounter;
use crate::entity::components::Player;
use crate::entity::player_life::anchor_spawn::AnchorSpawn;
use crate::entity::player_life::respawn::PlayerSpawnPoint;
use crate::entity::player_life::{Dead, respawn};
use crate::entity::riding::{Leave, dismount, riders_of};
use crate::world::ecs::{ColumnRequest, request_column, world_to_chunk_coords};

/// How long a destination may take to load before the player stays after all.
const LOADING_TICKS: u64 = 400;

/// How many change dimension in one tick at most; the others wait.
const MOVES_PER_TICK: usize = 64;

/// How many that are no players a tick looks at the destination of; the others
/// wait for those before them.
const ACTORS_ASKED_PER_TICK: usize = 1024;

/// Wants to leave its dimension, and waits for the destination.
#[derive(Component, Debug)]
pub struct Departing {
    to: Dimension,
    arrival: Arrival,
    /// The server tick it was asked for.
    since: u64,
    /// For the player once it has left; it is not told of a journey that did
    /// not happen.
    afterwards: Vec<McpePacket>,
}

/// Where in the other dimension somebody comes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arrival {
    /// With its feet at a place somebody named (`/tp`).
    At { feet: DVec3, yaw: f32, pitch: f32 },
    /// A dead player, at its spawn point or the world's.
    Respawn,
    /// Through a nether portal, out of the one it leads to.
    NetherPortal(Passage),
    /// Through an End portal, onto the platform in the End.
    EndPlatform,
    /// Out of the End by its exit portal, to where a player respawns, alive and
    /// as it is.
    EndExit,
}

/// Why somebody stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("this server does not run that dimension")]
    NotRun,
    #[error("it cannot leave its dimension")]
    Bound,
    #[error("it is changing dimension already")]
    OnTheWay,
    #[error("a dead player only goes where it respawns")]
    Dead,
}

/// `actor`, of the current dimension, wants to go to `to`. It leaves as soon
/// as `arrival` is in memory, at the end of this tick at the earliest.
///
/// One that is no player goes to a place only ([`Arrival::At`]), as a mob,
/// item or orb a command names; its ride ends and its riders get off, as the
/// journey takes it alone.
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
    let Ok(entity) = world.get_entity(actor) else {
        return Err(Refusal::Bound);
    };
    if entity.contains::<Departing>() {
        return Err(Refusal::OnTheWay);
    }
    if !entity.contains::<Player>() {
        if !matches!(arrival, Arrival::At { .. }) || !actor::may_be_sent(world, actor) {
            return Err(Refusal::Bound);
        }
        dismount(world, actor, Leave::Moved);
        for rider in riders_of(world, actor).to_vec() {
            dismount(world, rider, Leave::Unseated);
        }
    }
    let mut actor = world.entity_mut(actor);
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

/// [`begin`] for `actor`, which is no player, stands in a portal and
/// [`may_go`]. Nothing is built for it: a portal that is gone when it is its
/// turn keeps it here.
pub(super) fn send_through(world: &mut World, actor: Entity, to: Dimension, arrival: Arrival) {
    let since = world.resource::<TickCounter>().current;
    world.entity_mut(actor).insert(Departing {
        to,
        arrival,
        since,
        afterwards: Vec::new(),
    });
}

/// Sends `packet` to a departing `player` after it left, as BDS sends the
/// message of the `/tp` that moved it.
pub fn send_afterwards(world: &mut World, player: Entity, packet: McpePacket) {
    if let Some(mut departing) = world.get_mut::<Departing>(player) {
        departing.afterwards.push(packet);
    }
}

/// The dimension `player` comes back in when it died: that of the respawn
/// anchor that set its point (BDS 1.26.51,
/// `docs/research/dimensions-bds-1.26.51.md`, Q9), else the Overworld or the
/// one dimension the server runs.
pub fn respawn_dimension(world: &World, player: Entity) -> Dimension {
    AnchorSpawn::of(world, player)
        .map(|spawn| spawn.dimension)
        .filter(|dimension| runs(world, *dimension))
        .unwrap_or_else(|| home(world))
}

/// Moves everybody whose destination is ready. Between two ticks, after the
/// plugins had the tick's events: those still name the actor in its old world.
///
/// However many wait, it enters each destination once a tick to ask for their
/// columns, and nothing when nobody does. A player who goes costs two more
/// switches; the others go together. Players go first, so that no farm of
/// items holds them up.
pub fn run(world: &mut World) {
    let mut waiting = waiting(world);
    waiting.sort_by_key(|one| {
        let (dimension, actor) = (one.actor.dimension(), one.actor.entity());
        (!one.player, one.since, dimension, actor)
    });
    let players = waiting.iter().take_while(|one| one.player).count();
    waiting.truncate(players + ACTORS_ASKED_PER_TICK);
    for one in &mut waiting {
        one.blocks = blocks_to_wait_for(world, one);
    }
    for to in Dimension::ALL {
        if !waiting.iter().any(|one| one.to == to) {
            continue;
        }
        within(world, to, |world| {
            for one in waiting.iter_mut().filter(|one| one.to == to) {
                one.columns = one
                    .blocks
                    .iter()
                    .map(|block| request_column(world, world_to_chunk_coords(block.x, block.z)))
                    .fold(ColumnRequest::Loaded, Ord::max);
                if one.columns == ColumnRequest::Loaded
                    && let Arrival::NetherPortal(passage) = &one.arrival
                    && !link::ready(world, passage)
                {
                    one.columns = ColumnRequest::Loading;
                }
            }
        });
    }
    let (mut moves, mut built) = (0, false);
    let mut going = Vec::new();
    for one in waiting {
        match one.verdict() {
            Verdict::Wait => {}
            Verdict::Stay => {
                if let Some(mut actor) = one.actor.get_mut(world) {
                    actor.remove::<Departing>();
                    if !one.player && !matches!(one.arrival, Arrival::At { .. }) {
                        // It asks again, but not in every tick.
                        actor.insert(CameThrough {
                            inside: false,
                            ..CameThrough::NOW
                        });
                    }
                }
            }
            Verdict::Go if moves == MOVES_PER_TICK => {}
            Verdict::Go if !one.player => {
                let builds = matches!(&one.arrival, Arrival::NetherPortal(passage)
                    if link::builds(world, one.to, passage));
                if !builds {
                    moves += 1;
                    going.push(actor::Going {
                        actor: one.actor,
                        to: one.to,
                        arrival: one.arrival,
                    });
                } else if let Some(mut actor) = one.actor.get_mut(world) {
                    actor.remove::<Departing>();
                }
            }
            Verdict::Go => {
                // To find room for a portal reads some 200,000 blocks.
                if let Arrival::NetherPortal(passage) = &one.arrival
                    && link::builds(world, one.to, passage)
                    && std::mem::replace(&mut built, true)
                {
                    continue;
                }
                moves += 1;
                let (from, player) = (one.actor.dimension(), one.actor.entity());
                player::cross(world, from, player, one.to, one.arrival);
            }
        }
    }
    actor::cross(world, &going);
}

/// One that waits for its destination.
struct Waiting {
    actor: ActorRef,
    player: bool,
    to: Dimension,
    arrival: Arrival,
    since: u64,
    /// It has waited long enough.
    late: bool,
    /// The death ended it; the respawn is another journey.
    died: bool,
    /// What has to be in memory there.
    blocks: Vec<IVec3>,
    /// The worst answer about them.
    columns: ColumnRequest,
}

/// What a tick does for one that waits.
enum Verdict {
    Wait,
    Go,
    Stay,
}

impl Waiting {
    fn verdict(&self) -> Verdict {
        match (self.columns, self.arrival) {
            _ if self.died => Verdict::Stay,
            (ColumnRequest::Loaded, _) => Verdict::Go,
            (ColumnRequest::Loading, _) if !self.late => Verdict::Wait,
            // It cannot stay dead: the respawn copes with what is missing.
            (_, Arrival::Respawn) => Verdict::Go,
            // Nor can a player stay in the End for good.
            (_, Arrival::EndExit) if self.player => Verdict::Go,
            (_, arrival) => {
                let (to, player) = (self.to, self.player);
                tracing::warn!(%to, ?arrival, player, "A destination did not load; who waits stays");
                Verdict::Stay
            }
        }
    }
}

/// What has to be in memory where `one` goes.
fn blocks_to_wait_for(world: &World, one: &Waiting) -> Vec<IVec3> {
    match one.arrival {
        Arrival::At { feet, .. } => vec![feet.floor().as_ivec3()],
        Arrival::Respawn => one
            .actor
            .get(world)
            .and_then(|player| player.get::<PlayerSpawnPoint>())
            .map_or_else(Vec::new, respawn::point_blocks),
        Arrival::NetherPortal(passage) => link::columns(world, one.to, &passage),
        Arrival::EndPlatform => end::platform_blocks(),
        Arrival::EndExit => {
            let player = one.actor.get(world);
            let point = player.and_then(|player| player.get::<PlayerSpawnPoint>().copied());
            let anchor = player.and_then(|player| player.get::<AnchorSpawn>().copied());
            end::home_blocks(world, end::home_point(point, anchor).as_ref())
        }
    }
}

/// Everybody who waits, in every dimension. What they wait for is asked later
/// ([`blocks_to_wait_for`]).
fn waiting(world: &World) -> Vec<Waiting> {
    let now = world.resource::<TickCounter>().current;
    let mut all = Vec::new();
    for here in worlds(world) {
        // Nobody ever left a world that does not know the component. The
        // others are looked up: a query for one that a world does not know
        // yet finds nobody at all.
        let Some(mut departing) = here.try_query::<(Entity, &Departing)>() else {
            continue;
        };
        for (actor, departing) in departing.iter(here) {
            let respawns = departing.arrival == Arrival::Respawn;
            all.push(Waiting {
                actor: ActorRef::of(here, actor),
                player: here.get::<Player>(actor).is_some(),
                to: departing.to,
                arrival: departing.arrival,
                since: departing.since,
                late: now.saturating_sub(departing.since) >= LOADING_TICKS,
                died: here.get::<Dead>(actor).is_some() && !respawns,
                blocks: Vec::new(),
                columns: ColumnRequest::Failed,
            });
        }
    }
    all
}
