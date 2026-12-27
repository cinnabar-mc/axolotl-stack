//! Client view of mobs and projectiles: spawn, state replication and
//! movement. Experience orbs move on the wire the same way
//! ([`replicate_movement`], called from `server::broadcast`).
//!
//! Viewers are the players in send range of the mob (`entity::send_range`:
//! within a 17-square chunk circle, whatever the view distance). A new viewer
//! gets one `AddActor` carrying the full metadata, synced properties and
//! attributes; in the tick the mob spawned it carries the position, velocity
//! and rotation the mob spawned with, and the tick's movement follows it.
//! Existing viewers get, per tick and only for what changed: `SetActorData`
//! (coalesced dirty metadata keys plus the property snapshot),
//! `UpdateAttributes`, the equipment slots that changed, `MoveActorDelta`
//! when movement is significant and `SetActorMotion` when velocity changed
//! enough (thresholds in [`constants`]); a new viewer of a mob with equipment
//! also gets its equipment after the `AddActor` (`mob::gear::replicate`). A
//! viewer out of range gets `RemoveActor` one tick later.
//!
//! What changed is sent once. A viewer whose full queue had no room for it is
//! remembered (`MobNetState::behind`) and told the mob's whole state when it
//! has some; the others are not told again.
//!
//! Movement follows BDS 1.26.51 (`docs/quirks/bds.md`, "Entities / movement
//! replication"). One movement state per mob is "last sent": a
//! `MoveActorDelta` is due when the mob moved or turned enough since it, or
//! its ground contact changed, and carries the axes and rotation bytes that
//! differ from it. Each viewer gets a due update only when the mob's
//! [`BandwidthOptimization`] allows: at least `dropped ticks` since the last
//! one it got, from its distance (eye to the mob's position), with the values
//! in force for whether the mob moved in the previous tick; a change of
//! ground contact, and a viewer's first update, go at once. The delta's
//! `ticks` is those dropped ticks, 0 on a ground change. The last-sent state
//! moves on only when at least one viewer got the update, so a far viewer
//! keeps a stale axis that changed only between its updates while a nearer
//! viewer got it. Motion packets go to every viewer.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, ActorUniqueId, MoveActorDeltaData, PlayerInputTick, PropertySyncData,
    SynchedActorDataCopyableDataList, Vec2, Vec3,
};
use jolyne::valentine::{
    AddActorPacket, McpePacket, MoveActorDeltaPacket, RemoveActorPacket, SetActorDataPacket,
    SetActorMotionPacket, UpdateAttributesPacket,
};

use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    ActorViewers, OnGround, PhysicsBody, PlayerSession, Position, Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::components::{BandwidthOptimization, BandwidthValues};
use crate::entity::mob::gear::{MobEquipment, replicate};
use crate::entity::mob::{MobKind, constants};
use crate::entity::send_range::{Candidates, ViewerChanges, everywhere};
use crate::entity::vehicle::Vehicle;
use crate::server::game::types::{ItemRegistryResource, ServerConfigResource};

/// The movement state last sent to at least one viewer, shared by all of
/// them, and when each viewer last got a position update.
#[derive(Component, Debug, Default)]
pub struct MobNetState {
    pub position: DVec3,
    /// Rotation bytes: pitch, yaw, head yaw.
    pub rotation: [u8; 3],
    pub on_ground: bool,
    pub velocity: DVec3,
    pub metadata_revision: u64,
    pub properties_revision: u64,
    pub attributes_revision: u64,
    /// The tick each viewer last got a `MoveActorDelta`.
    deliveries: Vec<(Entity, u64)>,
    /// The state the mob spawned with, until the sync of its spawn tick.
    spawned: Option<SpawnState>,
    /// Where the actor was at the previous sync.
    previous: Option<DVec3>,
    /// It moved between the two syncs before this one: the `is_moving` its
    /// bandwidth values are picked by.
    moving: bool,
    /// It teleported this tick: the next update goes to every viewer at
    /// once, with `force_move`.
    teleported: bool,
    /// The viewers whose clients predicted it at the last sync, who were not
    /// told of its moves.
    predicting: Vec<Entity>,
    /// One of them stopped: the next update goes to every viewer at once and
    /// says everything, whatever changed since the last one.
    whole: bool,
    /// The viewers that missed an update, until they are told the whole state.
    behind: Vec<Entity>,
}

