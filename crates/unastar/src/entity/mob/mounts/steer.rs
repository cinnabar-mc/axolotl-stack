//! Driving a mount with the movement keys.
//!
//! The player in the first seat of a `minecraft:input_ground_controlled`
//! mount drives it. The server moves the mount once a tick in the mob AI
//! (`mob::ai::ride_tamed`), from the keys and the view of the driver's latest
//! input and the mount's own speed and jump, so a client gains nothing by
//! sending more inputs, longer key vectors or another position (decisions
//! 0086 and 0104). A driver that sends nothing for [`STALE_TICKS`] lets go of
//! the keys.
//!
//! The jump charges while the jump key is held, by the server's ticks, and
//! goes off when it is let go; no packet carries its strength any more
//! (Mojang deprecated the horse jump packet).
//!
//! A client that predicts its mount reports the mount's position. It is
//! compared with the server's, and a mount too far off is corrected with
//! `CorrectPlayerMovePrediction` for the vehicle ([`correct_predictions`]).
//!
//! A `minecraft:free_camera_controlled` mount is driven the same way, through
//! the air (`mob::ai::soar`); its jump key charges nothing and counts while it
//! is held ([`holds_jump`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsPlayerAuthInputPacketPayloadInputData as Flag, EnumsRewindType, PlayerInputTick, Vec2,
    Vec3,
};
use jolyne::valentine::{
    CorrectPlayerMovePredictionPacket, McpePacket, PlayerAuthInputPacket, actor_flags,
};

use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    OnGround, Player, PlayerInput, PlayerSession, Position, Rotation, Velocity,
};
use crate::entity::mob::ai::{set_flag, wire_actor_id};
use crate::entity::mob::components::{FreeCameraControlled, WasdControlled};
use crate::entity::riding::{Riders, Riding, mount_of, riders_of};

/// Ticks without an input after which the driver's keys count as let go.
const STALE_TICKS: u64 = 20;
/// Ticks the jump key is held for a full charge, and the charges between
/// which the jump grows. Provisional: Java Edition's.
const FULL_CHARGE_TICKS: u64 = 10;
const FULL_JUMP_CHARGE: f32 = 0.9;
const WEAKEST_JUMP: f32 = 0.4;
/// How far a predicted mount may be from the server's before it is corrected,
/// on top of what it moves in [`SLACK_TICKS`] ticks: inputs arrive unevenly.
/// Provisional: ours.
const PREDICTION_TOLERANCE: f64 = 0.5;
const SLACK_TICKS: f64 = 3.0;
/// Ticks between two corrections: a client answers one after its round trip.
const CORRECTION_TICKS: u64 = 10;

/// What one input says about the mount.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriverInput {
    jump: bool,
    predicted: Option<Prediction>,
}

/// The mount as its driver's client predicts it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Prediction {
    vehicle: i64,
    position: DVec3,
    tick: u64,
}

impl DriverInput {
    /// Read the input of a riding player. Its values are finite
    /// (`server::game::movement`).
    pub fn of(input: &PlayerAuthInputPacket) -> Self {
        Self {
            jump: [Flag::Jumpdown, Flag::Jumping, Flag::Startjumping]
                .iter()
                .any(|flag| input.input_data.contains(flag)),
            predicted: input
                .client_predicted_vehicle
                .as_ref()
                .map(|vehicle| Prediction {
                    vehicle: vehicle.actor_unique_id,
                    position: DVec3::new(
                        f64::from(input.position.x),
                        f64::from(input.position.y),
                        f64::from(input.position.z),
                    ),
                    tick: input.client_tick.inputtick,
                }),
        }
    }
}

/// This tick's inputs of riding players, in order.
#[derive(Resource, Debug, Default)]
pub struct DriverInputs(pub Vec<(Entity, DriverInput)>);

/// A riding player as the driver of its mount.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct Driving {
    mount: Entity,
    /// The server tick of its latest input.
    heard: u64,
    /// The jump key is down since this tick.
    held_since: Option<u64>,
    /// The tick it last let go of the jump key, and how strong a jump that
    /// is, 0 to 1.
    pub released: Option<(u64, f32)>,
    predicted: Option<Prediction>,
    corrected: u64,
}

impl Driving {
    fn new(mount: Entity) -> Self {
        Self {
            mount,
            heard: 0,
            held_since: None,
            released: None,
            predicted: None,
            corrected: 0,
        }
    }

