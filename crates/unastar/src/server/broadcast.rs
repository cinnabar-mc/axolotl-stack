//! Multi-player broadcasting system.
//!
//! ECS-based systems for what every player sees of the world: the `AddPlayer`
//! builder (other players are shown and moved by `server::player_view`),
//! block updates and breaking, non-player actors (`sync_actor_viewers`) and
//! arm swings. Uses proper batching via the network I/O layer.
//!
//! Keeps players in a spatial hash (EntityGrid) by chunk.

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, ActorUniqueId, CerealizerNetworkItemStackDescriptorSerializedData,
    EnumsBuildPlatform, EnumsGameType, PlayerInputTick, PropertySyncData,
    SynchedActorDataCopyableDataList, Vec2, Vec3,
};
use jolyne::valentine::{AddPlayerPacket, McpePacket, RemoveActorPacket};
use std::collections::HashMap;
use uuid::Uuid;

use crate::entity::components::{
    GameMode, Player, PlayerSession, Position, Rotation, RuntimeEntityId, SpatialChunk,
};
use crate::entity::player_life::actor_data::{PlayerActorData, full_actor_data};
use crate::network::outbound::SharedPacket;
use crate::server::game::client_packets::permissions::Access;
use crate::world::ecs::PlayerDespawnedEvent;

/// Spatial hash grid for efficient neighbor lookups.
/// Maps chunk coordinates to lists of entities in that chunk.
#[derive(Resource, Default)]
pub struct EntityGrid {
    buckets: HashMap<(i32, i32), Vec<Entity>>,
}

impl EntityGrid {
    /// Insert an entity into a chunk bucket.
    pub fn insert(&mut self, chunk: (i32, i32), entity: Entity) {
        self.buckets.entry(chunk).or_default().push(entity);
    }

    /// Remove an entity from a chunk bucket.
    pub fn remove(&mut self, chunk: (i32, i32), entity: Entity) {
        if let Some(bucket) = self.buckets.get_mut(&chunk) {
            bucket.retain(|&e| e != entity);
            if bucket.is_empty() {
                self.buckets.remove(&chunk);
            }
        }
    }

    /// Get all entities in neighboring chunks (square grid around center).
    pub fn get_neighbors(&self, center: (i32, i32), radius: i32) -> Vec<Entity> {
        let mut result = Vec::new();
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                let chunk = (center.0 + dx, center.1 + dz);
                if let Some(bucket) = self.buckets.get(&chunk) {
                    result.extend(bucket.iter().copied());
                }
            }
        }
        result
    }
}

/// The game type `AddPlayer` and `UpdatePlayerGameType` name: BDS's `default`
/// unless the player's mode was set for it
/// ([`ExplicitGameMode`](crate::entity::player_life::actor_data::ExplicitGameMode)).
pub(crate) fn add_player_game_type(game_mode: GameMode, explicit: bool) -> EnumsGameType {
    if explicit {
        crate::server::game::join::game_type(game_mode)
    } else {
        EnumsGameType::Default
    }
}

/// Builds an AddPlayer packet for broadcasting a player to others: its
/// feet position (BDS 1.26.51's `AddPlayer` carries the feet, not the eyes
/// every other player packet carries), its whole actor data as its viewers
/// last received it (`player_life::actor_data::full_actor_data`), the item
/// it holds and its game type (`server::player_view`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_add_player_packet(
    runtime_id: i64,
    uuid: Uuid,
    name: &str,
    position: &Position,
    rotation: &Rotation,
    player_game_type: EnumsGameType,
    actor_data: &PlayerActorData,
    game_mode: GameMode,
    access: Access,
    carried_item: CerealizerNetworkItemStackDescriptorSerializedData,
) -> AddPlayerPacket {
    let entity_data = SynchedActorDataCopyableDataList {
        data: full_actor_data(name, actor_data),
    };

    AddPlayerPacket {
        uuid,
        player_name: name.into(),
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        platform_chat_id: "".into(),
        position: Vec3 {
            x: position.0.x as f32,
            y: (position.0.y - crate::entity::PLAYER_EYE_HEIGHT) as f32,
            z: position.0.z as f32,
        },
        velocity: Vec3::default(),
        rotation: Vec2 {
            x: rotation.pitch,
            y: rotation.yaw,
        },
        y_head_rotation: rotation.yaw,
        carried_item,
        player_game_type,
        entity_data,
        synched_properties: PropertySyncData::default(),
        // The player's own abilities, as its UpdateAbilities carries them
        // (BDS 1.26.51 `protocol_probe.py relay`: an operator's AddPlayer
        // has its operator abilities).
        abilities_data: crate::server::game::join::abilities_packet(runtime_id, game_mode, access)
            .data,
        actor_links: vec![],
        device_id: "".into(),
        build_platform: EnumsBuildPlatform::Unknown,
        passenger_block_data: None,
    }
}

/// Builds a RemoveActor packet for despawn broadcasting.
pub(crate) fn build_remove_actor_packet(runtime_id: i64) -> RemoveActorPacket {
    RemoveActorPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
    }
}