/// What a mob's `AddActor` carries in the tick it spawned.
#[derive(Debug, Clone, Copy)]
struct SpawnState {
    position: DVec3,
    velocity: DVec3,
    rotation: Rotation,
}

impl MobNetState {
    /// The state of a mob that has just spawned: its first viewers see it
    /// as it was before this tick's move, and its first updates are
    /// measured from there.
    pub fn spawned(position: DVec3, velocity: DVec3, rotation: Rotation, on_ground: bool) -> Self {
        Self {
            position,
            rotation: rotation_bytes(&rotation),
            on_ground,
            velocity,
            spawned: Some(SpawnState {
                position,
                velocity,
                rotation,
            }),
            previous: Some(position),
            ..Self::default()
        }
    }

    /// No motion counts as sent yet, whatever the `AddActor` shows: the
    /// first `SetActorMotion` follows once the velocity is 0.2 from zero (a
    /// BDS 1.26.51 orb summoned at 0.12 upward got its first one only when
    /// falling at 0.225, though 0.31 from the `AddActor` velocity before).
    pub fn motion_unsent(mut self) -> Self {
        self.velocity = DVec3::ZERO;
        self
    }

    /// The state an `AddActor` sent this tick shows (position, velocity,
    /// rotation): in the spawn tick the one the actor spawned with.
    pub fn shown(
        &self,
        position: DVec3,
        velocity: DVec3,
        rotation: Rotation,
    ) -> (DVec3, DVec3, Rotation) {
        self.spawned
            .map_or((position, velocity, rotation), |spawn| {
                (spawn.position, spawn.velocity, spawn.rotation)
            })
    }

    /// This is the sync of the tick the actor spawned in: its `AddActor`
    /// shows the spawn state and its first move follows at once.
    pub fn in_spawn_tick(&self) -> bool {
        self.spawned.is_some()
    }

    /// The actor teleported: its next `MoveActorDelta` goes to every viewer
    /// at once with `force_move` (BDS 1.26.51 enderman teleports).
    pub fn teleported(&mut self) {
        self.teleported = true;
    }

    /// `predicting` are the viewers whose clients predict the actor now,
    /// `told` the others. One that predicted it until now still has it where
    /// its own prediction left it.
    fn predicted_by(&mut self, predicting: Vec<Entity>, told: &[Entity]) {
        self.whole |= self.predicting.iter().any(|viewer| told.contains(viewer));
        self.predicting = predicting;
    }

    /// The spawn tick's sync is done.
    pub fn end_spawn_tick(&mut self) {
        self.spawned = None;
    }

    /// Whether the actor moved in the previous tick (BDS's `is_moving` as
    /// its bandwidth values see it), remembering where it is now for the
    /// next tick.
    fn advance(&mut self, position: DVec3) -> bool {
        let moving = self.moving;
        self.moving = self.previous.is_some_and(|previous| previous != position);
        self.previous = Some(position);
        moving
    }

    fn last_delivery(&self, viewer: Entity) -> Option<u64> {
        self.deliveries
            .iter()
            .find_map(|(entity, tick)| (*entity == viewer).then_some(*tick))
    }

    fn record_delivery(&mut self, viewer: Entity, tick: u64) {
        match self
            .deliveries
            .iter_mut()
            .find(|(entity, _)| *entity == viewer)
        {
            Some(entry) => entry.1 = tick,
            None => self.deliveries.push((viewer, tick)),
        }
    }