    fn hear(&mut self, input: DriverInput, now: u64) {
        self.heard = now;
        self.predicted = input.predicted;
        if input.jump {
            self.held_since.get_or_insert(now);
        } else if let Some(since) = self.held_since.take() {
            self.released = Some((now, jump_share(now - since)));
        }
    }

    /// Whether the player's client moves `mount` by itself.
    pub fn predicts(&self, mount: Entity) -> bool {
        self.mount == mount && self.predicted.is_some()
    }
}

/// The share of the full jump a key held for `ticks` gives.
fn jump_share(ticks: u64) -> f32 {
    let charge = ticks.min(FULL_CHARGE_TICKS) as f32 / FULL_CHARGE_TICKS as f32;
    if charge >= FULL_JUMP_CHARGE {
        1.0
    } else {
        WEAKEST_JUMP + (FULL_JUMP_CHARGE - WEAKEST_JUMP) / FULL_JUMP_CHARGE * charge
    }
}

/// System (exclusive, after the tick's inputs were applied): what the inputs
/// of riding players mean for their mounts.
pub fn hear_drivers(
    world: &mut World,
    former: &mut QueryState<Entity, (With<Driving>, Without<Riding>)>,
) {
    let on_foot: Vec<Entity> = former.iter(world).collect();
    for player in on_foot {
        world.entity_mut(player).remove::<Driving>();
    }
    let now = world.resource::<TickCounter>().current;
    let inputs = std::mem::take(&mut world.resource_mut::<DriverInputs>().0);
    for (player, input) in inputs {
        // It may have got off, or on another mount, since.
        let Some(mount) = mount_of(world, player) else {
            continue;
        };
        // Only who drives a mount can predict it, and only that one. Any other
        // claim is ignored, so a pig's or a minecart's rider is told of its
        // moves whatever it sends.
        let drives = driver(world, mount) == Some(player);
        let mount_id = wire_actor_id(world, mount);
        let input = DriverInput {
            predicted: input
                .predicted
                .filter(|predicted| drives && predicted.vehicle == mount_id),
            ..input
        };
        let mut player = world.entity_mut(player);
        match player.get_mut::<Driving>() {
            Some(mut driving) if driving.mount == mount => driving.hear(input, now),
            _ => {
                let mut driving = Driving::new(mount);
                driving.hear(input, now);
                player.insert(driving);
            }
        }
    }
}

/// Whether the view of its driver steers `mount` up and down too
/// (`minecraft:free_camera_controlled`).
fn steered_by_view(world: &World, mount: Entity) -> bool {
    world.get::<FreeCameraControlled>(mount).is_some()
}

/// The player that drives `mount`: the first rider, on a mount that heeds
/// the keys.
pub fn driver(world: &World, mount: Entity) -> Option<Entity> {
    if world.get::<WasdControlled>(mount).is_none() && !steered_by_view(world, mount) {
        return None;
    }
    riders_of(world, mount)
        .first()
        .copied()
        .filter(|rider| world.get::<Player>(*rider).is_some())
}

/// Whether `driver` was heard of lately.
fn is_heard(world: &World, driver: Entity, now: u64) -> bool {
    world
        .get::<Driving>(driver)
        .is_some_and(|driving| now.saturating_sub(driving.heard) < STALE_TICKS)
}

/// Whether `driver` holds the jump key down.
pub fn holds_jump(world: &World, driver: Entity, now: u64) -> bool {
    is_heard(world, driver, now)
        && world
            .get::<Driving>(driver)
            .is_some_and(|driving| driving.held_since.is_some())
}

/// The keys `driver` holds, `(strafe to the left, forward)`: together at most
/// one long, whatever the client sends, and none from one that fell silent.
pub fn keys(world: &World, driver: Entity, now: u64) -> (f32, f32) {
    let heard = is_heard(world, driver, now);
    let Some(input) = world.get::<PlayerInput>(driver).filter(|_| heard) else {
        return (0.0, 0.0);
    };
    let (strafe, forward) = (input.move_x.clamp(-1.0, 1.0), input.move_z.clamp(-1.0, 1.0));
    let length = strafe.hypot(forward).max(1.0);
    (strafe / length, forward / length)
}

/// Somebody drives this mount, by its view up and down too or not.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Driven {
    pub(in crate::entity::mob) by_view: bool,
}

