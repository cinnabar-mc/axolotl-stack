//! The respawn screen and respawning.
//!
//! As BDS 1.26.51 does it (`tools/bds-sweep/scripts/respawn.txt`, distilled
//! into `testdata/bds-1.26.51-respawn.json`): when a player dies the server
//! opens the respawn screen with `Respawn` searching-for-spawn at the
//! position it died at (the layout BDS sends at join: the player's eye
//! position and runtime ID 0). The client answers with `Respawn`
//! client-ready-to-spawn and `PlayerAction` respawn, and the server with
//! searching-for-spawn at the player's point's block (or `(0, 32767, 0)` for
//! the world spawn) and ready-to-spawn at its respawn position (its
//! [`PlayerSpawnPoint`], else the world spawn). It respawns the player
//! ([`respawn`]) with it: full health, fresh hunger, full air, no fire or
//! fall, back at the respawn position (`MovePlayer` in respawn mode),
//! `ActorEvent` spawn-alive and its living box again
//! (`actor_data::respawned`).
//!
//! The captured client sends both requests at once. Here the first one to
//! arrive, whichever it is, is answered and the other finds the player alive
//! ([`apply_respawn_requests`]).
//!
//! Whether a bed's point still holds and whether a point's block has room
//! are read from the world, so a respawn waits until those columns are in
//! memory ([`spawn_blocks`]). Players without a point spread around the world
//! spawn ([`super::spread`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsActorEvent, EnumsPlayerPositionModeComponentPositionMode,
    EnumsPlayerRespawnState, Vec2, Vec3,
};
use jolyne::valentine::{McpePacket, MovePlayerPacket, RespawnPacket};

use super::environment::{Burning, PlayerFall};
use super::{Dead, attributes};
use crate::dimension::{Dimension, travel};
use crate::entity::components::{
    Health, Hunger, PlayerSession, Position, Rotation, RuntimeEntityId,
};
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::state::LastHurt;
use crate::entity::systems::BlockSource;
use crate::server::game::placement::placed_boxes;
use crate::world::ecs::{ColumnRequest, request_column, world_to_chunk_coords};

/// Where players respawn, in the players' `Position` convention (eye
/// height above the feet).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct WorldSpawn(pub DVec3);

/// A player's own respawn point (`/spawnpoint`, or a bed), in the same
/// `Position` convention as [`WorldSpawn`]; players without one respawn at
/// the world spawn.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct PlayerSpawnPoint {
    pub position: DVec3,
    /// The head of the bed that set the point: a point set by a bed is
    /// dropped when the player respawns and the bed is gone
    /// ([`super::sleep::check_spawn_bed`]). The block of a respawn anchor that
    /// set it, if the player has an [`AnchorSpawn`](super::anchor_spawn).
    pub bed: Option<glam::IVec3>,
}

impl PlayerSpawnPoint {
    /// A point `/spawnpoint` set.
    pub const fn at(position: DVec3) -> Self {
        Self {
            position,
            bed: None,
        }
    }
}

/// A player standing in the middle of `block`, in the `Position` convention.
pub fn standing_in(block: glam::IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::new(0.5, crate::entity::PLAYER_EYE_HEIGHT, 0.5)
}

/// The block the feet of a player at `position` are in, the inverse of
/// [`standing_in`]. Adding the eye height and taking it away again leaves
/// feet at y 31 and 32 a rounding error below their block, hence the
/// tolerance (a client reports positions no finer).
pub fn feet_block(position: DVec3) -> glam::IVec3 {
    const TOLERANCE: f64 = 1.0e-6;
    (position - DVec3::Y * (crate::entity::PLAYER_EYE_HEIGHT - TOLERANCE))
        .floor()
        .as_ivec3()
}