    /// Forget viewers that no longer see the actor (a new viewer, or a later
    /// entity with a reused id, starts afresh).
    pub fn forget<'a>(&mut self, lost: impl IntoIterator<Item = &'a Entity>) {
        for lost in lost {
            self.deliveries.retain(|(viewer, _)| viewer != lost);
        }
    }

    /// `viewers` missed an update.
    fn missed_by(&mut self, viewers: Vec<Entity>) {
        for viewer in viewers {
            if !self.behind.contains(&viewer) {
                self.behind.push(viewer);
            }
        }
    }

    /// The movement state last sent, all of it: what the next changes start from.
    fn whole_movement(&self, runtime_id: &ActorRuntimeId) -> [McpePacket; 2] {
        let [pitch, yaw, head_yaw] = self.rotation.map(|byte| Some(byte as i8));
        let place = wire(self.position);
        [
            McpePacket::from(MoveActorDeltaPacket {
                move_data: MoveActorDeltaData {
                    actor_runtime_id: runtime_id.clone(),
                    new_position_x: Some(place.x),
                    new_position_y: Some(place.y),
                    new_position_z: Some(place.z),
                    rotation_x: pitch,
                    rotation_y: yaw,
                    rotation_y_head: head_yaw,
                    is_on_ground: self.on_ground,
                    ..Default::default()
                },
            }),
            McpePacket::from(SetActorMotionPacket {
                target_runtime_id: runtime_id.clone(),
                motion: wire(self.velocity),
                tick: PlayerInputTick { inputtick: 0 },
            }),
        ]
    }
}

/// Snapshot `mob`'s current position, velocity and rotation as its spawn
/// state (see [`MobNetState::spawned`]), with `reported_on_ground` as its
/// ground contact, or its own when `None`.
pub fn record_spawn_state(world: &mut World, mob: Entity, reported_on_ground: Option<bool>) {
    // As clients see it: a vehicle's middle, not its feet.
    let rise = world
        .get::<PhysicsBody>(mob)
        .map_or(0.0, |body| body.network_y_offset);
    let Some(state) = (|| {
        Some(MobNetState::spawned(
            world.get::<Position>(mob)?.0 + DVec3::Y * rise,
            world.get::<Velocity>(mob)?.0,
            *world.get::<Rotation>(mob)?,
            reported_on_ground.or_else(|| world.get::<OnGround>(mob).map(|ground| ground.0))?,
        ))
    })() else {
        return;
    };
    world.entity_mut(mob).insert(state);
}

/// Degrees to the protocol's 1/256-turn rotation byte: the angle in
/// 1/256 turns, truncated toward zero, wrapped into a byte (BDS 1.26.51:
/// pitch -53.136 is 219 and yaw 29.491 is 20 in its `MoveActorDelta`).
pub fn rotation_byte(degrees: f32) -> u8 {
    (degrees * (256.0 / 360.0)) as i32 as u8
}

/// Degrees cut to whole 1/256 turns, truncated toward zero, as an
/// `AddActor` carries every rotation (BDS 1.26.51: a dispensed arrow at
/// pitch -5.768 and yaw 89.885 is sent as -5.625 and 88.59375, a cow
/// spawned at yaw 33.3 with yaw, head and body yaw 32.34375).
pub fn quantized_degrees(degrees: f32) -> f32 {
    (degrees * (256.0 / 360.0)) as i32 as f32 * (360.0 / 256.0)
}

fn rotation_bytes(rotation: &Rotation) -> [u8; 3] {
    [
        rotation_byte(rotation.pitch),
        rotation_byte(rotation.yaw),
        rotation_byte(rotation.head_yaw),
    ]
}

fn wire(v: DVec3) -> Vec3 {
    Vec3 {
        x: v.x as f32,
        y: v.y as f32,
        z: v.z as f32,
    }
}

fn properties_snapshot(properties: &ActorProperties) -> PropertySyncData {
    let mut data = PropertySyncData::default();
    properties.copy_synced(&mut data);
    data
}

