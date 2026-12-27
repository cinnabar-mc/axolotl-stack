//! Driving a mount with the movement keys.
//!
//! The player in the first seat of a `minecraft:input_ground_controlled`
//! mount drives it. The server moves the mount once a tick in the mob AI
//! (`mob::ai::ride_tamed`), from the keys and the view of the driver's latest
//! input and the mount's own speed and jump, so a client gains nothing by
//! sending more inputs, longer key vectors or another position (decisions
//! 0086 and 0104). BDS moves a mount only when its driver's input comes, so one
//! whose driver falls silent stands still, in the air too, and goes on at its
//! old speed with the next input. Ours waits [`SILENT_TICKS`] first, because
//! the inputs of a steady client come unevenly ([`is_silent`]).
//!
//! The jump charges while the jump key is held, by the server's ticks, and
//! goes off when it is let go; no packet carries its strength any more
//! (Mojang deprecated the horse jump packet). A key held too long gives a weaker
//! jump again, and one held while the mount rests after a dash charges only from
//! the end of the rest ([`jump_share`], [`DashCooldown::charges_from`]).
//!
//! A client that predicts its mount reports the mount's position. It is
//! compared with the server's, and a mount too far off is corrected with
//! `CorrectPlayerMovePrediction` for the vehicle ([`correct_predictions`]).
//!
//! A `minecraft:free_camera_controlled` mount is driven the same way, through
//! the air (`mob::ai::soar`); its jump key charges nothing and counts while it
//! is held ([`holds_jump`]). It does not wait for a silent driver: it flies on
//! by the last keys, as on BDS.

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
use crate::entity::riding::dash::DashCooldown;
use crate::entity::riding::{Riders, Riding, mount_of, riders_of};

/// Ticks without an input for which a mount still goes on by the last one: as
/// many as a client may be off by without a correction ([`SLACK_TICKS`]). BDS
/// 1.26.71 has none.
const SILENT_TICKS: u64 = 3;
/// The charge of a held jump key, as BDS 1.26.51 counts it
/// (`technical/camel.json`): 10 for each tick after the first up to
/// [`GROWING_TICKS`] of them, then 100 at once and less with every further
/// tick, down to [`SPENT_CHARGE`]. From [`FULL_CHARGE`] on the jump is the full
/// one, below it from [`WEAKEST_JUMP`] to twice that.
const CHARGE_A_TICK: u64 = 10;
const GROWING_TICKS: u64 = 9;
const SPENT_CHARGE: u64 = 80;
const FULL_CHARGE: u64 = 90;
const WEAKEST_JUMP: f32 = 0.4;
/// How far a predicted mount may be from the server's before it is corrected,
/// on top of what it moves in [`SLACK_TICKS`] ticks: inputs arrive unevenly.
/// Provisional: ours.
const PREDICTION_TOLERANCE: f64 = 0.5;
const SLACK_TICKS: f64 = 3.0;
/// Ticks between two corrections (BDS 1.26.71: a client that is far off gets
/// one with every sixth input).
const CORRECTION_TICKS: u64 = 6;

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
    /// (`server::game::packets`).
    pub fn of(input: &PlayerAuthInputPacket) -> Self {
        Self {
            jump: [Flag::JumpDown, Flag::Jumping, Flag::StartJumping]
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
    /// A key held before this tick did not charge: the mount rested.
    charges_from: u64,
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
            charges_from: 0,
            released: None,
            predicted: None,
            corrected: 0,
        }
    }

    /// `rest` is that of its mount after a dash, if it rests now.
    fn hear(&mut self, input: DriverInput, now: u64, rest: Option<&DashCooldown>) {
        self.heard = now;
        if let Some(rest) = rest {
            self.charges_from = rest.charges_from();
        }
        self.predicted = input.predicted;
        if input.jump {
            self.held_since.get_or_insert(now);
        } else if let Some(since) = self.held_since.take() {
            let since = since.max(self.charges_from);
            self.released = Some((now, jump_share(now.saturating_sub(since))));
        }
    }

    /// Whether the player's client moves `mount` by itself.
    pub fn predicts(&self, mount: Entity) -> bool {
        self.mount == mount && self.predicted.is_some()
    }
}