/// System: Updates SpatialChunk when player crosses chunk boundaries.
///
/// Only runs on players with Changed<Position>, avoiding polling all players.
/// When SpatialChunk is mutated, the component's on_insert hook does NOT fire
/// (hooks only fire on insert/remove, not mutation), so we manually update
/// the EntityGrid here.
///
/// Runs before broadcast systems to ensure spatial data is current.
#[allow(clippy::type_complexity)]
pub fn sync_spatial_chunks(
    mut grid: ResMut<EntityGrid>,
    mut players: Query<(Entity, &Position, &mut SpatialChunk), (With<Player>, Changed<Position>)>,
) {
    for (entity, pos, mut spatial) in players.iter_mut() {
        let new_x = (pos.0.x.floor() as i32) >> 4;
        let new_z = (pos.0.z.floor() as i32) >> 4;

        if spatial.x != new_x || spatial.z != new_z {
            // Remove from old bucket
            grid.remove((spatial.x, spatial.z), entity);
            // Insert into new bucket
            grid.insert((new_x, new_z), entity);
            // Update the component
            spatial.x = new_x;
            spatial.z = new_z;
        }
    }
}

/// System: Despawn entities that emitted PlayerDespawnedEvent.
///
/// Runs in CleanupSet. Component on_remove hooks handle the rest: SpatialChunk
/// and ChunkLoader clean up, and `ActorViewers` sends `RemoveActor` to the
/// players the leaving player was shown to (and to no one else).
///
pub fn cleanup_despawned_entities(
    mut commands: Commands,
    mut events: MessageReader<PlayerDespawnedEvent>,
) {
    for event in events.read() {
        commands.entity(event.entity).despawn();
    }
}

// =============================================================================
// Block Breaking Systems
// =============================================================================

use crate::world::ecs::ChunkViewers;

/// Schedule anchor for the entity logic that has to run before plugin
/// actions; it has no work of its own. Survival breaking advances once per
/// player input in `blocks::apply_block_actions`, and nothing about a break
/// happens per server tick: BDS sends no crack events while a breaking client
/// sends no input (BDS 1.26.51, scripted client paused for 10 ticks).
pub fn tick_block_breaking() {}

// =============================================================================
// Batched Block Update Broadcasting
// =============================================================================

use crate::server::game::liquids::live::{Change, Repeats, batch_packets};
use crate::world::ecs::BlockBroadcastEvent;

/// System: tell the chunk viewers the tick's block changes.
///
/// BDS 1.26.51 sends the changes of a sub-chunk in a tick together: one as an
/// `UpdateBlock`, several as an `UpdateSubChunkBlocks`, in the order they
/// happened, a block that changed twice once with what it became (the liquid
/// sweeps and the command capture's `/fill`). Blocks with an actor, whose data
/// follows them, were sent when they were made instead (`blocks::show`). A block that became a falling block,
/// or was one, names it (`falling::sync`).
///
/// What goes out is what the chunk holds now: a later write of the same tick
/// may have been sent on its own, and an older block after it would stay on
/// the clients.
pub fn broadcast_block_updates(
    mut events: MessageReader<BlockBroadcastEvent>,
    chunks: Query<(&ChunkViewers, &crate::world::ecs::ChunkData)>,
    sessions: Query<&PlayerSession>,
    config: Res<crate::server::game::types::ServerConfigResource>,
    syncs: Option<ResMut<crate::server::game::falling::sync::BlockSyncs>>,
) {
    let syncs = syncs.map(|mut syncs| std::mem::take(&mut *syncs));
    let mut events_by_chunk: HashMap<Entity, Vec<&BlockBroadcastEvent>> = HashMap::new();
    for event in events.read() {
        events_by_chunk
            .entry(event.chunk_entity)
            .or_default()
            .push(event);
    }
    let ids = config.0.block_network_ids;
    for (chunk, events) in events_by_chunk {
        let Ok((viewers, chunk)) = chunks.get(chunk) else {
            continue;
        };
        if viewers.iter().next().is_none() {
            continue;
        }
        let changes: Vec<Change> = events
            .into_iter()
            .map(|event| {
                let pos = event.block_pos;
                let (x, y, z) = crate::world::ecs::world_to_local_coords(pos.x, pos.y, pos.z);
                let state = chunk.inner.get_block_layer(x, y, z, event.layer);
                Change {
                    pos,
                    layer: u32::from(event.layer),
                    state,
                    flags: event.flags,
                    sync: syncs
                        .as_ref()
                        .filter(|_| event.layer == 0)
                        .and_then(|syncs| syncs.of(pos, state)),
                }
            })
            .collect();
        for (_, packet) in batch_packets(&changes, Repeats::Merged, |state| ids.to_wire(state)) {
            let packet = SharedPacket::new(packet);
            for viewer in viewers.iter() {
                if let Ok(session) = sessions.get(viewer) {
                    let _ = session.share(&packet);
                }
            }
        }
    }
}