/// The `AddActor` a new viewer receives, its rotation cut to whole rotation
/// bytes. A living mob's head and body yaw are its own; any other actor (a
/// projectile) has head and body yaw 0, as BDS 1.26.51 sends it.
#[allow(clippy::too_many_arguments)]
pub fn add_actor_packet(
    identifier: &str,
    runtime_id: i64,
    position: DVec3,
    velocity: DVec3,
    rotation: &Rotation,
    living: bool,
    metadata: &EntityMetadata,
    properties: &ActorProperties,
    attributes: &ActorAttributes,
) -> AddActorPacket {
    let (head_yaw, body_yaw) = if living {
        (rotation.head_yaw, rotation.yaw)
    } else {
        (0.0, 0.0)
    };
    AddActorPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        actor_type: identifier.into(),
        position: wire(position),
        velocity: wire(velocity),
        rotation: Vec2 {
            x: quantized_degrees(rotation.pitch),
            y: quantized_degrees(rotation.yaw),
        },
        y_head_rotation: quantized_degrees(head_yaw),
        y_body_rotation: quantized_degrees(body_yaw),
        attributes_list: attributes.snapshot().into_entries(),
        actor_data: metadata.snapshot(),
        synched_properties: properties_snapshot(properties),
        actor_links: Vec::new(),
        passenger_block_data: None,
    }
}

/// One actor's movement in this tick, as its viewers are told about it.
#[derive(Debug, Clone, Copy)]
pub struct Movement {
    pub runtime_id: u64,
    /// The position on the wire (the actor's position plus any network
    /// offset).
    pub position: DVec3,
    pub rotation: [u8; 3],
    pub on_ground: bool,
    pub velocity: DVec3,
}

impl Movement {
    pub fn new(
        runtime_id: i64,
        position: DVec3,
        rotation: &Rotation,
        on_ground: bool,
        velocity: DVec3,
    ) -> Self {
        Self {
            runtime_id: runtime_id as u64,
            position,
            rotation: rotation_bytes(rotation),
            on_ground,
            velocity,
        }
    }
}

