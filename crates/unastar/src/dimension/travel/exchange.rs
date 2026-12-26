//! What a client is told when its player changes dimension, and what it has to
//! answer.
//!
//! As BDS 1.26.51 does it (`testdata/bds-travel.jsonl`, three clients, from the
//! Overworld to the Nether, the End and back;
//! `docs/research/dimensions-bds-1.26.51.md`, Q1):
//!
//! | Tick | To the player |
//! |---|---|
//! | T | `RemoveActor` for each actor it saw, `ChangeDimension` with its feet, the count of sleepers (to everybody), the message of the command |
//! | T+1 | the view it had, at the **old** place, the actors at the new one, `PlayerAction` `ChangeDimensionAck` |
//! | T+2 | the view at the new place, and the terrain |
//!
//! When the old and the new place are in the same column, the terrain starts
//! in T+1. Those who saw the player get its `RemoveActor` in T+1. Nothing the
//! client knows already is repeated.
//!
//! None of this waits for the client. It says that it is there with
//! `ChangeDimensionAck`, and names its loading screen when it starts and ends
//! (`ServerboundLoadingScreen`). Until the acknowledgement it is [`Arriving`]
//! (`testdata/bds-travel-answers.jsonl`, Q3):
//!
//! - its inputs do not count: the player stands where it arrived;
//! - nothing hurts it before the end of the loading screen or the
//!   acknowledgement, whichever comes first;
//! - it is sent its view again every tick.
//!
//! A player that leaves the End alive respawns to its client: `Respawn` before
//! `ChangeDimension`, which says so, the acknowledgement in the same tick, and a
//! tick later `Respawn` twice, its health and its place
//! (`testdata/bds-end-exit.jsonl`, Q20).
//!
//! There is no limit to that, as BDS has none: a client that never answers
//! stays where it is and can do nothing. That what else it does to blocks,
//! actors and to be seen is dropped like its inputs is ours ([`drops`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, ActorUniqueId, BlockPos, DimensionType, EnumsPlayerActionType,
    EnumsPlayerPositionModeComponentPositionMode, EnumsPlayerRespawnState,
    EnumsServerboundLoadingScreenPacketType, Vec2, Vec3,
};
use jolyne::valentine::{
    ChangeDimensionPacket, McpePacket, McpePacketName, MovePlayerPacket,
    NetworkChunkPublisherUpdatePacket, PlayerActionPacket, RemoveActorPacket,
    ServerboundLoadingScreenPacket, SetHealthPacket,
};

use crate::dimension::Dimension;
use crate::entity::components::{
    ActorViewers, Health, PlayerSession, Position, Rotation, RuntimeEntityId, RuntimeId,
};
use crate::entity::player_life::respawn;
use crate::world::ecs::{ChunkLoader, LastPublisherState};

/// Numbers the loading screens of the server, over all players, from 0.
#[derive(Resource, Debug, Default)]
pub struct LoadingScreens(u32);

impl LoadingScreens {
    fn next(&mut self) -> u32 {
        let id = self.0;
        self.0 = self.0.wrapping_add(1);
        id
    }
}

/// The player changed dimension and its client has not acknowledged it.
#[derive(Component, Debug)]
pub struct Arriving {
    /// The loading screen it was given, if any.
    screen: Option<u32>,
    /// It said that the loading screen is gone, so the player can be hurt.
    loaded: bool,
}

/// The tick after the change: the client still has its old view.
#[derive(Component, Debug)]
pub struct Landing {
    /// Where the player's eyes were in the dimension it left.
    pub(super) left: DVec3,
    /// How it came, which decides what its client is told now.
    pub(super) way: Way,
    /// The place `ChangeDimension` named.
    pub(super) announced: DVec3,
}

/// How a player came into its dimension, as its client is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    /// Put at a place somebody named.
    Sent,
    /// Through a portal: `ChangeDimension` may have named another place than the
    /// player's. A `MovePlayer` says the real one, directly before the server's
    /// acknowledgement.
    Portal,
    /// Dead, to respawn.
    Dead,
    /// Alive, out of the End.
    Home,
}

/// What others still see of a player that left their dimension, for a tick.
#[derive(Component, Debug)]
pub struct Afterimage;

fn send(world: &World, player: Entity, packet: impl Into<McpePacket>) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet.into());
    }
}

/// Every actor `player` saw goes from its client, which leaves the dimension.
pub(super) fn forget_actors(world: &mut World, player: Entity) {
    let mut actors = world.query::<(
        &mut ActorViewers,
        Option<&RuntimeId>,
        Option<&RuntimeEntityId>,
    )>();
    let mut seen = Vec::new();
    for (mut viewers, id, player_id) in actors.iter_mut(world) {
        if !viewers.viewers.contains(&player) && !viewers.leaving.contains(&player) {
            continue;
        }
        viewers.viewers.retain(|viewer| *viewer != player);
        viewers.leaving.retain(|viewer| *viewer != player);
        seen.extend(id.map(|id| id.0).or(player_id.map(|id| id.0)));
    }
    for actor_unique_id in seen {
        let target_actor_id = ActorUniqueId { actor_unique_id };
        send(world, player, RemoveActorPacket { target_actor_id });
    }
}

