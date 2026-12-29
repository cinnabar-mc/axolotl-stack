//! Other players as each client sees them (BDS 1.26.51).
//!
//! A player is shown to the players in its send range
//! (`entity::send_range`, the chunk circle every actor uses): `AddPlayer`
//! in the tick one comes into range, `RemoveActor` a tick after it leaves,
//! and when it leaves the game its `ActorViewers` removal sends
//! `RemoveActor` to the rest. One a viewer's full queue had no room for goes
//! out in a later tick ([`PlayerSession::send_owed`]).
//!
//! Every `PlayerAuthInput` a player sends is relayed to its viewers as one
//! `MovePlayer` (mode normal) with the eye position, ground contact and head
//! yaw after the input, the input's own tick, and the pitch and yaw the
//! player had *before* it (the previous input's, or a teleport's), the yaw
//! wrapped into [-180, 180) while the head yaw is passed on as sent. BDS
//! relays every input, also a player's that stands still, at any distance in
//! range, and never sends a player `MoveActorDelta` (two-client captures at
//! 2–56 blocks: one `MovePlayer` per input tick, two in one batch when two
//! inputs arrived in one tick; a player turning 9° per input is relayed with
//! head yaw 9, 18, 27 and yaw 0, 9, 18; head 189 comes with yaw 180 shown
//! as -180). The ground contact is the server's: the feet on a block,
//! whatever the client's collision flags say (BDS reports a still player of
//! the sweep client, which sends none, on the ground, and one 0.04 above
//! the floor while falling in the air).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, ActorUniqueId, EnumsPlayerPositionModeComponentPositionMode, PlayerInputTick,
    Vec2, Vec3,
};
use jolyne::valentine::{McpePacket, MovePlayerPacket, RemoveActorPacket};

use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ActorViewers, GameMode, Player, PlayerName, PlayerSession, PlayerUuid, Position, Rotation,
    RuntimeEntityId,
};
use crate::entity::player_life::actor_data::{ExplicitGameMode, PlayerActorData};
use crate::entity::send_range::{Candidates, ViewerChanges};
use crate::entity::systems::physics::{BlockSource, collect_block_boxes};
use crate::network::outbound::SharedPacket;
use crate::registry::collision::Aabb;
use crate::server::game::appearance::equipment::ShownEquipment;
use crate::server::game::client_packets::permissions::{GivenAccess, access};
use crate::server::game::roster::RosterEntry;

/// One accepted `PlayerAuthInput`, to relay to the player's viewers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RelayedMove {
    pub player: Entity,
    /// Eye position after the input.
    pub position: DVec3,
    /// Pitch and yaw before the input.
    pub pitch: f32,
    pub yaw: f32,
    /// Head yaw the input sent.
    pub head_yaw: f32,
    pub tick: u64,
}

/// The inputs accepted this tick, in order (filled by the movement system).
#[derive(Resource, Debug, Default)]
pub struct RelayedMoves(pub Vec<RelayedMove>);

/// How far below the feet a block still counts as ground (float slack:
/// BDS reported a player whose feet were 0.039 above the floor as airborne).
const GROUND_PROBE: f64 = 1.0e-3;

/// Whether a player whose eye is at `eye` stands on a block.
pub fn standing(blocks: &impl BlockSource, eye: DVec3, boxes: &mut Vec<Aabb>) -> bool {
    let feet = eye - DVec3::Y * PLAYER_EYE_HEIGHT;
    let half = 0.3;
    let probe = Aabb::new(
        DVec3::new(feet.x - half, feet.y - GROUND_PROBE, feet.z - half),
        DVec3::new(feet.x + half, feet.y, feet.z + half),
    );
    boxes.clear();
    collect_block_boxes(blocks, probe, boxes);
    boxes.iter().any(|block| block.intersects(&probe))
}

/// Degrees wrapped into [-180, 180).
fn wrap_degrees(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// `ridden` is the runtime id of what the player rides, 0 on foot.
fn move_player_packet(
    runtime_id: i64,
    relayed: &RelayedMove,
    on_ground: bool,
    ridden: u64,
) -> MovePlayerPacket {
    MovePlayerPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        position: Vec3 {
            x: relayed.position.x as f32,
            y: relayed.position.y as f32,
            z: relayed.position.z as f32,
        },
        rotation: Vec2 {
            x: relayed.pitch,
            y: wrap_degrees(relayed.yaw),
        },
        y_head_rotation: relayed.head_yaw,
        position_mode: EnumsPlayerPositionModeComponentPositionMode::Normal,
        on_ground,
        riding_runtime_id: ActorRuntimeId {
            actor_runtime_id: ridden,
        },
        teleport_data: None,
        tick: PlayerInputTick {
            inputtick: relayed.tick,
        },
    }
}

