//! Where riders sit: every tick, after the mounts moved, each rider is put on
//! its seat, turned with the mount as far as the seat or its own
//! `minecraft:rotation_locked_to_vehicle` locks it, and at rest.
//! Plugins hear of a player's move from here, as its inputs move nothing.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    DataItemEntryPayload, DataItemVec3Payload, EnumsDataItemType, Vec3,
};
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::SeedableRng;
use unastar_rules::molang::eval::evaluate_num;

use super::{MountPlace, Riders, Riding, Seated, falls, mount_of, place_of, riders_of};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{OnGround, PhysicsBody, Player, Position, Rotation, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::death::RewardMolang;
use crate::entity::mob::components::RideableConfig;
use crate::entity::mob::components::riding::Seat;
use crate::entity::player_life::authority::{Judgement, Outcome, Trust};
use crate::entity::systems::physics::contact::BlockContact;
use crate::registry::collision::Aabb;

/// How far a seated player's feet are below its seat. Public BDS 1.26.51
/// captures (JSPrismarine's `ride-horse` and `chest-donkey` exchanges) send a
/// player's seat 1.22001 above the authored one, which is its eyes at the
/// wire's 1.62001 above feet 0.4 below the seat.
const PLAYER_SINK: f64 = 0.4;
/// How far a grown humanoid monster's feet are below its seat, and which those
/// are: BDS 1.26.51 lowers the seat it sends as well
/// (`unastar-data/data/measured/technical/riders.json`). Every other mob, babies
/// of these too, stands on the seat itself. The bogged is from an earlier run
/// and the parched taken to be like it.
const MONSTER_SINK: f64 = 0.5;
const SINKING: [&str; 12] = [
    "minecraft:bogged",
    "minecraft:drowned",
    "minecraft:evocation_illager",
    "minecraft:husk",
    "minecraft:parched",
    "minecraft:piglin",
    "minecraft:pillager",
    "minecraft:skeleton",
    "minecraft:stray",
    "minecraft:vindicator",
    "minecraft:wither_skeleton",
    "minecraft:zombie",
];
/// The turn a seat that locks nothing is sent with: the default of a seat's
/// `lock_rider_rotation`. Public BDS 1.26.51.1 captures (JSPrismarine's) show
/// it for a horse, a donkey, a pig and a minecart, which author none; no
/// capture of ours has a player on a seat.
const NO_LOCK_DEGREES: f32 = 181.0;

/// A rider's seat as actor data carries it (keys 56 to 58): its offset from
/// the mount, to the eyes for a player, how far it may turn, and (keys 59 and
/// 60) how it is turned from the mount's yaw.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SeatData {
    pub offset: [f32; 3],
    pub lock_degrees: Option<f32>,
    /// Key 58: the lock, [`NO_LOCK_DEGREES`] on a seat without one.
    pub shown_degrees: f32,
    pub turn: Option<f32>,
}

impl SeatData {
    /// Key 56.
    pub fn offset_payload(&self) -> DataItemEntryPayload {
        let [x, y, z] = self.offset;
        DataItemEntryPayload::DataItemVec3Payload(DataItemVec3Payload {
            type_: EnumsDataItemType::Vec3,
            value: Vec3 { x, y, z },
        })
    }
}

/// The seat `rider` has on its mount.
fn seat_of(world: &World, rider: Entity) -> Option<Seat> {
    let mount = mount_of(world, rider)?;
    let riders = riders_of(world, mount);
    let index = riders.iter().position(|other| *other == rider)?;
    world
        .get::<RideableConfig>(mount)?
        .seat(index, riders.len())
        .copied()
}

/// How far below its seat a mob that rides has its feet.
fn sink_of(world: &World, rider: Entity) -> f64 {
    let grown = world
        .get::<ActorFlags>(rider)
        .is_none_or(|flags| !flags.get(actor_flags::BABY).unwrap_or(false));
    let sinks = world
        .get::<MobKind>(rider)
        .is_some_and(|kind| SINKING.contains(&&*kind.0.identifier));
    if grown && sinks { MONSTER_SINK } else { 0.0 }
}