/// Send `movers` this tick's `MoveActorDelta` and `SetActorMotion` of an
/// actor (see the module docs). `eye` is a viewer's eye position, `send`
/// delivers a packet to a viewer. `bandwidth` is the actor's
/// `conditional_bandwidth_optimization` (`None`: every tick).
pub fn replicate_movement(
    net: &mut MobNetState,
    movement: &Movement,
    bandwidth: Option<&BandwidthOptimization>,
    movers: &[Entity],
    now: u64,
    mut eye: impl FnMut(Entity) -> Option<DVec3>,
    mut send: impl FnMut(Entity, &McpePacket),
) {
    let moving = net.advance(movement.position);
    let values: Option<BandwidthValues> = bandwidth.map(|bandwidth| bandwidth.values(moving));
    let rid = ActorRuntimeId {
        actor_runtime_id: movement.runtime_id,
    };
    let position = movement.position;
    let bytes = movement.rotation;
    // Native significance rule: summed quantised rotation change above
    // 4 degrees or squared movement above 1e-4, plus one settling update
    // when a tiny residual move ends at rest. A change of ground contact
    // alone is not enough (a mob spawned in mid-air leaves the ground
    // with its 1e-5 first move and BDS sends nothing); it only lets a
    // due update past every viewer's cadence.
    let turned_degrees: f32 = bytes
        .iter()
        .zip(net.rotation.iter())
        .map(|(now, then)| f32::from(now.wrapping_sub(*then) as i8).abs() * 360.0 / 256.0)
        .sum();
    let moved_sq = position.distance_squared(net.position);
    let settling = moved_sq > 1.0e-6 && movement.velocity.length_squared() < 1.0e-6;
    let ground_changed = movement.on_ground != net.on_ground;
    let teleported = std::mem::take(&mut net.teleported);
    let whole = std::mem::take(&mut net.whole);
    let at_once = ground_changed || teleported || whole;
    if teleported
        || whole
        || turned_degrees > constants::NET_ROTATION_THRESHOLD
        || moved_sq > constants::NET_POSITION_THRESHOLD_SQ
        || settling
    {
        let axis = |now: f64, then: f64| (whole || now != then).then_some(now as f32);
        let turned = |i: usize| (whole || bytes[i] != net.rotation[i]).then_some(bytes[i] as i8);
        let mut move_data = MoveActorDeltaData {
            actor_runtime_id: rid.clone(),
            new_position_x: axis(position.x, net.position.x),
            new_position_y: axis(position.y, net.position.y),
            new_position_z: axis(position.z, net.position.z),
            rotation_x: turned(0),
            rotation_y: turned(1),
            rotation_y_head: turned(2),
            is_on_ground: movement.on_ground,
            force_move: teleported,
            ..Default::default()
        };
        let mut delivered = false;
        for viewer in movers {
            // A player's position is its eye.
            let dropped = match (values, eye(*viewer)) {
                (Some(values), Some(eye)) => values.dropped_ticks(eye.distance(position)),
                _ => 0,
            };
            let waiting = net
                .last_delivery(*viewer)
                .is_some_and(|last| now.saturating_sub(last) < dropped);
            if waiting && !at_once {
                continue;
            }
            move_data.ticks = if at_once { 0 } else { dropped };
            send(
                *viewer,
                &McpePacket::from(MoveActorDeltaPacket {
                    move_data: move_data.clone(),
                }),
            );
            net.record_delivery(*viewer, now);
            delivered = true;
        }
        if delivered {
            net.position = position;
            net.rotation = bytes;
            net.on_ground = movement.on_ground;
        }
    }
    let stopped = movement.velocity == DVec3::ZERO && net.velocity != DVec3::ZERO;
    if (movement.velocity.distance_squared(net.velocity) > constants::NET_VELOCITY_THRESHOLD_SQ
        || stopped)
        && !movers.is_empty()
    {
        let motion = McpePacket::from(SetActorMotionPacket {
            target_runtime_id: rid,
            motion: wire(movement.velocity),
            tick: PlayerInputTick { inputtick: 0 },
        });
        for viewer in movers {
            send(*viewer, &motion);
        }
        net.velocity = movement.velocity;
    }
}

/// Tell the players around `actor` of it now, if nobody was told yet: it is about
/// to go, in the tick it came. BDS 1.26.51 announces a wind charge thrown at the
/// thrower's own feet before it bursts.
pub(crate) fn announce(world: &mut World, actor: Entity) {
    use crate::entity::send_range::{chunk_of, in_range};
    let entity = world.entity(actor);
    let (
        Some(kind),
        Some(id),
        Some(position),
        Some(velocity),
        Some(rotation),
        Some(metadata),
        Some(properties),
        Some(attributes),
        Some(net),
    ) = (
        entity.get::<MobKind>(),
        entity.get::<RuntimeId>(),
        entity.get::<Position>(),
        entity.get::<Velocity>(),
        entity.get::<Rotation>(),
        entity.get::<EntityMetadata>(),
        entity.get::<ActorProperties>(),
        entity.get::<ActorAttributes>(),
        entity.get::<MobNetState>(),
    )
    else {
        return;
    };
    if entity
        .get::<ActorViewers>()
        .is_none_or(|viewers| !viewers.viewers.is_empty())
    {
        return;
    }
    let (at, velocity, rotation) = net.shown(position.0, velocity.0, *rotation);
    let packet = McpePacket::from(add_actor_packet(
        &kind.0.identifier,
        id.0,
        at,
        velocity,
        &rotation,
        !kind.0.projectile,
        metadata,
        properties,
        attributes,
    ));
    let mut players = world.query::<(Entity, &Position, &PlayerSession)>();
    let told: Vec<Entity> = players
        .iter(world)
        .filter(|(_, eye, _)| in_range(chunk_of(eye.0), chunk_of(at)))
        .filter(|(_, _, session)| session.send(packet.clone()))
        .map(|(player, ..)| player)
        .collect();
    if let Some(mut viewers) = world.get_mut::<ActorViewers>(actor) {
        viewers.viewers = told;
    }
}

