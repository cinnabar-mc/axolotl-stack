//! What a player steering a boat reports, and how far it is believed
//! (decision 0101).
//!
//! The client moves the boat itself and reports the boat's position in every
//! `PlayerAuthInput` (Mojang's protocol notes). The server has no measured
//! simulation to hold that to, so it takes a report that a boat could have
//! made, and nothing else:
//!
//! - **speed**: a boat only gains what its paddles give, and loses what the
//!   surface under it takes, so the bound follows its last accepted speed;
//! - **height**: off the water it falls as the server's own copy does, and on
//!   dry ground it lies where that copy lies; on the water it stays within a
//!   wave of where it was and under the surface, and wholly under water it
//!   sinks no faster than that copy;
//! - **walls**: the box goes the whole way there against every block, first
//!   across and with the server's fall, then up or down to the height the
//!   report gives. Blocks that are not loaded are solid;
//! - **time**: one report a server tick, with [`MAX_CREDIT`] in hand after a
//!   delay, so sending faster moves nobody faster. A tick in which the server
//!   moved the boat itself is spent.
//!
//! What a report may be off is only ever a distance. Neither the speed the
//! next bound starts from nor the velocity the server's own step starts from
//! has any of it, so it does not add up.
//!
//! A report outside that moves the boat by the server's own step instead, and
//! the client is sent where it is. A driver that reports nothing for
//! [`SILENCE`] ticks leaves the boat to drift. Minecarts take no position at
//! all (`super::cart`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsPlayerAuthInputPacketPayloadInputData as Flag, EnumsRewindType, PlayerInputTick, Vec2,
    Vec3,
};
use jolyne::valentine::{CorrectPlayerMovePredictionPacket, McpePacket, PlayerAuthInputPacket};

use super::boat::{Hull, Medium, Motion, Push, THRUST};
use crate::entity::components::PlayerSession;
use crate::entity::systems::physics::LayeredBlocks;

/// Reports a player may have in hand after a delay.
const MAX_CREDIT: u32 = 20;
/// Ticks without a report until a boat drifts by itself.
const SILENCE: u32 = 10;
/// Blocks a tick a report may go beyond the bound on its speed: a current,
/// rounding, and a client that changes surface in another order.
const SPEED_SLACK: f64 = 0.05;
/// How far a report may be beside where the blocks let the box go.
const WALL_SLACK: f64 = 0.03;
/// How far a report may be above or below the server's fall.
const FALL_SLACK: f64 = 0.05;
/// How far waves may lift or drop a floating boat in a tick.
const WAVE: f64 = 0.25;

/// Which paddles a client says it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Paddles {
    pub left: bool,
    pub right: bool,
}

/// One input of a riding player, as far as a vehicle is concerned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SteerReport {
    /// Where the client says the vehicle is, on the wire.
    position: DVec3,
    yaw: Option<f32>,
    /// The vehicle it moves by itself.
    vehicle: Option<i64>,
    /// The move vector: x to the left, z ahead.
    pub keys: [f32; 2],
    pub paddles: Paddles,
    tick: u64,
}

impl SteerReport {
    /// The report in `packet`, whose own position and keys are finite
    /// (`server::game::movement` refuses the others).
    pub fn of(packet: &PlayerAuthInputPacket) -> Self {
        let has = |flag| packet.input_data.contains(&flag);
        Self {
            position: DVec3::new(
                f64::from(packet.position.x),
                f64::from(packet.position.y),
                f64::from(packet.position.z),
            ),
            yaw: packet
                .vehicle_rotation
                .as_ref()
                .map(|rotation| rotation.y)
                .filter(|yaw| yaw.is_finite())
                .map(|yaw| yaw.rem_euclid(360.0)),
            vehicle: packet
                .client_predicted_vehicle
                .as_ref()
                .filter(|_| has(Flag::Isinclientpredictedvehicle))
                .map(|id| id.actor_unique_id),
            keys: [packet.move_vector.x, packet.move_vector.y],
            paddles: Paddles {
                left: has(Flag::Paddlingleft),
                right: has(Flag::Paddlingright),
            },
            tick: packet.client_tick.inputtick,
        }
    }
}

/// The reports of this tick, by player, oldest first.
#[derive(Resource, Debug, Default)]
pub struct SteerReports(pub HashMap<Entity, Vec<SteerReport>>);

impl SteerReports {
    /// Keep `report`, of the latest [`MAX_CREDIT`] of its player: no more
    /// could be used.
    pub fn push(&mut self, player: Entity, report: SteerReport) {
        let reports = self.0.entry(player).or_default();
        if reports.len() >= MAX_CREDIT as usize {
            reports.remove(0);
        }
        reports.push(report);
    }
}

/// What the judge remembers of a boat between two reports.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Helm {
    credit: u32,
    silent: u32,
    /// The boat's horizontal speed, at most what the bound allowed it.
    speed: f64,
    /// The same for a client that feels each surface one report late.
    late: f64,
    /// The glide of the surface it was on a report ago, which such a client
    /// still feels.
    glide: f64,
    /// Row times of the left and right paddle.
    pub row: [f32; 2],
}