/// The share of the full jump a key held for `ticks` gives.
fn jump_share(ticks: u64) -> f32 {
    let more = ticks.saturating_sub(1);
    let charge = if more <= GROWING_TICKS {
        CHARGE_A_TICK * more
    } else {
        SPENT_CHARGE + 20 / (more - GROWING_TICKS)
    };
    if charge >= FULL_CHARGE {
        1.0
    } else {
        WEAKEST_JUMP + WEAKEST_JUMP * charge as f32 / FULL_CHARGE as f32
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
        let rest = world.get::<DashCooldown>(mount).copied();
        let mut player = world.entity_mut(player);
        match player.get_mut::<Driving>() {
            Some(mut driving) if driving.mount == mount => {
                driving.hear(input, now, rest.as_ref());
            }
            _ => {
                let mut driving = Driving::new(mount);
                driving.hear(input, now, rest.as_ref());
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

/// Whether nothing was heard of `driver` lately, so that its mount waits.
pub fn is_silent(world: &World, driver: Entity, now: u64) -> bool {
    world
        .get::<Driving>(driver)
        .is_none_or(|driving| now.saturating_sub(driving.heard) > SILENT_TICKS)
}

/// Whether `driver` holds the jump key down, by its last input.
pub fn holds_jump(world: &World, driver: Entity) -> bool {
    world
        .get::<Driving>(driver)
        .is_some_and(|driving| driving.held_since.is_some())
}

/// The keys `driver` holds by its last input, `(strafe to the left, forward)`:
/// together at most one long, whatever the client sends.
pub fn keys(world: &World, driver: Entity) -> (f32, f32) {
    let heard = world.get::<Driving>(driver).is_some();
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

    /// A row or a session of `technical/camel.json`: `[tick, what, value]`.
    type Row = (u64, String, serde_json::Value);

    #[derive(serde::Deserialize)]
    struct Case {
        rows: Vec<Row>,
        #[serde(default)]
        only: Vec<Vec<Row>>,
    }

    fn recorded(name: &str) -> Vec<Row> {
        #[derive(serde::Deserialize)]
        struct Recording {
            cases: std::collections::BTreeMap<String, Case>,
        }
        let mut recording: Recording = serde_json::from_str(include_str!(
            "../../../../../unastar-data/data/measured/technical/camel.json"
        ))
        .expect("the recording reads");
        let case = recording.cases.remove(name).expect(name);
        let mut rows = case.rows;
        rows.extend(case.only.into_iter().next().into_iter().flatten());
        rows.sort_by_key(|row| row.0);
        rows
    }

    /// The tick and the upward speed of each jump: the first step up.
    fn jumps(rows: &[Row]) -> Vec<(u64, f64)> {
        let mut resting = true;
        let mut jumps = Vec::new();
        for (tick, _, value) in rows.iter().filter(|row| row.1 == "camel") {
            let (height, up) = (value[1].as_f64().unwrap(), value[4].as_f64().unwrap());
            if resting && up > 0.1 {
                jumps.push((*tick, up));
            }
            resting = height == 0.0;
        }
        jumps
    }

    /// A camel's full dash goes 0.6 up, less the 0.0784 it rests with.
    fn dash_share(up: f64) -> f64 {
        (up + 0.0784) / 0.6
    }

    #[test]
    fn a_held_key_charges_as_on_bds() {
        for held in [1, 2, 5, 8, 9, 10, 11, 14, 20, 40] {
            let jumps = jumps(&recorded(&format!("jump {held}")));
            let bds = dash_share(jumps[0].1);
            let ours = f64::from(jump_share(held));
            assert!((ours - bds).abs() < 2e-3, "{held}: {ours}, BDS {bds}");
        }
        assert_eq!(jump_share(0), jump_share(1), "within one tick");
        assert!(jump_share(u64::MAX) < 1.0);
    }

    /// A horse asked for jumps of many lengths: the share of its full one.
    #[test]
    fn a_horse_jumps_by_the_same_charge_as_on_bds() {
        let rows = recorded("horse");
        let asked: Vec<(u64, u64)> = rows
            .iter()
            .filter(|row| row.1 == "mark")
            .map(|row| {
                let held = row.2.as_str().unwrap().strip_prefix("jump ").unwrap();
                (row.0, held.parse().unwrap())
            })
            .collect();
        let jumps = jumps(&rows);
        let speed = |from: u64| {
            let jump = jumps.iter().find(|(tick, _)| *tick >= from);
            jump.expect("it jumps").1
        };
        let full = speed(asked[0].0);
        assert_eq!(asked.len(), 12);
        for (from, held) in asked {
            let bds = speed(from) / full;
            let ours = f64::from(jump_share(held));
            assert!((ours - bds).abs() < 2e-3, "{held}: {ours}, BDS {bds}");
        }
    }

    /// `dashes again`: a camel asked every 12 ticks, the key held for ten,
    /// charges only from the end of the rest after its last dash.
    #[test]
    fn a_key_held_in_the_rest_after_a_dash_charges_from_its_end() {
        let jumps = jumps(&recorded("dashes again"));
        assert_eq!(jumps.len(), 3);
        let first = jumps[0].0;
        let mut driving = Driving::new(Entity::PLACEHOLDER);
        let mut rest: Option<DashCooldown> = None;
        let mut ours = Vec::new();
        for tick in first - 12..=jumps[2].0 {
            rest = rest.filter(|rest| tick < rest.until_tick);
            // Down for the ten ticks before the one each jump came in.
            let input = DriverInput {
                jump: (tick + 12 - first) % 12 >= 2,
                predicted: None,
            };
            driving.hear(input, tick, rest.as_ref());
            let released = driving.released.filter(|(at, _)| *at == tick);
            if let Some((_, share)) = released
                && rest.is_none()
            {
                ours.push((tick, f64::from(share)));
                rest = Some(DashCooldown {
                    until_tick: tick + 55,
                });
            }
        }
        assert_eq!(ours.len(), jumps.len(), "{ours:?}, BDS {jumps:?}");
        for ((tick, share), (bds_tick, up)) in ours.into_iter().zip(jumps) {
            assert_eq!(tick, bds_tick);
            let bds = dash_share(up);
            assert!((share - bds).abs() < 2e-3, "{tick}: {share}, BDS {bds}");
        }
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
            driving.hear(input(true), 7, None);
        }
        driving.hear(input(false), 7, None);
        assert_eq!(driving.released, Some((7, jump_share(0))));
        driving.hear(input(true), 8, None);
        driving.hear(input(false), 18, None);
        assert_eq!(driving.released, Some((18, 1.0)));
    }
}