/// Leaves something in the old world that those who saw the player lose a tick
/// later ([`fade_afterimages`]).
pub(super) fn leave_afterimage(
    world: &mut World,
    runtime_id: RuntimeEntityId,
    viewers: ActorViewers,
) {
    if !viewers.viewers.is_empty() {
        world.spawn((Afterimage, runtime_id, viewers));
    }
}

/// System, before the players' viewers are told anything: the players that left
/// in the last tick go from the clients of those who saw them.
pub fn fade_afterimages(mut commands: Commands, afterimages: Query<Entity, With<Afterimage>>) {
    for afterimage in &afterimages {
        commands.entity(afterimage).despawn();
    }
}

/// `player`, whose eyes were at `left`, is in the current world now; its client
/// is told to follow, to `place`. A dead player gets no loading screen of its own
/// (Q10).
pub(super) fn arrive(world: &mut World, player: Entity, place: DVec3, left: DVec3, way: Way) {
    let screen = (way != Way::Dead).then(|| world.get_resource_or_init::<LoadingScreens>().next());
    world.entity_mut(player).insert((
        Arriving {
            screen,
            loaded: false,
        },
        Landing {
            left,
            way,
            announced: place,
        },
    ));
    if way == Way::Home
        && let Some(eyes) = world.get::<Position>(player)
    {
        // BDS names where the player last came back, which this server does not
        // remember: where it does now.
        let place = respawn::wire(eyes.0);
        send(
            world,
            player,
            respawn::respawn_packet_at(place, EnumsPlayerRespawnState::SearchingForSpawn),
        );
    }
    let place = place.as_vec3();
    send(
        world,
        player,
        ChangeDimensionPacket {
            dimension_id: DimensionType {
                value: Dimension::of(world).wire(),
            },
            position: Vec3 {
                x: place.x,
                y: place.y,
                z: place.z,
            },
            // Not for a dead player that comes back (Q10).
            respawn: way == Way::Home,
            loading_screen_id: screen,
        },
    );
    if way == Way::Home
        && let Some(id) = world.get::<RuntimeEntityId>(player)
    {
        send(world, player, acknowledgement(id));
    }
}

/// The server's side of a change of dimension is done.
fn acknowledgement(runtime_id: &RuntimeEntityId) -> PlayerActionPacket {
    let origin = || BlockPos { x: 0, y: 0, z: 0 };
    PlayerActionPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        action: EnumsPlayerActionType::ChangeDimensionAck,
        block_position: origin(),
        result_pos: origin(),
        face: 0,
    }
}

/// The rest of the tick of the change: how many could sleep now, to everybody,
/// and what waited for `player` to have left.
pub(super) fn tell_everyone(world: &mut World, player: Entity, afterwards: Vec<McpePacket>) {
    crate::entity::player_life::sleep::send_sleeping_players(world);
    for packet in afterwards {
        send(world, player, packet);
    }
}

/// System, before the views of the tick: a player that has just arrived is
/// sent the view it had once more.
pub fn repeat_old_view(
    mut players: Query<(
        &Landing,
        &Position,
        &PlayerSession,
        &ChunkLoader,
        &mut LastPublisherState,
    )>,
) {
    for (landing, position, session, loader, mut view) in &mut players {
        let block = landing.left.floor().as_ivec3();
        let radius = loader.radius().saturating_mul(16);
        let sent = session.send(McpePacket::from(NetworkChunkPublisherUpdatePacket {
            newpositionforview: BlockPos {
                x: block.x,
                y: block.y,
                z: block.z,
            },
            newradiusforview: radius as u32,
            server_built_chunks_list: Vec::new(),
        }));
        // The view of the same column lets this tick's terrain go already.
        let here = position.0.floor().as_ivec3();
        if sent && (block.x >> 4, block.z >> 4) == (here.x >> 4, here.z >> 4) {
            *view = LastPublisherState {
                chunk_x: here.x >> 4,
                chunk_z: here.z >> 4,
                radius,
            };
        }
    }
}

/// System, before the views of the tick: a player whose client has not
/// acknowledged its arrival is sent its view as if it had none.
pub fn repeat_view(
    mut players: Query<&mut LastPublisherState, (With<Arriving>, Without<Landing>)>,
) {
    for mut view in &mut players {
        *view = LastPublisherState::default();
    }
}