/// How `seat` of `mount` turns `rider`, in degrees.
fn turn_of(world: &World, mount: Entity, rider: Entity, seat: &Seat) -> Option<f32> {
    let config = world.get::<RideableConfig>(mount)?;
    let expr = config.turns.get(seat.turn?)?;
    let mut facts = RewardMolang {
        world,
        mob: rider,
        last_hit_by_player: false,
        // No seat turns at random.
        rng: SeedableRng::seed_from_u64(0),
    };
    match evaluate_num(expr, &mut facts) {
        Ok(degrees) => Some(degrees).filter(|degrees| *degrees != 0.0 && degrees.is_finite()),
        Err(error) => {
            tracing::warn!(%error, "a seat's rotate_rider_by cannot be evaluated");
            None
        }
    }
}

/// What `rider`'s actor data says about its seat; all zero on foot.
pub fn seat_data(world: &World, rider: Entity) -> SeatData {
    let Some(seat) = seat_of(world, rider) else {
        return SeatData::default();
    };
    let rise = if world.get::<Player>(rider).is_some() {
        f64::from(unastar_rules::movement::NETWORK_OFFSET) - PLAYER_SINK
    } else {
        -sink_of(world, rider)
    };
    // Summed as 32-bit floats: a horse's seat at 1.1 is sent at 2.3200102.
    let [x, y, z] = seat.position.as_vec3().to_array();
    SeatData {
        offset: [x, y + rise as f32, z],
        lock_degrees: seat.lock_degrees,
        shown_degrees: seat.lock_degrees.unwrap_or(NO_LOCK_DEGREES),
        turn: mount_of(world, rider).and_then(|mount| turn_of(world, mount, rider, &seat)),
    }
}

/// What an input does to a riding player: nothing, its mount carries it. The
/// position the client reports is not read, so there is nothing to correct.
pub fn seated(position: DVec3) -> Outcome {
    Outcome {
        position,
        on_ground: true,
        jumped: false,
        velocity: DVec3::ZERO,
        correction: None,
        judgement: Judgement::Trusted(Trust::Unsimulated),
        glide: None,
        late_push: false,
    }
}

/// `local` (x to the left, z ahead) for a mount facing `yaw`.
fn turned(local: DVec3, yaw: f32) -> DVec3 {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    DVec3::new(
        local.x * cos - local.z * sin,
        local.y,
        local.z * cos + local.x * sin,
    )
}

/// System (exclusive, after the physics step): riders follow their seats, a
/// mount before the riders of its riders. Rides form no ring
/// ([`super::can_ride`]), so every rider is placed once.
pub fn seat_riders(
    world: &mut World,
    mounts: &mut QueryState<Entity, (With<Riders>, Without<Riding>)>,
    mut queue: Local<Vec<Entity>>,
) {
    queue.extend(mounts.iter(world));
    while let Some(mount) = queue.pop() {
        seat_riders_of(world, mount);
        falls::pass_on(world, mount);
        queue.extend(
            riders_of(world, mount)
                .iter()
                .filter(|rider| world.get::<Riders>(**rider).is_some()),
        );
    }
}

/// Put the riders of `mount` on their seats.
pub(super) fn seat_riders_of(world: &mut World, mount: Entity) {
    let Some(place) = place_of(world, mount) else {
        return;
    };
    for rider in riders_of(world, mount).to_vec() {
        let seat = seat_of(world, rider);
        let turn = seat
            .and_then(|seat| turn_of(world, mount, rider, &seat))
            .unwrap_or(0.0);
        let before = world.get::<Position>(rider).map(|position| position.0);
        let announced = sit(world, rider, seat, turn, &place);
        if let Some(before) = before {
            touch_blocks(world, rider, before);
        }
        if let Some((from, to)) = announced {
            announce(world, rider, from, to);
        }
    }
}

/// The blocks a mob carried on from `before` was in: the physics step, which
/// notes them for a mob on foot, leaves riders out, and they freeze and are
/// pricked all the same (`mob::environment::exposure`).
fn touch_blocks(world: &mut World, rider: Entity, before: DVec3) {
    let (Some(body), Some(position), true) = (
        world.get::<PhysicsBody>(rider),
        world.get::<Position>(rider),
        world.get::<BlockContact>(rider).is_some(),
    ) else {
        return;
    };
    let mut contact = BlockContact::default();
    if body.collides {
        let aabb = Aabb::from_feet(before, body.width, body.height);
        contact = BlockContact::of(&*world, aabb);
        contact.pricked = contact.pricks(position.0 - before);
    }
    if let Some(mut touching) = world.get_mut::<BlockContact>(rider) {
        touching.set_if_neq(contact);
    }
}