/// `SetSpawnPosition` for `block` in the overworld: `bed` is the head of
/// the bed that set a player's point (BDS 1.26.51 sleeping captures), all
/// `i32::MIN` otherwise (`/spawnpoint`, `/setworldspawn`).
pub fn spawn_position_packet(
    kind: jolyne::valentine::types::EnumsSpawnPositionType,
    block: glam::IVec3,
    bed: Option<glam::IVec3>,
) -> jolyne::valentine::SetSpawnPositionPacket {
    use jolyne::valentine::types::{BlockPos, DimensionType};
    let pos = |at: glam::IVec3| BlockPos {
        x: at.x,
        y: at.y,
        z: at.z,
    };
    jolyne::valentine::SetSpawnPositionPacket {
        spawn_position_type: kind,
        block_position: pos(block),
        dimensiontype: DimensionType { value: 0 },
        spawn_block_pos: pos(bed.unwrap_or(glam::IVec3::splat(i32::MIN))),
    }
}

/// Where `player` respawns: its own spawn point, else its place around the
/// world spawn. A
/// point whose block or the one above has a collision box moves up to the
/// first block with room for the player.
///
/// BDS 1.26.51 was measured once (`respawn.txt`): a `/spawnpoint` point at y
/// -60 with full stone blocks at -60 and -59 respawned the player at -58.
/// [INFERENCE] That any collision box blocks (a slab, a carpet), that liquids
/// do not, and that a bed's point follows the same rule are not measured.
///
/// Blocks that are not in memory count as open; [`apply_respawn_requests`]
/// loads them first.
pub fn respawn_position(world: &World, player: Entity) -> DVec3 {
    let Some(point) = world.get::<PlayerSpawnPoint>(player) else {
        return world
            .get::<super::spread::SpreadSpawn>(player)
            .map_or(world.resource::<WorldSpawn>().0, |place| place.0);
    };
    let open = |pos: glam::IVec3| {
        world
            .block_at(pos)
            .is_none_or(|state| placed_boxes(world.registry(), pos, state).is_empty())
    };
    let feet = feet_block(point.position);
    let free = (feet.y..world.build_range().end)
        .map(|y| feet.with_y(y))
        .find(|&at| open(at) && open(at + glam::IVec3::Y))
        .unwrap_or(feet);
    point.position + DVec3::Y * f64::from(free.y - feet.y)
}

/// Where a dead `player` is saved: where it comes back. In another dimension
/// nobody looks whether its point has room; the respawn there would. At an
/// anchor only when that is paid ([`super::anchor_spawn::leaves`]), and not at a
/// bed that is seen to be gone.
pub(crate) fn saved_at(world: &World, player: Entity) -> (Dimension, DVec3) {
    let home = travel::respawn_dimension(world, player);
    let here = home == Dimension::of(world);
    if super::anchor_spawn::saves_elsewhere(world, player)
        || (here && super::sleep::lost_its_bed(world, player))
    {
        return (
            crate::dimension::home(world),
            world.resource::<WorldSpawn>().0,
        );
    }
    let position = if here {
        respawn_position(world, player)
    } else {
        world
            .get::<PlayerSpawnPoint>(player)
            .map_or(world.resource::<WorldSpawn>().0, |point| point.position)
    };
    (home, position)
}

/// Players whose client asked to respawn, with `Respawn`
/// client-ready-to-spawn or `PlayerAction` respawn: this tick's and those
/// still waiting for their spawn's blocks ([`spawn_blocks`]).
#[derive(Resource, Debug, Default)]
pub struct RespawnQueue(pub Vec<Entity>);

/// A player position (eyes 1.62 above the feet) as BDS reports it: 1.62001
/// above the feet ([`crate::entity::item_drop::PLAYER_REPORTED_EYE_HEIGHT`]).
pub(crate) fn wire(position: DVec3) -> Vec3 {
    use crate::entity::item_drop::{PLAYER_EYE_HEIGHT, PLAYER_REPORTED_EYE_HEIGHT};
    Vec3 {
        x: position.x as f32,
        y: (position.y - PLAYER_EYE_HEIGHT + PLAYER_REPORTED_EYE_HEIGHT) as f32,
        z: position.z as f32,
    }
}