/// System, after [`broadcast_block_updates`]: tell the players whose full queue had no
/// room for changed blocks what is there now, both layers and the block's actor. It can
/// wait, so it stops where terrain does and goes on in the next tick. A chunk a player no
/// longer sees comes whole when it sees it again.
pub fn send_owed_blocks(
    world: &mut World,
    players: &mut QueryState<(Entity, &'static PlayerSession)>,
) {
    let owed: Vec<Entity> = players
        .iter(world)
        .filter(|(_, session)| session.owes_blocks())
        .map(|(player, _)| player)
        .collect();
    for player in owed {
        if tell_owed_blocks(world, player) {
            tell_owed_actors(world, player);
        }
    }
}

/// The chunk of `column`, if `player` sees it.
fn seen_chunk(
    world: &World,
    player: Entity,
    column: (i32, i32),
) -> Option<&crate::world::ecs::ChunkData> {
    let chunk = world
        .get_resource::<crate::world::ChunkManager>()?
        .get_by_coords(column.0, column.1)?;
    let viewers = world.get::<ChunkViewers>(chunk)?;
    viewers.contains(player).then(|| world.get(chunk))?
}

/// Tells `player` the blocks it is owed, a packet for each sub-chunk. `false` when its
/// queue has no more room for what can wait.
fn tell_owed_blocks(world: &World, player: Entity) -> bool {
    let Some(session) = world.get::<PlayerSession>(player) else {
        return false;
    };
    session.forget_owed_blocks(|column| seen_chunk(world, player, column).is_none());
    let ids = crate::server::game::types::block_network_ids(world);
    loop {
        // Looked at before anything is put together for nothing.
        if !session.has_room() {
            return false;
        }
        let Some((sub_chunk, places)) = session.owed_blocks() else {
            return true;
        };
        let Some(chunk) = seen_chunk(world, player, (sub_chunk[0], sub_chunk[2])) else {
            session.told_blocks(sub_chunk, []);
            continue;
        };
        let layers = places.iter().flat_map(|&place| [(place, 0), (place, 1)]);
        let changes: Vec<Change> = layers
            .map(|(place, layer)| {
                let [x, y, z] = place;
                let (x, y, z) = crate::world::ecs::world_to_local_coords(x, y, z);
                Change {
                    pos: IVec3::from_array(place),
                    layer: u32::from(layer),
                    state: chunk.inner.get_block_layer(x, y, z, layer),
                    flags: BlockBroadcastEvent::FLAGS,
                    sync: None,
                }
            })
            .collect();
        for (_, packet) in batch_packets(&changes, Repeats::Merged, |state| ids.to_wire(state)) {
            let Some(room) = session.reserve() else {
                return false;
            };
            room.send(packet.into());
        }
        let actors = chunk.inner.block_entities().iter();
        let actors = actors.map(crate::world::block_entity::BlockEntity::position);
        session.told_blocks(
            sub_chunk,
            actors.filter(|at| places.binary_search(at).is_ok()),
        );
    }
}

/// Tells `player` the block actors it is owed, as the senders of each kind tell them.
fn tell_owed_actors(world: &mut World, player: Entity) {
    loop {
        let Some(session) = world.get::<PlayerSession>(player) else {
            return;
        };
        if !session.has_room() {
            return;
        }
        let Some(place) = session.owed_actor() else {
            return;
        };
        let shown = crate::server::game::block_actors::shown(world, IVec3::from_array(place));
        let Some(session) = world.get::<PlayerSession>(player) else {
            return;
        };
        if let Some(packet) = shown {
            let Some(room) = session.reserve() else {
                return;
            };
            room.send(packet.into());
        }
        session.told_actor(place);
    }
}

// =============================================================================
// Non-player actor visibility (items, falling blocks)
// =============================================================================

use crate::entity::components::{
    ActorViewers, Caught, FallingBlock, ItemEntityStack, ItemOwner, OnGround, PhysicsBody,
    RuntimeId, Velocity,
};
use crate::entity::send_range::{Candidates, ViewerChanges};
use crate::server::game::types::ItemRegistryResource;
use jolyne::valentine::types::{EnumsActorEvent, MoveActorAbsoluteData};
use jolyne::valentine::{
    ActorEventPacket, AddItemActorPacket, MoveActorAbsolutePacket, SetActorMotionPacket,
};

/// `MoveActorAbsoluteData` header bit: the actor is on the ground.
const MOVE_ACTOR_ON_GROUND: u8 = 0x01;

/// Squared position change (blocks) below which no move packet is sent.
const ACTOR_MOVE_EPSILON_SQ: f64 = 1e-8;

fn wire_vec(v: glam::DVec3) -> Vec3 {
    Vec3 {
        x: v.x as f32,
        y: v.y as f32,
        z: v.z as f32,
    }
}

/// Spawn packet for an actor, or `None` if this entity kind has no
/// network representation (or its item is not in the registry).
///
/// Falling blocks are `AddActor("minecraft:falling_block")` carrying the
/// block runtime ID in actor data `VARIANT` (2) and their 0.98 box in
/// `WIDTH`/`HEIGHT` (53/54), as dragonfly sends them.
#[allow(clippy::too_many_arguments)]
fn actor_spawn_packet(
    runtime_id: i64,
    wire_position: glam::DVec3,
    velocity: glam::DVec3,
    item: Option<(&ItemEntityStack, &ItemOwner, bool)>,
    falling: Option<&FallingBlock>,
    body: &PhysicsBody,
    items: &crate::registry::ItemRegistry,
    block_ids: crate::registry::block::BlockNetworkIds,
) -> Option<McpePacket> {
    use jolyne::valentine::actor_data_i_ds as actor_data_ids;
    use jolyne::valentine::types::{
        DataItemEntry, DataItemEntryPayload, DataItemInt64Payload, EnumsDataItemType,
    };
    if let Some(falling) = falling {
        use jolyne::valentine::types::{DataItemFloatPayload, DataItemIntPayload};
        let float = |id, value| DataItemEntry {
            id,
            payload: DataItemEntryPayload::DataItemFloatPayload(DataItemFloatPayload {
                type_: EnumsDataItemType::Float,
                value,
            }),
        };
        return Some(McpePacket::from(jolyne::valentine::AddActorPacket {
            target_actor_id: ActorUniqueId {
                actor_unique_id: runtime_id,
            },
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            actor_type: "minecraft:falling_block".into(),
            position: wire_vec(wire_position),
            velocity: wire_vec(velocity),
            actor_data: SynchedActorDataCopyableDataList {
                data: vec![
                    DataItemEntry {
                        id: actor_data_ids::VARIANT,
                        payload: DataItemEntryPayload::DataItemIntPayload(DataItemIntPayload {
                            type_: EnumsDataItemType::Int,
                            value: block_ids.to_wire(falling.state) as i32,
                        }),
                    },
                    float(actor_data_ids::RESERVED_053, body.width as f32),
                    float(actor_data_ids::RESERVED_054, body.height as f32),
                ],
            },
            ..Default::default()
        }));
    }
    let (stack, owner, is_from_fishing) = item?;
    let item = crate::server::game::item_descriptor(&stack.0, items, block_ids)?;
    Some(McpePacket::from(AddItemActorPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        item,
        position: wire_vec(wire_position),
        velocity: wire_vec(velocity),
        entity_data: SynchedActorDataCopyableDataList {
            data: vec![DataItemEntry {
                id: actor_data_ids::OWNER,
                payload: DataItemEntryPayload::DataItemInt64Payload(DataItemInt64Payload {
                    type_: EnumsDataItemType::Int64,
                    value: owner.0,
                }),
            }],
        },
        is_from_fishing,
    }))
}