/// Squared blocks a player moves before plugins hear of it, as for a walking
/// one (`server::game::movement`).
const ANNOUNCED_MOVE_SQ: f64 = 1e-3;

/// Tell plugins that a ride moved `player`: its inputs do not.
pub(super) fn announce(world: &mut World, player: Entity, from: DVec3, to: DVec3) {
    if from.distance_squared(to) > ANNOUNCED_MOVE_SQ
        && let Some(mut events) = world.get_resource_mut::<EventBuffer>()
    {
        events.push(ServerEvent::PlayerMove {
            entity: player,
            from: from.into(),
            to: to.into(),
        });
    }
}

/// Put `rider` on `seat`. For a player, the move to announce, if it went far
/// enough since the last one.
fn sit(
    world: &mut World,
    rider: Entity,
    seat: Option<Seat>,
    turn: f32,
    place: &MountPlace,
) -> Option<(DVec3, DVec3)> {
    let sink = sink_of(world, rider);
    let mut rider = world.entity_mut(rider);
    let mut at = place.feet
        + DVec3::Y * place.seat_rise
        + turned(seat.map_or(DVec3::ZERO, |seat| seat.position), place.yaw);
    let player = rider.contains::<Player>();
    if player {
        at.y += PLAYER_EYE_HEIGHT - PLAYER_SINK;
    } else {
        at.y -= sink;
    }
    if let Some(mut position) = rider.get_mut::<Position>()
        && position.0 != at
    {
        position.0 = at;
    }
    if let Some(mut velocity) = rider.get_mut::<Velocity>()
        && velocity.0 != DVec3::ZERO
    {
        velocity.0 = DVec3::ZERO;
    }
    if let Some(mut ground) = rider.get_mut::<OnGround>()
        && ground.0
    {
        ground.0 = false;
    }
    // `minecraft:rotation_locked_to_vehicle`: it faces as its mount does,
    // whatever its seat allows.
    let locked = rider
        .get::<ActorFlags>()
        .and_then(|flags| flags.get(actor_flags::ROTATION_LOCKED_TO_VEHICLE).ok())
        .unwrap_or(false);
    let lock = if locked {
        Some(0.0)
    } else {
        seat.and_then(|seat| seat.lock_degrees)
    };
    // A player's view is its own; its client keeps to the lock it is sent.
    if !player
        && let Some(lock) = lock
        && let Some(mut rotation) = rider.get_mut::<Rotation>()
    {
        let ahead = place.yaw + turn;
        let off = (rotation.yaw - ahead + 180.0).rem_euclid(360.0) - 180.0;
        if off.abs() > lock {
            rotation.yaw = ahead + off.clamp(-lock, lock);
        }
    }
    let mut seated = rider.get_mut::<Seated>()?;
    seated.place = *place;
    let from = seated.announced;
    if !player || from.distance_squared(at) <= ANNOUNCED_MOVE_SQ {
        return None;
    }
    seated.announced = at;
    Some((from, at))
}

/// Refresh the actor data of every rider of `mount`: who sits where depends
/// on how many ride.
pub(super) fn show_seats(world: &mut World, mount: Entity) {
    for rider in riders_of(world, mount).to_vec() {
        show_seat(world, rider);
    }
}

/// Bring a mob rider's flag and seat keys up to date. A player's are derived
/// with the rest of its actor data (`player_life::actor_data`).
pub(super) fn show_seat(world: &mut World, rider: Entity) {
    if world.get::<Player>(rider).is_some() {
        return;
    }
    let seat = seat_data(world, rider);
    let riding = mount_of(world, rider).is_some();
    let mut rider = world.entity_mut(rider);
    crate::entity::mob::ai::set_flag(&mut rider, actor_flags::RIDING, riding);
    if let Some(mut metadata) = rider.get_mut::<EntityMetadata>() {
        metadata.set_payload(ids::RESERVED_056, seat.offset_payload());
        metadata.set_byte(
            ids::SEAT_LOCK_PASSENGER_ROTATION,
            i8::from(seat.lock_degrees.is_some()),
        );
        metadata.set_float(
            ids::SEAT_LOCK_PASSENGER_ROTATION_DEGREES,
            seat.shown_degrees,
        );
        metadata.set_byte(ids::SEAT_ROTATION_OFFSET, i8::from(seat.turn.is_some()));
        metadata.set_float(ids::SEAT_ROTATION_OFFSET_DEGREES, seat.turn.unwrap_or(0.0));
    }
}