pub(super) fn respawn_packet(spawn: DVec3, state: EnumsPlayerRespawnState) -> McpePacket {
    respawn_packet_at(wire(spawn), state)
}

/// `Respawn` in `state` with `position` as the wire carries it.
pub(crate) fn respawn_packet_at(position: Vec3, state: EnumsPlayerRespawnState) -> McpePacket {
    McpePacket::from(RespawnPacket {
        position,
        state,
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: 0,
        },
    })
}

/// The searching-for-spawn position BDS names for the world spawn, which it
/// has not placed yet (BDS 1.26.51 `respawn.txt` capture).
pub(crate) const WORLD_SPAWN_SEARCH: glam::Vec3 = glam::Vec3::new(0.0, 32767.0, 0.0);

/// Open the respawn screen of a dead `player`: searching for a spawn, at
/// the position it died at (BDS 1.26.51 `respawn.txt` capture, also with
/// `doImmediateRespawn` on).
pub fn open_respawn_screen(world: &World, player: Entity) {
    let Some(died_at) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(respawn_packet(
            died_at,
            EnumsPlayerRespawnState::SearchingForSpawn,
        ));
    }
}

/// Tell a client that asked to respawn where its player comes back:
/// searching-for-spawn names its own point's block (its coordinates as they
/// are) or [`WORLD_SPAWN_SEARCH`], ready-to-spawn the position itself.
fn answer_client(world: &World, player: Entity) {
    search_for_spawn(world, player);
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(respawn_packet(
            respawn_position(world, player),
            EnumsPlayerRespawnState::ReadyToSpawn,
        ));
    }
}

/// The searching-for-spawn step of [`answer_client`]. A player whose bed is gone gets
/// it twice: at the point the bed set, then for the world spawn.
fn search_for_spawn(world: &World, player: Entity) {
    let Some(session) = world.get::<PlayerSession>(player) else {
        return;
    };
    let search = world
        .get::<PlayerSpawnPoint>(player)
        .map_or(WORLD_SPAWN_SEARCH, |point| {
            feet_block(point.position).as_vec3()
        });
    let search = Vec3 {
        x: search.x,
        y: search.y,
        z: search.z,
    };
    let _ = session.send(respawn_packet_at(
        search,
        EnumsPlayerRespawnState::SearchingForSpawn,
    ));
}

/// The blocks a respawn at `point` depends on: the bed that set it
/// ([`super::sleep::check_spawn_bed`]) and the place the player comes back in
/// ([`respawn_position`]).
pub(crate) fn point_blocks(point: &PlayerSpawnPoint) -> Vec<glam::IVec3> {
    [Some(feet_block(point.position)), point.bed]
        .into_iter()
        .flatten()
        .collect()
}

/// Whether the blocks `player`'s respawn point depends on are in memory. Asks
/// for those that are not.
fn spawn_blocks(world: &mut World, player: Entity) -> ColumnRequest {
    let Some(point) = world.get::<PlayerSpawnPoint>(player).copied() else {
        return ColumnRequest::Loaded;
    };
    point_blocks(&point)
        .into_iter()
        .fold(ColumnRequest::Loaded, |worst, block| {
            worst.max(request_column(
                world,
                world_to_chunk_coords(block.x, block.z),
            ))
        })
}