/// System: keep every non-player actor spawned on exactly the clients in
/// its send range (`entity::send_range`), and stream its movement to them.
///
/// New viewers get the spawn packet (`AddItemActor` for items, `AddActor`
/// for falling blocks, evocation fangs and experience orbs), players out of range get
/// `RemoveActor` a tick later, and existing viewers get
/// `MoveActorAbsolute` + `SetActorMotion` when the position or velocity
/// changed and `ActorEvent(UpdateStackSize)` (event 69) when a merge or
/// partial pickup changed an item's count. Experience orbs move like mobs
/// instead (`MoveActorDelta` at their bandwidth cadence:
/// `mob::net::network::replicate_movement`). A viewer whose full queue had no
/// room for an update is told the whole state once it has.
#[allow(clippy::type_complexity)]
pub fn sync_actor_viewers(
    sessions: Query<(Entity, &PlayerSession, Option<&Position>)>,
    items: Res<ItemRegistryResource>,
    config: Res<crate::server::game::types::ServerConfigResource>,
    tick: Res<crate::ecs::resources::TickCounter>,
    mut actors: Query<
        (
            &RuntimeId,
            &Position,
            &Velocity,
            &OnGround,
            &PhysicsBody,
            &mut ActorViewers,
            Option<&ItemEntityStack>,
            (Option<&ItemOwner>, Has<Caught>),
            Option<&FallingBlock>,
            Option<(
                &crate::entity::xp_orb::XpOrb,
                &crate::entity::components::Rotation,
                &mut crate::entity::mob::net::network::MobNetState,
                Option<&crate::entity::mob::components::BandwidthOptimization>,
            )>,
            // One of the two, not any actor with a rotation and actor data: vehicles and
            // projectiles have those as well, and are sent as what they are.
            Option<(
                AnyOf<(
                    &crate::entity::evocation_fang::EvocationFang,
                    &crate::entity::guardian_ghost::GuardianGhost,
                )>,
                &crate::entity::components::Rotation,
                &crate::entity::EntityMetadata,
            )>,
        ),
        // Mobs replicate through `entity::mob::net::network::sync_mob_viewers`.
        Without<crate::entity::components::Mob>,
    >,
    mut candidates: Local<Candidates>,
) {
    use crate::entity::mob::net::network::{Movement, replicate_movement};
    candidates.update(
        sessions
            .iter()
            .filter_map(|(entity, _, position)| Some((entity, position?.0))),
    );
    let eye = |viewer: Entity| {
        sessions
            .get(viewer)
            .ok()
            .and_then(|(_, _, position)| position.map(|position| position.0))
    };
    let session_of = |viewer: Entity| sessions.get(viewer).ok().map(|(_, session, _)| session);
    let share = |viewer: Entity, packet: &SharedPacket| {
        session_of(viewer).is_some_and(|session| session.share(packet))
    };
    let share_all = |viewer: Entity, packets: &[SharedPacket]| {
        session_of(viewer).is_some_and(|session| session.share_all(packets))
    };
    // For those who missed something: only when it takes no room others need.
    let catch_up = |viewer: Entity, packets: &[SharedPacket]| {
        session_of(viewer).is_some_and(|session| {
            session.has_room_for(packets.len()) && session.share_all(packets)
        })
    };
    for (
        runtime_id,
        position,
        velocity,
        on_ground,
        body,
        mut viewers,
        stack,
        (owner, caught),
        falling,
        orb,
        fang,
    ) in actors.iter_mut()
    {
        let desired = candidates.in_range_of(position.0, None);
        let wire_position = position.0 + glam::DVec3::new(0.0, body.network_y_offset, 0.0);

        let changes = ViewerChanges::update(&mut viewers, desired, &candidates);
        if !changes.gone.is_empty() {
            let remove = SharedPacket::new(build_remove_actor_packet(runtime_id.0));
            for viewer in &changes.gone {
                share(*viewer, &remove);
            }
        }

        // Experience orbs: the shown spawn state, then mob-like movement.
        if let Some((xp, rotation, mut net, bandwidth)) = orb {
            net.forget(changes.lost());
            net.catch_up(runtime_id.0, &viewers.viewers, catch_up);
            let mut movers = viewers.viewers.clone();
            let spawn_tick = net.in_spawn_tick();
            if !changes.fresh.is_empty() {
                let (shown_position, shown_velocity, shown_rotation) =
                    net.shown(wire_position, velocity.0, *rotation);
                let spawn = SharedPacket::new(crate::entity::xp_orb::add_actor_packet(
                    runtime_id.0,
                    shown_position,
                    shown_velocity,
                    &shown_rotation,
                    xp,
                ));
                for viewer in changes.fresh {
                    if share(viewer, &spawn) {
                        viewers.viewers.push(viewer);
                        if spawn_tick {
                            movers.push(viewer);
                        }
                    }
                }
            }
            net.end_spawn_tick();
            movers.retain(|viewer| !net.is_behind(*viewer));
            let mut missed = Vec::new();
            replicate_movement(
                &mut net,
                &Movement::new(
                    runtime_id.0,
                    wire_position,
                    rotation,
                    on_ground.0,
                    velocity.0,
                ),
                bandwidth,
                &movers,
                tick.current,
                eye,
                |viewer, packet| {
                    if !share(viewer, packet) {
                        missed.push(viewer);
                    }
                },
            );
            net.missed_by(missed);
            continue;
        }

        let moved = position.0.distance_squared(viewers.last_position) > ACTOR_MOVE_EPSILON_SQ;
        let accelerated = velocity.0 != viewers.last_velocity;
        let count = stack.map_or(0, |s| s.0.count);
        let resized = stack.is_some() && count != viewers.last_stack_size;
        // The packets that tell what changed, or all there is to tell.
        let told = |moved: bool, accelerated: bool, resized: bool| -> Vec<SharedPacket> {
            let rid = ActorRuntimeId {
                actor_runtime_id: runtime_id.0 as u64,
            };
            let move_packet = moved.then(|| {
                McpePacket::from(MoveActorAbsolutePacket {
                    move_data: MoveActorAbsoluteData {
                        actor_runtime_id: rid.clone(),
                        header: if on_ground.0 { MOVE_ACTOR_ON_GROUND } else { 0 },
                        position: wire_vec(wire_position),
                        rotation_x: 0,
                        rotation_y: 0,
                        rotation_y_head: 0,
                    },
                })
            });
            let motion_packet = accelerated.then(|| {
                McpePacket::from(SetActorMotionPacket {
                    target_runtime_id: rid.clone(),
                    motion: wire_vec(velocity.0),
                    tick: PlayerInputTick { inputtick: 0 },
                })
            });
            let size_packet = resized.then(|| {
                McpePacket::from(ActorEventPacket {
                    target_runtime_id: rid.clone(),
                    event_id: EnumsActorEvent::UpdateStackSize,
                    data: i32::from(count),
                    fire_at_position: None,
                })
            });
            [move_packet, motion_packet, size_packet]
                .into_iter()
                .flatten()
                .map(SharedPacket::new)
                .collect()
        };
        let ActorViewers {
            viewers: seen_by,
            behind,
            ..
        } = &mut *viewers;
        behind.retain(|viewer| seen_by.contains(viewer));
        if (moved || accelerated || resized) && !seen_by.is_empty() {
            let changed = told(moved, accelerated, resized);
            for viewer in seen_by {
                if !behind.contains(viewer) && !share_all(*viewer, &changed) {
                    behind.push(*viewer);
                }
            }
        }
        if !behind.is_empty() {
            let whole = told(true, true, stack.is_some());
            behind.retain(|viewer| !catch_up(*viewer, &whole));
        }

        if !changes.fresh.is_empty()
            && let Some(spawn) = fang
                .map(|((_, ghost), rotation, metadata)| {
                    let packet = if ghost.is_some() {
                        crate::entity::guardian_ghost::add_actor_packet
                    } else {
                        crate::entity::evocation_fang::add_actor_packet
                    };
                    McpePacket::from(packet(runtime_id.0, wire_position, rotation, metadata))
                })
                .or_else(|| {
                    actor_spawn_packet(
                        runtime_id.0,
                        wire_position,
                        velocity.0,
                        stack
                            .zip(owner)
                            .map(|(stack, owner)| (stack, owner, caught)),
                        falling,
                        body,
                        &items.0,
                        config.0.block_network_ids,
                    )
                })
        {
            let spawn = SharedPacket::new(spawn);
            for viewer in changes.fresh {
                if share(viewer, &spawn) {
                    viewers.viewers.push(viewer);
                }
            }
        }

        if moved {
            viewers.last_position = position.0;
        }
        if accelerated {
            viewers.last_velocity = velocity.0;
        }
        if resized {
            viewers.last_stack_size = count;
        }
    }
}