/// The boat a player steers.
pub(super) struct Steered {
    /// Its actor id on the wire, and how far above its feet clients see it.
    pub id: i64,
    pub offset: f64,
    pub has_driver: bool,
    /// `minecraft:out_of_control`: its paddles push nothing.
    pub adrift: bool,
}

/// Where the client must be told the boat is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Correction {
    motion: Motion,
    offset: f64,
    tick: u64,
}

/// What a tick of reports did to a boat.
pub(super) struct Turn {
    pub motion: Motion,
    pub corrections: Vec<Correction>,
    pub paddles: Paddles,
    /// The driver's client moves the boat itself.
    pub predicted: bool,
}

/// One server tick of a boat at `from`: judge what its driver reported, or
/// let it drift.
pub(super) fn take(
    blocks: &impl LayeredBlocks,
    hull: &Hull<'_>,
    from: Motion,
    helm: &mut Helm,
    reports: &[SteerReport],
    boat: &Steered,
) -> Turn {
    let mut turn = Turn {
        motion: from,
        corrections: Vec::new(),
        paddles: Paddles::default(),
        predicted: false,
    };
    helm.credit = (helm.credit + 1).min(MAX_CREDIT);
    if reports.is_empty() {
        // A new driver has its first ticks to be heard, too.
        helm.silent = if boat.has_driver {
            helm.silent.saturating_add(1)
        } else {
            0
        };
        if !boat.has_driver || helm.silent > SILENCE {
            turn.motion = hull.step(blocks, from, Push::default());
            remember(blocks, hull, helm, turn.motion);
            // Its way in this tick is made: no report makes it again.
            if turn.motion.feet.with_y(0.0) != from.feet.with_y(0.0) {
                helm.credit -= 1;
            }
        } else {
            turn.predicted = true;
        }
        return turn;
    }
    helm.silent = 0;
    for report in reports {
        if helm.credit == 0 {
            break;
        }
        helm.credit -= 1;
        let push = if boat.adrift {
            Push::default()
        } else {
            turn.paddles = report.paddles;
            Push::of_keys(report.keys[0], report.keys[1])
        };
        turn.predicted = report.vehicle == Some(boat.id);
        if !turn.predicted {
            turn.motion = hull.step(blocks, turn.motion, push);
            remember(blocks, hull, helm, turn.motion);
            continue;
        }
        let claimed = report.position - DVec3::Y * boat.offset;
        let yaw = report.yaw.unwrap_or(turn.motion.yaw);
        let at = Motion { yaw, ..turn.motion };
        match judge(blocks, hull, at, helm, claimed, boat.adrift) {
            Some(motion) => turn.motion = motion,
            None => {
                let push = Push { turn: 0.0, ..push };
                turn.motion = hull.step(blocks, at, push);
                remember(blocks, hull, helm, turn.motion);
                turn.corrections.push(Correction {
                    motion: turn.motion,
                    offset: boat.offset,
                    tick: report.tick,
                });
            }
        }
    }
    turn
}

/// The judge goes on from where the server put the boat.
fn remember(blocks: &impl LayeredBlocks, hull: &Hull<'_>, helm: &mut Helm, motion: Motion) {
    helm.speed = motion.velocity.with_y(0.0).length();
    helm.late = helm.speed;
    helm.glide = hull.medium(blocks, motion.feet, motion.on_ground).glide;
}

/// The boat at `from` after a report that it is at `claimed`, or `None` when
/// no boat could have got there in a tick.
fn judge(
    blocks: &impl LayeredBlocks,
    hull: &Hull<'_>,
    from: Motion,
    helm: &mut Helm,
    claimed: DVec3,
    adrift: bool,
) -> Option<Motion> {
    let medium = hull.medium(blocks, from.feet, from.on_ground);
    let way = claimed - from.feet;
    let across = way.with_y(0.0).length();
    let gained = if adrift { 0.0 } else { THRUST };
    // Two speeds, as the surfaces count one by one for either client. The
    // better of the two surfaces each time would be a way to skip the slow
    // ones of a stair or a mixed road.
    let speed = helm.speed * medium.glide + gained;
    let late = helm.late * helm.glide + gained;
    // Written so that a comparison with a value that is no number refuses.
    let in_bound = across <= speed.max(late) + SPEED_SLACK;
    if !in_bound {
        return None;
    }
    let by = way.with_y(from.velocity.y);
    let (mut to, moved) = hull.slide(blocks, from, by);
    let beside = (moved - by).with_y(0.0).length();
    let (low, high) = heights(from, to.feet.y, &medium, hull.height);
    let level = (low - FALL_SLACK..=high + FALL_SLACK).contains(&claimed.y);
    if beside > WALL_SLACK || !level {
        return None;
    }
    let falls = from.velocity.y.min(claimed.y.max(low) - from.feet.y);
    // On dry ground its height is the ground's: a client that hovers within
    // the slack would glide as in the air. Elsewhere it goes on to the height
    // it reports, as far as the blocks let it.
    if !to.on_ground || medium.surface.is_some() {
        let rise = claimed.y - to.feet.y;
        let (there, went) = hull.slide(blocks, to, DVec3::Y * rise);
        if (rise - went.y).abs() > FALL_SLACK {
            return None;
        }
        to.feet = there.feet;
        to.on_ground = there.on_ground || (to.on_ground && went.y <= 0.0);
    }
    // Its speed is what the bound allowed, without the slack: the next bound
    // and the server's own step both go on from it.
    let went = moved.with_y(0.0);
    helm.speed = went.length().min(speed);
    helm.late = went.length().min(late);
    helm.glide = medium.glide;
    let falls = if to.on_ground { 0.0 } else { falls };
    to.velocity = went.clamp_length_max(helm.speed);
    to.velocity.y = hull.sink(blocks, to.feet, falls);
    Some(to)
}