/// System (exclusive): respawn the dead players whose clients asked to, each
/// answered once; requests from living players are ignored. A request whose
/// respawn point depends on a column that is not in memory waits for it. When
/// that column cannot be read, the player comes back at the world spawn and
/// keeps its point for the next time.
pub fn apply_respawn_requests(world: &mut World, mut requests: Local<Vec<Entity>>) {
    std::mem::swap(&mut *requests, &mut world.resource_mut::<RespawnQueue>().0);
    // Whether an anchor still holds decides where its player goes.
    let loading = super::anchor_spawn::look_after(world, &requests);
    for player in requests.drain(..) {
        if world.get_entity(player).is_err() || world.get::<Dead>(player).is_none() {
            continue;
        }
        if loading.contains(&player) {
            ask_again(world, player);
            continue;
        }
        // A player that died elsewhere goes there first, still dead, and asks
        // again.
        let home = travel::respawn_dimension(world, player);
        if home != Dimension::of(world) {
            // Refused while it is on the way already.
            let _ = travel::begin(world, player, home, travel::Arrival::Respawn);
            continue;
        }
        let blocks = spawn_blocks(world, player);
        if blocks == ColumnRequest::Loading || super::anchor_spawn::spent(world, player) {
            ask_again(world, player);
            continue;
        }
        let unreadable = (blocks == ColumnRequest::Failed)
            .then(|| world.entity_mut(player).take::<PlayerSpawnPoint>())
            .flatten();
        if super::sleep::lost_its_bed(world, player) {
            search_for_spawn(world, player);
        }
        // Before the answer, which names the respawn position.
        super::sleep::check_spawn_bed(world, player);
        super::spread::draw(world, player);
        answer_client(world, player);
        respawn(world, player);
        world
            .entity_mut(player)
            .remove::<super::spread::SpreadSpawn>();
        if let Some(point) = unreadable {
            world.entity_mut(player).insert(point);
        }
    }
}

/// `player` asks to respawn again next tick.
fn ask_again(world: &mut World, player: Entity) {
    let mut waiting = world.resource_mut::<RespawnQueue>();
    if !waiting.0.contains(&player) {
        waiting.0.push(player);
    }
}

/// Bring a dead `player` back at its respawn position.
pub fn respawn(world: &mut World, player: Entity) {
    if world.get::<Dead>(player).is_none() {
        return;
    }
    super::sleep::check_spawn_bed(world, player);
    let spawn = respawn_position(world, player);
    super::anchor_spawn::deplete(world, player);
    {
        let mut entity = world.entity_mut(player);
        entity.remove::<(Dead, Burning, HurtTimer, LastHurt)>();
        if let Some(mut health) = entity.get_mut::<Health>() {
            health.current = health.max;
        }
        if let Some(mut hunger) = entity.get_mut::<Hunger>() {
            *hunger = Hunger::default();
        }
        if let Some(mut fall) = entity.get_mut::<PlayerFall>() {
            *fall = PlayerFall::default();
        }
        if let Some(mut position) = entity.get_mut::<Position>() {
            position.0 = spawn;
        }
        if let Some(mut motion) = entity.get_mut::<super::authority::PlayerMotion>() {
            motion.respawned(spawn);
        }
    }
    super::breath::refill(world, player);
    let (Some(session), Some(runtime_id)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeEntityId>(player).map(|id| id.0 as u64),
    ) else {
        return;
    };
    let rotation = world.get::<Rotation>(player).copied().unwrap_or_default();
    let _ = session.send(McpePacket::from(MovePlayerPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id,
        },
        position: wire(spawn),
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
        tick: crate::entity::components::input_tick_of(world, player),
    }));
    // Viewers see the player come back too (BDS 1.26.51 player-data
    // capture, `kill_on_land_viewer`).
    super::hurt::send_player_event(world, player, EnumsActorEvent::SpawnAlive);
    let hunger = world.get::<Hunger>(player).cloned().unwrap_or_default();
    attributes::send_attributes(
        world,
        player,
        attributes::hunger_attributes(&hunger).to_vec(),
    );
    if let Some(mut sent) = world.get_mut::<crate::server::game::attributes::SentAttributes>(player)
    {
        sent.respawned(&hunger);
    }
    super::actor_data::respawned(world, player);
    super::anchor_spawn::tell_lost(world, player);
}