#[cfg(test)]
mod actor_viewer_tests {
    use super::*;
    use crate::entity::spawn_item_drop;
    use crate::world::ChunkManager;
    use crate::world::ecs::{ChunkData, ChunkPosition};
    use glam::DVec3;
    use jolyne::valentine::McpePacketData;
    use std::sync::Arc;

    fn setup() -> (World, Entity, Entity, crate::network::outbound::Receiver) {
        let mut world = World::new();
        let mut items = crate::registry::ItemRegistry::new();
        items.load_vanilla();
        world.insert_resource(ItemRegistryResource(Arc::new(items)));
        world.insert_resource(crate::server::game::types::ServerConfigResource(
            Default::default(),
        ));
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        let chunk = world
            .spawn(ChunkData::new(crate::world::chunk::Chunk::new(0, 0)))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        world.insert_resource(crate::ecs::resources::TickCounter::default());
        let (tx, rx) = crate::network::outbound::channel(64);
        // A viewer in the send range of everything in chunk (0, 0).
        let player = world
            .spawn((
                PlayerSession::new(1, "viewer".into(), None, None, tx),
                Position(DVec3::new(8.5, 65.62, 8.5)),
            ))
            .id();
        let mut viewers = ChunkViewers::default();
        viewers.insert(player);
        world.entity_mut(chunk).insert(viewers);
        (world, chunk, player, rx)
    }