/// The lowest and highest a boat `height` high may be, whose own fall ends at
/// `fallen`.
fn heights(from: Motion, fallen: f64, medium: &Medium, height: f64) -> (f64, f64) {
    let Some(surface) = medium.surface else {
        return (fallen, fallen);
    };
    // Its waves lift it no higher than the surface, and no wave takes a boat
    // down that is under water already.
    let lifted = (from.feet.y + WAVE).min(surface);
    let dip = if surface - from.feet.y < height {
        from.feet.y - WAVE
    } else {
        fallen
    };
    (fallen.min(dip), fallen.max(lifted))
}

/// Tell `player` where the boat it steers is.
pub(super) fn send_corrections(world: &World, player: Entity, corrections: &[Correction]) {
    let Some(session) = world.get::<PlayerSession>(player) else {
        return;
    };
    for Correction {
        motion,
        offset,
        tick,
    } in corrections
    {
        let wire = |v: DVec3| Vec3 {
            x: v.x as f32,
            y: v.y as f32,
            z: v.z as f32,
        };
        let _ = session.send(McpePacket::from(CorrectPlayerMovePredictionPacket {
            prediction_type: EnumsRewindType::Vehicle,
            pos: wire(motion.feet + DVec3::Y * *offset),
            pos_delta: wire(motion.velocity),
            rotation: Vec2 {
                x: 0.0,
                y: motion.yaw,
            },
            vehicle_angular_velocity: Some(0.0),
            on_ground: motion.on_ground,
            tick: PlayerInputTick { inputtick: *tick },
        }));
    }
}

#[cfg(test)]
mod tests {
    use glam::IVec3;

    use super::*;
    use crate::entity::systems::physics::tests::TestBlocks;

    const HULL: Hull<'static> = Hull {
        width: 1.4,
        height: 0.455,
        buoyant: None,
        others: &[],
    };

    fn lying_at(x: f64) -> Motion {
        Motion {
            feet: DVec3::new(x, 65.0, 0.5),
            velocity: DVec3::Y * -0.04,
            yaw: 0.0,
            on_ground: true,
        }
    }

    /// A road that is ice and stone by turns: a report may feel each surface
    /// late, but the stone slows it as often as it comes.
    #[test]
    fn a_mixed_road_is_no_faster_than_its_surfaces() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for x in -4..=-1 {
            for z in -4..=4 {
                blocks.set(IVec3::new(x, 64, z), "minecraft:ice");
            }
        }
        let [ice, stone] = [lying_at(-2.0), lying_at(2.0)];
        let mut helm = Helm::default();
        let mut most = 0.0_f64;
        for tick in 0..200 {
            let from = if tick % 2 == 0 { ice } else { stone };
            // The most of all claims that is taken.
            let taken = (0..=300_i32).rev().find_map(|cm| {
                let mut tried = helm;
                let claim = from.feet + DVec3::Z * f64::from(cm) * 0.01;
                judge(&blocks, &HULL, from, &mut tried, claim, false).map(|to| (tried, to))
            });
            let (after, to) = taken.expect("a boat may stay where it is");
            helm = after;
            most = most.max((to.feet - from.feet).length());
            assert!(to.velocity.with_y(0.0).length() <= helm.speed + 1e-9);
        }
        // Ice leaves 0.98 of the speed, stone 0.6, and the paddles give 0.04:
        // at most 0.193 a tick, and a report may be 0.05 off. Ice alone would
        // give 2.
        assert!((0.23..=0.243).contains(&most), "{most}");
    }

    /// A boat the server moves by itself saves up no time; one at rest does.
    #[test]
    fn a_drifting_boat_leaves_its_driver_no_time_in_hand() {
        let blocks = TestBlocks::floor("minecraft:ice", 64);
        let empty = Steered {
            id: 1,
            offset: 0.0,
            has_driver: false,
            adrift: false,
        };
        let credit_after = |velocity| {
            let mut helm = Helm::default();
            let mut boat = Motion {
                velocity,
                ..lying_at(0.0)
            };
            for _ in 0..30 {
                boat = take(&blocks, &HULL, boat, &mut helm, &[], &empty).motion;
            }
            helm.credit
        };
        assert_eq!(credit_after(DVec3::Z * 0.05), 0);
        assert_eq!(credit_after(DVec3::ZERO), MAX_CREDIT);
    }
}