/// System (exclusive, after riders got on and off): a mount shows
/// `WASD_CONTROLLED` while somebody drives it, or
/// `WASD_FREE_CAMERA_CONTROLLED` when the view steers it (provisional: that
/// BDS shows it then only). A nautilus changes from one to the other as it
/// comes out of the water.
pub fn show_drivers(
    world: &mut World,
    ridden: &mut QueryState<(Entity, Option<&Driven>), With<Riders>>,
    left: &mut QueryState<Entity, (With<Driven>, Without<Riders>)>,
    mut changes: Local<Vec<(Entity, Option<Driven>)>>,
) {
    changes.extend(left.iter(world).map(|mount| (mount, None)));
    changes.extend(ridden.iter(world).filter_map(|(mount, driven)| {
        let drives = driver(world, mount).map(|_| Driven {
            by_view: steered_by_view(world, mount),
        });
        (drives != driven.copied()).then_some((mount, drives))
    }));
    for (mount, drives) in changes.drain(..) {
        let mut mount = world.entity_mut(mount);
        if let Some(driven) = drives {
            mount.insert(driven);
        } else {
            mount.remove::<Driven>();
        }
        for (flag, by_view) in [
            (actor_flags::WASD_CONTROLLED, false),
            (actor_flags::WASD_FREE_CAMERA_CONTROLLED, true),
        ] {
            set_flag(&mut mount, flag, drives == Some(Driven { by_view }));
        }
    }
}

/// System (exclusive, after riders were seated): correct the clients whose
/// mount is not where the server has it.
pub fn correct_predictions(
    world: &mut World,
    drivers: &mut QueryState<(Entity, &Driving), With<Riding>>,
    mut wrong: Local<Vec<(Entity, Entity, u64)>>,
) {
    let now = world.resource::<TickCounter>().current;
    wrong.extend(drivers.iter(world).filter_map(|(player, driving)| {
        let predicted = driving.predicted.filter(|_| driving.heard == now)?;
        let mount = driving.mount;
        if driver(world, mount) != Some(player)
            || now.saturating_sub(driving.corrected) < CORRECTION_TICKS
        {
            return None;
        }
        let position = world.get::<Position>(mount)?.0;
        let speed = world.get::<Velocity>(mount)?.0.length();
        let tolerance = PREDICTION_TOLERANCE + SLACK_TICKS * speed;
        (position.distance(predicted.position) > tolerance).then_some((
            player,
            mount,
            predicted.tick,
        ))
    }));
    for (player, mount, tick) in wrong.drain(..) {
        if let Some(packet) = correction(world, mount, tick)
            && let Some(session) = world.get::<PlayerSession>(player)
        {
            let _ = session.send(packet);
        }
        if let Some(mut driving) = world.get_mut::<Driving>(player) {
            driving.corrected = now;
        }
    }
}

fn correction(world: &World, mount: Entity, tick: u64) -> Option<McpePacket> {
    let wire = |v: DVec3| Vec3 {
        x: v.x as f32,
        y: v.y as f32,
        z: v.z as f32,
    };
    let rotation = world.get::<Rotation>(mount)?;
    Some(McpePacket::from(CorrectPlayerMovePredictionPacket {
        prediction_type: EnumsRewindType::Vehicle,
        pos: wire(world.get::<Position>(mount)?.0),
        pos_delta: wire(world.get::<Velocity>(mount)?.0),
        rotation: Vec2 {
            x: rotation.pitch,
            y: rotation.yaw,
        },
        vehicle_angular_velocity: None,
        on_ground: world.get::<OnGround>(mount).is_some_and(|ground| ground.0),
        tick: PlayerInputTick { inputtick: tick },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jump_grows_with_the_ticks_the_key_is_held_and_then_stays_full() {
        assert!((jump_share(0) - 0.4).abs() < 1.0e-6);
        assert!(jump_share(4) < jump_share(8));
        assert_eq!(jump_share(9), 1.0);
        assert_eq!(jump_share(10_000), 1.0);
    }

    /// Held by the server's clock: a client that presses and lets go within
    /// one tick, however often, gets the weakest jump.
    #[test]
    fn the_charge_counts_server_ticks_not_inputs() {
        let input = |jump| DriverInput {
            jump,
            predicted: None,
        };
        let mut driving = Driving::new(Entity::PLACEHOLDER);
        for _ in 0..50 {
            driving.hear(input(true), 7);
        }
        driving.hear(input(false), 7);
        assert_eq!(driving.released, Some((7, jump_share(0))));
        driving.hear(input(true), 8);
        driving.hear(input(false), 20);
        assert_eq!(driving.released, Some((20, 1.0)));
    }
}