    fn sync(world: &mut World) {
        let mut schedule = Schedule::default();
        schedule.add_systems(sync_actor_viewers);
        schedule.run(world);
    }

    fn drain(rx: &mut crate::network::outbound::Receiver) -> Vec<McpePacketData> {
        std::iter::from_fn(|| rx.try_recv().ok().map(|p| p.data)).collect()
    }

    #[test]
    fn falling_blocks_spawn_as_falling_block_actors_with_their_state() {
        let (mut world, _, _, mut rx) = setup();
        let sand = crate::registry::BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:sand")
            .unwrap();
        world.spawn((
            FallingBlock { state: sand },
            Position(DVec3::new(4.5, 70.0, 4.5)),
            Velocity::default(),
            OnGround(false),
            PhysicsBody::FALLING_BLOCK,
            RuntimeId(7),
            ActorViewers::default(),
        ));
        sync(&mut world);
        let packets = drain(&mut rx);
        let [McpePacketData::AddActorPacket(add)] = packets.as_slice() else {
            panic!("expected AddActor, got {packets:?}");
        };
        assert_eq!(&*add.actor_type, "minecraft:falling_block");
        assert_eq!(add.position.y, 70.49);
        assert!(add.actor_data.data.iter().any(|entry| entry.id == 2
            && matches!(&entry.payload,
                jolyne::valentine::types::DataItemEntryPayload::DataItemIntPayload(v)
                    if v.value == crate::registry::block::BlockNetworkIds::Hashed.to_wire(sand) as i32)));
    }

    #[test]
    fn rejected_spawn_is_not_recorded_as_visible_and_reconciles_after_backpressure() {
        let (mut world, _, player, mut rx) = setup();
        let session = world.get::<PlayerSession>(player).unwrap();
        let filler =
            McpePacket::from(jolyne::valentine::ChunkRadiusUpdatedPacket { chunk_radius: 1 });
        while session.send(filler.clone()) {}
        let sand = crate::registry::BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:sand")
            .unwrap();
        let actor = world
            .spawn((
                FallingBlock { state: sand },
                Position(DVec3::new(4.5, 70.0, 4.5)),
                Velocity::default(),
                OnGround(false),
                PhysicsBody::FALLING_BLOCK,
                RuntimeId(7),
                ActorViewers::default(),
            ))
            .id();
        sync(&mut world);
        assert!(
            world.get::<ActorViewers>(actor).unwrap().viewers.is_empty(),
            "a rejected AddActor must not make an actor visible"
        );
        drain(&mut rx);
        sync(&mut world);
        let packets = drain(&mut rx);
        let [McpePacketData::AddActorPacket(add)] = packets.as_slice() else {
            panic!("expected deferred AddActor, got {packets:?}");
        };
        assert_eq!(add.target_runtime_id.actor_runtime_id, 7);
        assert_eq!(world.get::<ActorViewers>(actor).unwrap().viewers, [player]);
        sync(&mut world);
        assert!(drain(&mut rx).is_empty(), "accepted spawn must not repeat");
    }

    fn fill(world: &World, player: Entity) {
        let filler =
            McpePacket::from(jolyne::valentine::ChunkRadiusUpdatedPacket { chunk_radius: 1 });
        while world
            .get::<PlayerSession>(player)
            .unwrap()
            .send(filler.clone())
        {}
    }

    /// An item that came to rest, or grew, while a viewer's queue was full is where and what
    /// it is for that viewer once there is room, and is told once.
    #[test]
    fn an_item_that_moved_past_a_full_queue_catches_up() {
        let (mut world, _, player, mut rx) = setup();
        let stack = crate::item::test_support::stack("minecraft:dirt", 2);
        let item = spawn_item_drop(&mut world, DVec3::new(4.5, 64.0, 4.5), stack, None).unwrap();
        sync(&mut world);
        drain(&mut rx);

        fill(&world, player);
        world.get_mut::<Position>(item).unwrap().0.y = 60.0;
        world.get_mut::<ItemEntityStack>(item).unwrap().0.count = 5;
        sync(&mut world);
        drain(&mut rx);
        sync(&mut world);
        let packets = drain(&mut rx);
        assert!(packets.iter().any(|p| matches!(p,
            McpePacketData::MoveActorAbsolutePacket(m) if m.move_data.position.y == 60.125)));
        assert!(packets.iter().any(|p| matches!(p,
            McpePacketData::ActorEventPacket(e) if e.data == 5)));
        sync(&mut world);
        assert!(drain(&mut rx).is_empty(), "told once");
    }