/// System: show every player to the players in its send range, and relay
/// each input it sent this tick to them as `MovePlayer`.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn sync_player_viewers(
    mut commands: Commands,
    mut players: Query<
        (
            Entity,
            &RuntimeEntityId,
            &PlayerUuid,
            &PlayerName,
            &Position,
            &Rotation,
            &GameMode,
            Has<ExplicitGameMode>,
            (
                Has<crate::command::Operator>,
                Option<&GivenAccess>,
                Option<&RosterEntry>,
            ),
            &PlayerActorData,
            Option<&ShownEquipment>,
            Option<&mut ActorViewers>,
        ),
        With<Player>,
    >,
    sessions: Query<(Entity, &PlayerSession, Option<&Position>), With<Player>>,
    relayed: Option<ResMut<RelayedMoves>>,
    links: crate::entity::riding::links::Links,
    blocks: crate::entity::systems::physics::WorldBlocks,
    mut boxes: Local<Vec<Aabb>>,
    mut candidates: Local<Candidates>,
) {
    for (_, session, _) in &sessions {
        session.send_owed();
    }
    candidates.update(
        sessions
            .iter()
            .filter_map(|(entity, _, position)| Some((entity, position?.0))),
    );
    let share = |viewer: Entity, packet: &SharedPacket| {
        if let Ok((_, session, _)) = sessions.get(viewer) {
            let _ = session.share(packet);
        }
    };
    let mut moves: HashMap<Entity, Vec<RelayedMove>> = HashMap::new();
    if let Some(mut relayed) = relayed {
        for relayed in relayed.0.drain(..) {
            moves.entry(relayed.player).or_default().push(relayed);
        }
    }
    for (
        player,
        runtime_id,
        uuid,
        name,
        position,
        rotation,
        game_mode,
        explicit_game_mode,
        (operator, given_access, roster),
        actor_data,
        equipment,
        viewers,
    ) in &mut players
    {
        let Some(mut viewers) = viewers else {
            commands.entity(player).insert(ActorViewers::default());
            continue;
        };
        // Inputs reach the viewers that already see the player.
        for relayed in moves.get(&player).into_iter().flatten() {
            let on_ground = standing(&blocks, relayed.position, &mut boxes);
            let packet = SharedPacket::new(move_player_packet(
                runtime_id.0,
                relayed,
                on_ground,
                links.ridden(player),
            ));
            for viewer in &viewers.viewers {
                share(*viewer, &packet);
            }
        }
        let desired = candidates.in_range_of(position.0, Some(player));
        let changes = ViewerChanges::update(&mut viewers, desired, &candidates);
        if !changes.gone.is_empty() {
            let remove = SharedPacket::new(RemoveActorPacket {
                target_actor_id: ActorUniqueId {
                    actor_unique_id: runtime_id.0,
                },
            });
            for viewer in &changes.gone {
                share(*viewer, &remove);
            }
        }
        if !changes.fresh.is_empty() {
            let mut add = super::broadcast::build_add_player_packet(
                runtime_id.0,
                uuid.0,
                &name.0,
                position,
                rotation,
                super::broadcast::add_player_game_type(*game_mode, explicit_game_mode),
                actor_data,
                *game_mode,
                access(given_access, operator),
                equipment.map_or_else(Default::default, |worn| worn.held().clone()),
            );
            add.actor_links = links.of(player);
            // As BDS. It names the device too, which is nobody's business here.
            if let Some(entry) = roster {
                add.build_platform = entry.0.build_platform;
            }
            let worn = equipment.map(|worn| worn.after_add_player(runtime_id.0));
            let shown: Vec<SharedPacket> = std::iter::once(McpePacket::from(add))
                .chain(worn.into_iter().flatten())
                .map(SharedPacket::new)
                .collect();
            for viewer in changes.fresh {
                if let Ok((_, session, _)) = sessions.get(viewer)
                    && session.share_all(&shown)
                {
                    viewers.viewers.push(viewer);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::network::outbound;
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::valentine::{ChunkRadiusUpdatedPacket, McpePacketData};
    use uuid::Uuid;

    use super::*;
    use crate::server::{GameServer, ServerConfig};

    fn player(world: &mut World, id: i64) -> (Entity, outbound::Receiver) {
        let (tx, rx) = outbound::channel(16);
        let entity = world
            .spawn((
                Player,
                Position(DVec3::new(0.5, 65.62, 0.5)),
                Rotation::default(),
                GameMode::Creative,
                RuntimeEntityId(id),
                PlayerUuid(Uuid::from_u128(id as u128)),
                PlayerName(format!("player{id}")),
                PlayerSession::new(id as u64, format!("player{id}"), None, None, tx),
                ActorViewers::default(),
                PlayerActorData::joined(id as i32),
            ))
            .id();
        (entity, rx)
    }

    fn fill(world: &World, viewer: Entity) {
        let queue = &world.get::<PlayerSession>(viewer).unwrap().outbound_tx;
        let filler = McpePacket::from(ChunkRadiusUpdatedPacket { chunk_radius: 1 });
        while queue.try_send(filler.clone().into()).is_ok() {}
    }

    /// Whom the client is shown (`true`) and rid of, in order.
    fn seen(rx: &mut outbound::Receiver) -> Vec<(i64, bool)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|packet| match packet.data {
                McpePacketData::AddPlayerPacket(add) => {
                    Some((add.target_runtime_id.actor_runtime_id as i64, true))
                }
                McpePacketData::RemoveActorPacket(remove) => {
                    Some((remove.target_actor_id.actor_unique_id, false))
                }
                _ => None,
            })
            .collect()
    }

    /// Somebody who walks off, or leaves the game, while the queue of a viewer is full does
    /// not stay on its client as a ghost.
    #[test]
    fn a_full_queue_leaves_no_ghost() {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        let sync = |world: &mut World| world.run_system_once(sync_player_viewers).unwrap();
        let (viewer, mut rx) = player(world, 1);
        let (walker, _walker_rx) = player(world, 2);
        sync(world);
        assert_eq!(seen(&mut rx), [(2, true)]);

        // Gone, and back before there was room to say so.
        fill(world, viewer);
        world.get_mut::<Position>(walker).unwrap().0.x += 200.0;
        sync(world);
        sync(world);
        world.get_mut::<Position>(walker).unwrap().0.x -= 200.0;
        sync(world);
        assert_eq!(seen(&mut rx), []);
        sync(world);
        assert_eq!(seen(&mut rx), [(2, false), (2, true)]);

        fill(world, viewer);
        world.despawn(walker);
        sync(world);
        assert_eq!(seen(&mut rx), []);
        sync(world);
        assert_eq!(seen(&mut rx), [(2, false)]);
        sync(world);
        assert_eq!(seen(&mut rx), []);
    }
}