/// System, after the actors of the tick were shown: the server's side of the
/// change is done, and the next tick sends the view at the new place.
#[allow(clippy::type_complexity)]
pub fn land(
    mut commands: Commands,
    mut players: Query<(
        Entity,
        &PlayerSession,
        &RuntimeEntityId,
        &Landing,
        &Position,
        &Rotation,
        Option<&Health>,
        &mut LastPublisherState,
    )>,
) {
    for (player, session, runtime_id, landing, position, rotation, health, mut view) in &mut players
    {
        if landing.way == Way::Home {
            let searching = Vec3 {
                x: landing.announced.x as f32,
                y: landing.announced.y as f32,
                z: landing.announced.z as f32,
            };
            let ready = respawn::wire(position.0);
            for (place, state) in [
                (searching, EnumsPlayerRespawnState::SearchingForSpawn),
                (ready, EnumsPlayerRespawnState::ReadyToSpawn),
            ] {
                let _ = session.send(respawn::respawn_packet_at(place, state));
            }
            if let Some(health) = health {
                let _ = session.send(McpePacket::from(SetHealthPacket {
                    health: health.current as i32,
                }));
            }
        }
        if matches!(landing.way, Way::Portal | Way::Home) {
            let _ = session.send(placed(runtime_id, position, rotation));
        }
        if landing.way != Way::Home {
            let _ = session.send(McpePacket::from(acknowledgement(runtime_id)));
        }
        *view = LastPublisherState::default();
        commands.entity(player).remove::<Landing>();
    }
}

/// Tells a client where its player really is.
fn placed(runtime_id: &RuntimeEntityId, position: &Position, rotation: &Rotation) -> McpePacket {
    McpePacket::from(MovePlayerPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        position: crate::entity::player_life::respawn::wire(position.0),
        rotation: Vec2 {
            x: rotation.pitch,
            y: rotation.yaw,
        },
        y_head_rotation: rotation.head_yaw,
        position_mode: EnumsPlayerPositionModeComponentPositionMode::Respawn,
        on_ground: false,
        riding_runtime_id: ActorRuntimeId {
            actor_runtime_id: 0,
        },
        teleport_data: None,
        tick: jolyne::valentine::types::PlayerInputTick { inputtick: 0 },
    })
}

/// Whether nothing may hurt `player` or go after it: its client has not said
/// yet that it sees the dimension.
pub fn protected(world: &World, player: Entity) -> bool {
    world
        .get::<Arriving>(player)
        .is_some_and(|arriving| !arriving.loaded)
}

/// Whether `player`'s client has not said yet that it is in the player's
/// dimension: what it does it still does in the old one.
pub fn arriving(world: &World, player: Entity) -> bool {
    world.get::<Arriving>(player).is_some()
}

/// Whether a packet of `player`'s client is dropped because it is still
/// [`arriving`]. So is a `PlayerAction` that is neither the acknowledgement nor
/// a respawn, by the router.
///
/// `ItemStackRequest` and `MobEquipment` count: they reach only what the player
/// carries, since its windows closed, and the client would show another
/// inventory and another slot than the server has if they were lost.
pub fn drops(world: &World, player: Entity, packet: McpePacketName) -> bool {
    arriving(world, player)
        && matches!(
            packet,
            McpePacketName::PlayerAuthInputPacket
                | McpePacketName::InventoryTransactionPacket
                | McpePacketName::InteractPacket
                | McpePacketName::BlockPickRequestPacket
                | McpePacketName::ActorPickRequestPacket
                | McpePacketName::BlockActorDataPacket
                | McpePacketName::LecternUpdatePacket
                | McpePacketName::PlayerToggleCrafterSlotRequestPacket
                | McpePacketName::CommandBlockUpdatePacket
                | McpePacketName::StructureBlockUpdatePacket
                | McpePacketName::StructureTemplateDataRequestPacket
                | McpePacketName::NpcRequestPacket
                | McpePacketName::BookEditPacket
                | McpePacketName::AnimatePacket
                | McpePacketName::ActorEventPacket
        )
}

/// `player`'s client acknowledged a change of dimension. One is enough for
/// several changes in a row, and without any it says nothing, as on BDS.
pub fn acknowledged(world: &mut World, player: Entity) {
    world.entity_mut(player).remove::<Arriving>();
}

/// `player`'s client shows or closes a loading screen.
///
/// BDS disconnects a client that shows one unasked. We do not copy that before
/// a vanilla client's own screens are recorded: it shows some that no packet
/// asked for (its join has one).
pub fn loading_screen(world: &mut World, player: Entity, packet: &ServerboundLoadingScreenPacket) {
    if packet.loading_screen_packet_type
        == EnumsServerboundLoadingScreenPacketType::EndLoadingScreen
        && let Some(mut arriving) = world.get_mut::<Arriving>(player)
        && packet.loading_screen_id == arriving.screen
    {
        arriving.loaded = true;
    }
}