    /// Blocks that changed while a viewer's queue was full reach it as they are later, with
    /// the block's actor; those of a chunk it no longer sees do not.
    #[test]
    fn a_full_queue_leaves_no_ghost_block() {
        let (mut world, chunk, player, mut rx) = setup();
        let mut schedule = Schedule::default();
        schedule.add_systems((broadcast_block_updates, send_owed_blocks).chain());
        world.init_resource::<bevy_ecs::message::Messages<BlockBroadcastEvent>>();
        let state = |name: &str| {
            let blocks = crate::registry::BlockRegistry::vanilla();
            blocks.default_state_id_by_name(name).unwrap()
        };
        let change = |world: &mut World, x: i32, name: &str| {
            let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
            data.inner.set_block(x as u8, 5, 3, state(name));
            world.write_message(BlockBroadcastEvent {
                chunk_entity: chunk,
                block_pos: IVec3::new(x, 5, 3),
                layer: 0,
                flags: BlockBroadcastEvent::FLAGS,
            });
        };
        let blocks = |packets: Vec<McpePacketData>| -> Vec<(i32, u32)> {
            let changed = packets.into_iter().filter_map(|packet| match packet {
                McpePacketData::UpdateSubChunkBlocksPacket(update) => Some(update.blocks_changed),
                _ => None,
            });
            changed
                .flat_map(|changed| changed.blocks_changed_standards)
                .map(|block| (block.pos.x, block.runtime_id))
                .collect()
        };
        let wire =
            |name: &str| crate::registry::block::BlockNetworkIds::Hashed.to_wire(state(name));

        fill(&world, player);
        change(&mut world, 1, "minecraft:stone");
        change(&mut world, 2, "minecraft:stone");
        let at = IVec3::new(1, 5, 3);
        let actor = crate::world::block_entity::BlockEntity::generated(
            at.to_array(),
            "Chest",
            &[],
            None,
            None,
        );
        let sent = crate::server::game::block_actors::data_packet(at, &actor);
        assert!(!world.get::<PlayerSession>(player).unwrap().send(sent));
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block_entity(actor);
        schedule.run(&mut world);
        // One changes again before there is room.
        change(&mut world, 2, "minecraft:dirt");
        schedule.run(&mut world);
        assert_eq!(blocks(drain(&mut rx)), []);
        schedule.run(&mut world);
        let told = [(1, wire("minecraft:stone")), (2, wire("minecraft:dirt"))];
        let packets = drain(&mut rx);
        assert!(matches!(packets.last(),
            Some(McpePacketData::BlockActorDataPacket(chest)) if chest.block_position.x == 1));
        assert_eq!(blocks(packets), told);
        schedule.run(&mut world);
        assert!(drain(&mut rx).is_empty(), "told once");
        assert_eq!(
            world
                .get::<PlayerSession>(player)
                .unwrap()
                .packets_dropped(),
            1,
            "the filler"
        );

        // Out of its view they are forgotten, though the queue is still full: the chunk
        // comes whole when the player sees it again.
        fill(&world, player);
        change(&mut world, 1, "minecraft:dirt");
        schedule.run(&mut world);
        world.get_mut::<ChunkViewers>(chunk).unwrap().remove(player);
        schedule.run(&mut world);
        world.get_mut::<ChunkViewers>(chunk).unwrap().insert(player);
        drain(&mut rx);
        schedule.run(&mut world);
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn items_spawn_move_resize_and_leave_the_send_range() {
        let (mut world, _, player, mut rx) = setup();
        let item = spawn_item_drop(
            &mut world,
            DVec3::new(4.5, 64.0, 4.5),
            crate::item::test_support::stack("minecraft:dirt", 2),
            None,
        )
        .unwrap();
        sync(&mut world);
        let packets = drain(&mut rx);
        let [McpePacketData::AddItemActorPacket(add)] = packets.as_slice() else {
            panic!("expected one AddItemActor, got {packets:?}");
        };
        assert_eq!(add.item.stacksize, 2);
        assert_eq!(add.position.y, 64.125, "wire position is the box centre");
        assert_eq!(add.velocity.y, 0.2);

        sync(&mut world);
        assert!(drain(&mut rx).is_empty(), "nothing changed, nothing sent");

        world.get_mut::<Position>(item).unwrap().0.y = 63.5;
        world.get_mut::<ItemEntityStack>(item).unwrap().0.count = 5;
        sync(&mut world);
        let packets = drain(&mut rx);
        assert!(packets.iter().any(|p| matches!(p,
            McpePacketData::MoveActorAbsolutePacket(m) if m.move_data.position.y == 63.625)));
        assert!(packets.iter().any(|p| matches!(p,
            McpePacketData::ActorEventPacket(e)
                if e.event_id == EnumsActorEvent::UpdateStackSize && e.data == 5)));

        // Five chunks east is out of range: removed a tick later.
        world.get_mut::<Position>(player).unwrap().0.x = 88.5;
        sync(&mut world);
        assert!(drain(&mut rx).is_empty(), "removed one tick after leaving");
        sync(&mut world);
        assert!(matches!(
            drain(&mut rx).as_slice(),
            [McpePacketData::RemoveActorPacket(_)]
        ));

        world.get_mut::<Position>(player).unwrap().0.x = 72.5;
        sync(&mut world);
        assert!(matches!(
            drain(&mut rx).as_slice(),
            [McpePacketData::AddItemActorPacket(_)]
        ));
        world.despawn(item);
        assert!(matches!(
            drain(&mut rx).as_slice(),
            [McpePacketData::RemoveActorPacket(_)]
        ));
    }
}

// =============================================================================
// Arm swings
// =============================================================================

/// The other players who see `player`: those within a chunk of it (the
/// range client actions such as swings and emotes are relayed to).
pub(crate) fn players_seeing(world: &World, player: Entity) -> Vec<Entity> {
    let Some(position) = world.get::<Position>(player) else {
        return Vec::new();
    };
    let chunk = (
        (position.0.x.floor() as i32) >> 4,
        (position.0.z.floor() as i32) >> 4,
    );
    let Some(grid) = world.get_resource::<EntityGrid>() else {
        return Vec::new();
    };
    grid.get_neighbors(chunk, 1)
        .into_iter()
        .filter(|viewer| *viewer != player)
        .collect()
}

/// The longest swing source that is relayed (ours); the protocol's own have up
/// to nine letters.
const MAX_SWING_SOURCE_BYTES: usize = 64;

/// Relay a player's arm swing (`Animate` with the swing action) to the
/// players around them and raise the `on-player-swing` plugin event.
///
/// The client sends `Animate(Swing)` for its own swings; the server forwards
/// it to the other players that can see the swinger. Packets for another actor,
/// with a non-swing action or an endless source are ignored: clients do not
/// send those.
pub fn relay_player_swing(
    world: &mut World,
    player: Entity,
    packet: &jolyne::valentine::AnimatePacket,
) {
    use jolyne::valentine::types::EnumsAnimatePacketPayloadAction;
    if packet.action != EnumsAnimatePacketPayloadAction::Swing {
        tracing::debug!(action = ?packet.action, "Ignoring non-swing Animate from client");
        return;
    }
    let source = packet.swing_source.as_deref().map_or(0, str::len);
    if source > MAX_SWING_SOURCE_BYTES {
        tracing::debug!(player = ?player, source, "Ignoring Animate with a long source");
        return;
    }
    let Some(runtime_id) = world.get::<RuntimeEntityId>(player).map(|rid| rid.0) else {
        return;
    };
    if packet.target_actor_runtime_id.actor_runtime_id != runtime_id as u64 {
        tracing::debug!(player = ?player, "Ignoring Animate for another actor");
        return;
    }
    if let Some(mut events) = world.get_resource_mut::<crate::ecs::events::EventBuffer>() {
        events.push(crate::ecs::events::ServerEvent::PlayerSwing { entity: player });
    }
    let relay = SharedPacket::new(jolyne::valentine::AnimatePacket {
        action: EnumsAnimatePacketPayloadAction::Swing,
        target_actor_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        data: packet.data,
        swing_source: packet.swing_source.clone(),
        hand: packet.hand,
    });
    for viewer in players_seeing(world, player) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.share(&relay);
        }
    }
}