/// System: keep every mob spawned on exactly the clients in its send range
/// and replicate what changed this tick.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn sync_mob_viewers(
    sessions: Query<(Entity, &PlayerSession, Option<&Position>)>,
    tick: Res<TickCounter>,
    items: Option<Res<ItemRegistryResource>>,
    config: Option<Res<ServerConfigResource>>,
    links: crate::entity::riding::links::Links,
    drivers: Query<&crate::entity::mob::mounts::steer::Driving>,
    mut mobs: Query<(
        Entity,
        &MobKind,
        &RuntimeId,
        &Position,
        &Rotation,
        &Velocity,
        &OnGround,
        &mut EntityMetadata,
        &ActorProperties,
        &mut ActorAttributes,
        &mut ActorViewers,
        &mut MobNetState,
        Option<&mut MobEquipment>,
        Option<&BandwidthOptimization>,
        (Option<&PhysicsBody>, Option<&Vehicle>),
    )>,
) {
    let block_ids = config
        .as_ref()
        .map_or_else(Default::default, |config| config.0.block_network_ids);
    let now = tick.current;
    let candidates = Candidates::new(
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
    let send = |viewer: Entity, packet: &McpePacket| {
        session_of(viewer).is_some_and(|session| session.send(packet.clone()))
    };
    for (
        mob,
        kind,
        runtime_id,
        position,
        rotation,
        velocity,
        on_ground,
        mut metadata,
        properties,
        mut attributes,
        mut viewers,
        mut net,
        mut gear,
        bandwidth,
        (body, vehicle),
    ) in &mut mobs
    {
        // Clients are told of a vehicle's middle, not its feet.
        let rise = DVec3::Y * body.map_or(0.0, |body| body.network_y_offset);
        let desired = if kind.0.actor_type.is_some_and(everywhere) {
            candidates.all()
        } else {
            candidates.in_range_of(position.0, None)
        };
        let rid = ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        };

        let changes = ViewerChanges::update(&mut viewers, &desired, &candidates);
        if !changes.gone.is_empty() {
            let remove = McpePacket::from(RemoveActorPacket {
                target_actor_id: ActorUniqueId {
                    actor_unique_id: runtime_id.0,
                },
            });
            for viewer in &changes.gone {
                send(*viewer, &remove);
            }
        }
        net.forget(changes.lost());

        // State updates for existing viewers.
        let mut updates: Vec<McpePacket> = Vec::new();
        if metadata.is_dirty() || properties.sync_revision() != net.properties_revision {
            let mut changes = SynchedActorDataCopyableDataList::default();
            metadata.copy_changes(&mut changes);
            updates.push(McpePacket::from(SetActorDataPacket {
                target_runtime_id: rid.clone(),
                actor_data: changes,
                synched_properties: properties_snapshot(properties),
                tick: PlayerInputTick { inputtick: 0 },
            }));
            metadata.mark_clean();
            net.properties_revision = properties.sync_revision();
        }
        // Only the attributes that changed, once per change, with their
        // spawn defaults and modifiers (BDS 1.26.51 effects capture).
        if attributes.is_dirty() {
            updates.push(McpePacket::from(UpdateAttributesPacket {
                target_runtime_id: rid.clone(),
                attribute_list: attributes.take_changes(),
                tick: PlayerInputTick { inputtick: 0 },
            }));
        }
        if let (Some(gear), Some(items)) = (gear.as_mut(), items.as_ref())
            && gear.is_dirty()
        {
            replicate::changed_packets(runtime_id.0, gear, &items.0, block_ids, &mut updates);
        }
        let mut missed = Vec::new();
        net.behind.retain(|viewer| viewers.viewers.contains(viewer));
        for viewer in &viewers.viewers {
            if !net.behind.contains(viewer) && !updates.iter().all(|packet| send(*viewer, packet)) {
                missed.push(*viewer);
            }
        }
        // The whole state instead, for those who missed an earlier one.
        let has_room = |viewer: &Entity| session_of(*viewer).is_some_and(PlayerSession::has_room);
        if net.behind.iter().any(has_room) {
            let mut state = vec![
                McpePacket::from(SetActorDataPacket {
                    target_runtime_id: rid.clone(),
                    actor_data: metadata.snapshot(),
                    synched_properties: properties_snapshot(properties),
                    tick: PlayerInputTick { inputtick: 0 },
                }),
                McpePacket::from(UpdateAttributesPacket {
                    target_runtime_id: rid.clone(),
                    attribute_list: attributes.all_entries(),
                    tick: PlayerInputTick { inputtick: 0 },
                }),
            ];
            if let (Some(gear), Some(items)) = (gear.as_deref(), items.as_ref()) {
                let equipment =
                    replicate::inventory_packets(runtime_id.0, gear, &items.0, block_ids);
                state.extend(equipment);
            }
            let movement = net.whole_movement(&rid);
            let mut behind = std::mem::take(&mut net.behind);
            behind.retain(|viewer| {
                // One that predicts the mob knows better where it is.
                let movement: &[McpePacket] = if net.predicting.contains(viewer) {
                    &[]
                } else {
                    &movement
                };
                let mut packets = state.iter().chain(movement);
                !packets.all(|packet| send(*viewer, packet))
            });
            net.behind = behind;
        }

        // New viewers get the full current state, or in the spawn tick the
        // state the mob spawned with followed by this tick's movement.
        let spawn_tick = net.in_spawn_tick();
        // A client that predicts its mount or steers a boat is only told where
        // it is wrong (`mob::mounts::steer`, `entity::vehicle::steer`), and
        // where the mount is once it stops.
        let pilot = vehicle.and_then(|vehicle| vehicle.pilot);
        let (predicting, mut movers): (Vec<Entity>, Vec<Entity>) =
            viewers.viewers.iter().copied().partition(|viewer| {
                pilot == Some(*viewer)
                    || drivers
                        .get(*viewer)
                        .is_ok_and(|driving| driving.predicts(mob))
            });
        net.predicted_by(predicting, &movers);
        if !changes.fresh.is_empty() {
            let (shown_position, shown_velocity, shown_rotation) =
                net.shown(position.0 + rise, velocity.0, *rotation);
            let mut spawn = add_actor_packet(
                &kind.0.identifier,
                runtime_id.0,
                shown_position,
                shown_velocity,
                &shown_rotation,
                !kind.0.projectile && vehicle.is_none(),
                &metadata,
                properties,
                &attributes,
            );
            spawn.actor_links = links.of(mob);
            let spawn = McpePacket::from(spawn);
            let equipment = gear
                .as_deref()
                .filter(|gear| gear.count() > 0)
                .zip(items.as_ref())
                .map(|(gear, items)| {
                    replicate::inventory_packets(runtime_id.0, gear, &items.0, block_ids)
                });
            for viewer in changes.fresh {
                if let Ok((_, session, _)) = sessions.get(viewer)
                    && session.send(spawn.clone())
                {
                    viewers.viewers.push(viewer);
                    let mut equipment = equipment.iter().flatten();
                    if !equipment.all(|packet| session.send(packet.clone())) {
                        missed.push(viewer);
                    }
                    if spawn_tick {
                        movers.push(viewer);
                    }
                }
            }
        }
        net.end_spawn_tick();

        replicate_movement(
            &mut net,
            &Movement::new(
                runtime_id.0,
                position.0 + rise,
                rotation,
                on_ground.0,
                velocity.0,
            ),
            bandwidth,
            &movers,
            now,
            eye,
            |viewer, packet| {
                if !send(viewer, packet) {
                    missed.push(viewer);
                }
            },
        );
        net.missed_by(missed);
    }
}