#[cfg(test)]
mod swing_tests {
    use super::*;
    use crate::ecs::events::{EventBuffer, ServerEvent};
    use glam::DVec3;
    use jolyne::valentine::types::EnumsAnimatePacketPayloadAction;
    use jolyne::valentine::{AnimatePacket, McpePacketData};

    fn player(
        world: &mut World,
        runtime_id: i64,
        x: f64,
    ) -> (Entity, crate::network::outbound::Receiver) {
        let (tx, rx) = crate::network::outbound::channel(8);
        let position = Position(DVec3::new(x, 64.0, 0.0));
        let entity = world
            .spawn((
                RuntimeEntityId(runtime_id),
                position,
                SpatialChunk::from_position(&position),
                PlayerSession::new(runtime_id as u64, "p".into(), None, None, tx),
            ))
            .id();
        (entity, rx)
    }

    fn swing(target: i64, action: EnumsAnimatePacketPayloadAction) -> AnimatePacket {
        AnimatePacket {
            action,
            target_actor_runtime_id: ActorRuntimeId {
                actor_runtime_id: target as u64,
            },
            data: 0.0,
            swing_source: Some("attack".into()),
            hand: jolyne::valentine::types::EnumsHandSlot::Mainhand,
        }
    }

    #[test]
    fn swings_reach_nearby_players_and_fire_the_plugin_event() {
        let mut world = World::new();
        world.insert_resource(EntityGrid::default());
        world.insert_resource(EventBuffer::default());
        let (swinger, mut own) = player(&mut world, 1, 0.5);
        let (_near, mut near) = player(&mut world, 2, 20.5);
        let (_far, mut far) = player(&mut world, 3, 200.5);

        relay_player_swing(
            &mut world,
            swinger,
            &swing(1, EnumsAnimatePacketPayloadAction::Swing),
        );

        let McpePacketData::AnimatePacket(relayed) = near.try_recv().unwrap().data else {
            panic!("nearby player sees the swing");
        };
        assert_eq!(relayed.target_actor_runtime_id.actor_runtime_id, 1);
        assert_eq!(relayed.action, EnumsAnimatePacketPayloadAction::Swing);
        assert!(own.try_recv().is_err(), "not echoed to the swinger");
        assert!(far.try_recv().is_err(), "out of range");
        assert!(matches!(
            world.resource_mut::<EventBuffer>().drain().as_slice(),
            [ServerEvent::PlayerSwing { entity }] if *entity == swinger
        ));
    }

    #[test]
    fn forged_or_non_swing_animations_are_ignored() {
        let mut world = World::new();
        world.insert_resource(EntityGrid::default());
        world.insert_resource(EventBuffer::default());
        let (swinger, _own) = player(&mut world, 1, 0.5);
        let (_near, mut near) = player(&mut world, 2, 2.5);
        relay_player_swing(
            &mut world,
            swinger,
            &swing(2, EnumsAnimatePacketPayloadAction::Swing),
        );
        relay_player_swing(
            &mut world,
            swinger,
            &swing(1, EnumsAnimatePacketPayloadAction::CriticalHit),
        );
        let mut long = swing(1, EnumsAnimatePacketPayloadAction::Swing);
        long.swing_source = Some("x".repeat(MAX_SWING_SOURCE_BYTES + 1).as_str().into());
        relay_player_swing(&mut world, swinger, &long);
        assert!(near.try_recv().is_err());
        assert!(world.resource_mut::<EventBuffer>().drain().is_empty());
    }
}