#[cfg(test)]
mod tests {
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::valentine::actor_data_i_ds::AIR_SUPPLY;
    use jolyne::valentine::types::DataItemEntryPayload;
    use jolyne::valentine::{ChunkRadiusUpdatedPacket, McpePacketData};
    use tokio::sync::mpsc;

    use super::*;
    use crate::entity::components::Player;
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::server::{GameServer, ServerConfig};

    fn air(packet: &McpePacketData) -> Option<i16> {
        let McpePacketData::SetActorDataPacket(data) = packet else {
            return None;
        };
        let mut entries = data.actor_data.data.iter();
        match &entries.find(|entry| entry.id == AIR_SUPPLY)?.payload {
            DataItemEntryPayload::DataItemShortPayload(air) => Some(air.value),
            payload => panic!("{payload:?}"),
        }
    }

    /// What changed while a viewer's queue was full reaches it once there is room: the
    /// mob's data, attributes and place. A viewer that got it is not told again.
    #[test]
    fn a_viewer_with_a_full_queue_catches_up() {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        let feet = DVec3::new(8.5, 64.0, 8.5);
        let mut viewer = |id: u64| {
            let (tx, rx) = mpsc::channel(16);
            let session = PlayerSession::new(id, format!("viewer{id}"), None, None, tx);
            (world.spawn((Player, Position(feet), session)).id(), rx)
        };
        let ((slow, mut slow_rx), (_, mut quick_rx)) = (viewer(1), viewer(2));
        let cow = spawn_mob(world, "minecraft:cow", feet, 0.0, SpawnCause::Spawned).unwrap();
        let sync = |world: &mut World| world.run_system_once(sync_mob_viewers).unwrap();
        let drain = |rx: &mut mpsc::Receiver<McpePacket>| -> Vec<McpePacketData> {
            std::iter::from_fn(|| Some(rx.try_recv().ok()?.data)).collect()
        };
        sync(world);
        sync(world);
        for rx in [&mut slow_rx, &mut quick_rx] {
            let packets = drain(rx);
            assert!(matches!(packets[0], McpePacketData::AddActorPacket(_)));
        }

        let queue = &world.get::<PlayerSession>(slow).unwrap().outbound_tx;
        let filler = McpePacket::from(ChunkRadiusUpdatedPacket { chunk_radius: 1 });
        while queue.try_send(filler.clone()).is_ok() {}
        let mut mob = world.entity_mut(cow);
        mob.get_mut::<EntityMetadata>()
            .unwrap()
            .set_short(AIR_SUPPLY, 123);
        mob.get_mut::<ActorAttributes>().unwrap().mark_all_changed();
        mob.get_mut::<Position>().unwrap().0.y += 2.0;
        sync(world);
        let told = drain(&mut quick_rx);
        assert_eq!(told.iter().find_map(air), Some(123));
        let missed = drain(&mut slow_rx);
        assert!(
            missed
                .iter()
                .all(|p| matches!(p, McpePacketData::ChunkRadiusUpdatedPacket(_)))
        );

        sync(world);
        let caught_up = drain(&mut slow_rx);
        assert_eq!(caught_up.iter().find_map(air), Some(123));
        let attributes = |packets: &[McpePacketData]| {
            packets.iter().find_map(|packet| match packet {
                McpePacketData::UpdateAttributesPacket(all) => Some(all.attribute_list.clone()),
                _ => None,
            })
        };
        assert!(attributes(&told).is_some());
        assert_eq!(attributes(&caught_up), attributes(&told));
        assert!(caught_up.iter().any(|packet| matches!(packet,
            McpePacketData::MoveActorDeltaPacket(moved)
                if moved.move_data.new_position_y == Some(66.0))));
        assert!(drain(&mut quick_rx).is_empty());

        sync(world);
        assert!(drain(&mut slow_rx).is_empty(), "told once");
    }
}
