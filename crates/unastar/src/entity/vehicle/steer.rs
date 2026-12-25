//! A boat is rowed by the server from its driver's keys, and what the client
//! reports of it is only compared (decision 0148).
//!
//! Measured (BDS 1.26.51, `unastar-data/data/measured/technical/boats.json`
//! and `boat_reports.json`): one step for every input that arrives
//! ([`unastar_rules::boat`]). The place the client reports is
//!
//! - taken when it is within [`TRUST`] of the server's own; the boat keeps
//!   its speed;
//! - up to [`NEAR`] away, crept towards by a boat nobody rows, and corrected
//!   after [`PATIENCE`] inputs;
//! - farther away, corrected at once. After a correction the client has
//!   [`GRACE`] inputs to go on from it.
//!
//! Three things keep a client from more than that. **Height** is always the
//! server's: BDS takes a reported height within the same 0.1, which lets a
//! client climb with its boat, and that is left out. **Walls**: the box goes
//! to the reported place against every block, and blocks that are not loaded
//! are solid. **Time**: every input that comes [`in_time`] is one step, so
//! sending faster moves nobody faster.
//!
//! A driver that sends nothing for [`SILENCE`] ticks leaves the boat to
//! drift; that way is made, and of the inputs it then sends at once so many do
//! not make it again. Minecarts take no position at all (`super::cart`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsPlayerAuthInputPacketPayloadInputData as Flag, EnumsRewindType, PlayerInputTick, Vec2,
    Vec3,
};
use jolyne::valentine::{CorrectPlayerMovePredictionPacket, McpePacket, PlayerAuthInputPacket};
use unastar_rules::boat::{Keys, STROKE};

use super::boat::{Hull, Motion};
use crate::entity::components::PlayerSession;
use crate::entity::systems::physics::LayeredBlocks;

/// Inputs a rider may have in hand after a delay ([`in_time`]).
const MAX_CREDIT: u32 = 20;
/// Riders whose pace is kept at once; past that those gone for a while go.
const PACES_KEPT: usize = 256;
/// Ticks without an input until a boat drifts by itself. Provisional: BDS
/// moves a boat in no tick without an input; for how long is not measured.
const SILENCE: u32 = 10;
/// Blocks a reported place may be off to be taken (measured).
const TRUST: f64 = 0.1;
/// Blocks a place may be off for the slower of the two corrections. BDS's
/// limit is between 0.5 and 0.9.
const NEAR: f64 = 0.6;
/// Inputs a place that near may be off before it is corrected (measured).
const PATIENCE: u32 = 10;
/// Inputs after a correction that are not judged (measured).
const GRACE: u32 = 5;
/// Blocks an input a boat at rest gains towards a place that near (measured).
const CREEP: f64 = 0.005;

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
    /// Keep `report`, whose player sent it [`in_time`].
    pub fn push(&mut self, player: Entity, report: SteerReport) {
        self.0.entry(player).or_default().push(report);
    }
}

/// When each rider last sent an input, and how many it has in hand since.
#[derive(Debug, Default)]
pub struct RiderPaces(HashMap<Entity, (u64, u32)>);

/// Whether the input `rider` sends in the server tick `now` counts for what it
/// rides: one a tick, and [`MAX_CREDIT`] after a delay.
///
/// Until the movement's own budget of inputs, by the clock as well as by the
/// ticks, is there: then its answer for the input is this one, or a server
/// below 20 ticks a second drops what an honest rower sends.
pub fn in_time(paces: &mut RiderPaces, rider: Entity, now: u64) -> bool {
    if paces.0.len() >= PACES_KEPT && !paces.0.contains_key(&rider) {
        let recent = now.saturating_sub(u64::from(MAX_CREDIT));
        paces.0.retain(|_, (last, _)| *last > recent);
    }
    let (last, left) = paces.0.entry(rider).or_insert((now, 1));
    let earned = u32::try_from(now.saturating_sub(*last)).unwrap_or(u32::MAX);
    *left = left.saturating_add(earned).min(MAX_CREDIT);
    *last = now;
    let counts = *left > 0;
    *left = left.saturating_sub(1);
    counts
}

/// What is remembered of a rowed boat between two inputs.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Helm {
    silent: u32,
    /// Ticks in which the boat drifted on without its silent driver, whose
    /// inputs of that time may still come.
    drifted: u32,
    /// Inputs since the keys were pressed, up to a stroke.
    held: u8,
    /// Degrees an input the boat turns.
    pub turning: f64,
    /// Inputs in a row whose place was off, but near.
    off: u32,
    /// Inputs left that are not judged, after a correction.
    grace: u32,
    /// What a boat at rest gains with the next input.
    creep: DVec3,
    /// Row times of the left and right paddle.
    pub row: [f32; 2],
}

/// What becomes of a reported place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Take,
    Keep,
    Correct,
}

impl Helm {
    /// Whether an input that holds `keys` is a stroke.
    fn strokes(&mut self, keys: Keys) -> bool {
        if keys == Keys::NONE {
            self.held = 0;
            return false;
        }
        let stroke = self.held == 0;
        self.held = (self.held + 1) % STROKE;
        stroke
    }

    /// Judge a place `off` the server's, with no keys held if `resting`.
    fn judge(&mut self, off: DVec3, resting: bool) -> Verdict {
        let distance = off.length();
        if distance <= TRUST {
            self.off = 0;
            self.grace = 0;
            return Verdict::Take;
        }
        if self.grace > 0 {
            self.grace -= 1;
            return Verdict::Keep;
        }
        if distance <= NEAR && self.off < PATIENCE {
            self.off += 1;
            if resting {
                self.creep = off.with_y(0.0).normalize_or_zero() * CREEP;
            }
            return Verdict::Keep;
        }
        self.off = 0;
        self.grace = GRACE;
        Verdict::Correct
    }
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
    turning: f64,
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

/// One server tick of a boat at `from`: a step for each input of its driver,
/// or let it drift.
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
    if reports.is_empty() {
        // A new driver has its first ticks to be heard, too.
        helm.silent = if boat.has_driver {
            helm.silent.saturating_add(1)
        } else {
            0
        };
        if !boat.has_driver || helm.silent > SILENCE {
            turn.motion = hull.drift(blocks, from);
            let moved = turn.motion.feet.with_y(0.0) != from.feet.with_y(0.0);
            let drifted = if boat.has_driver {
                helm.drifted.saturating_add(u32::from(moved))
            } else {
                0
            };
            *helm = Helm {
                silent: helm.silent,
                drifted,
                row: helm.row,
                ..Helm::default()
            };
        } else {
            turn.predicted = true;
        }
        return turn;
    }
    helm.silent = 0;
    for (index, report) in reports.iter().enumerate() {
        // More than one a tick were kept while the boat drifted.
        if index > 0 && helm.drifted > 0 {
            helm.drifted -= 1;
            continue;
        }
        let keys = if boat.adrift {
            Keys::NONE
        } else {
            turn.paddles = report.paddles;
            Keys::of_vector(report.keys[0], report.keys[1])
        };
        let stroke = helm.strokes(keys);
        turn.motion.velocity += std::mem::take(&mut helm.creep);
        (turn.motion, helm.turning) = hull.row(blocks, turn.motion, helm.turning, keys, stroke);
        turn.predicted = report.vehicle == Some(boat.id);
        if !turn.predicted {
            continue;
        }
        let off = report.position - DVec3::Y * boat.offset - turn.motion.feet;
        match helm.judge(off, keys == Keys::NONE) {
            Verdict::Take => {
                let (there, _) = hull.slide(blocks, turn.motion, off.with_y(0.0));
                turn.motion.feet = there.feet;
            }
            Verdict::Keep => {}
            Verdict::Correct => turn.corrections.push(Correction {
                motion: turn.motion,
                turning: helm.turning,
                offset: boat.offset,
                tick: report.tick,
            }),
        }
    }
    turn
}

/// Tell `player` where the boat it steers is.
pub(super) fn send_corrections(world: &World, player: Entity, corrections: &[Correction]) {
    let Some(session) = world.get::<PlayerSession>(player) else {
        return;
    };
    for Correction {
        motion,
        turning,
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
            vehicle_angular_velocity: Some(*turning as f32),
            on_ground: motion.on_ground,
            tick: PlayerInputTick { inputtick: *tick },
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::systems::physics::tests::TestBlocks;

    const HULL: Hull<'static> = Hull {
        width: 1.4,
        height: 0.455,
        buoyant: None,
        others: &[],
    };

    const BOAT: Steered = Steered {
        id: 1,
        offset: 0.375,
        has_driver: true,
        adrift: false,
    };

    fn lying_at(x: f64) -> Motion {
        Motion {
            feet: DVec3::new(x, 65.0, 0.5),
            velocity: DVec3::Y * -0.04,
            yaw: 0.0,
            on_ground: true,
        }
    }

    /// An input without keys that has the boat `off` east of `x`.
    fn claim(x: f64, off: f64, tick: u64) -> SteerReport {
        SteerReport {
            position: DVec3::new(x + off, 65.0 + BOAT.offset, 0.5),
            vehicle: Some(BOAT.id),
            keys: [0.0; 2],
            paddles: Paddles::default(),
            tick,
        }
    }

    /// A client that reports its boat on stone so far east of where it is, in
    /// `measured/technical/boat_reports.json`: how BDS moves the boat, and
    /// how many inputs lie between two corrections.
    #[test]
    fn a_reported_place_counts_as_on_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../unastar-data/data/measured/technical/boat_reports.json"
        ))
        .unwrap();
        let session = |case: &str| -> Vec<serde_json::Value> {
            let case = &fixture["cases"][case];
            let mut rows = case["rows"].as_array().unwrap().clone();
            rows.extend(case["only"][0].as_array().unwrap().iter().cloned());
            rows.sort_by_key(|row| row[0].as_u64());
            rows
        };
        let blocks = TestBlocks::floor("minecraft:stone", 64);
        for (off, label) in [(0.05, "0.05"), (0.5, "0.5"), (0.9, "0.9"), (2.0, "2")] {
            let case = format!("stone at rest, {label} east");
            // The report begins with tick 87 and ends after 116.
            let speeds: Vec<f64> = session(&case)
                .iter()
                .filter(|row| row[1] == "boat" && (87..=116).contains(&row[0].as_u64().unwrap()))
                .map(|row| row[2][3].as_f64().unwrap())
                .collect();
            let corrected: Vec<u64> = session(&format!("corrections: {case}"))
                .iter()
                .map(|row| row[1].as_u64().unwrap())
                .filter(|tick| *tick > 10)
                .collect();

            let mut helm = Helm::default();
            let mut boat = lying_at(0.7);
            // The client knows the boat's place of a tick ago.
            let mut known = boat.feet.x;
            let (mut told, mut ways) = (Vec::new(), Vec::new());
            for tick in 1..=40 {
                let before = boat;
                let report = claim(known, off, tick);
                known = before.feet.x;
                let turn = take(&blocks, &HULL, before, &mut helm, &[report], &BOAT);
                told.extend(turn.corrections.iter().map(|correction| correction.tick));
                boat = turn.motion;
                let aside = (boat.feet - before.feet).with_x(0.0);
                assert!(aside.length() < 1.0e-9, "{case}: {aside}");
                ways.push(boat.feet.x - before.feet.x);
            }
            // Every way BDS's boat went in an input, ours went, and no other.
            for way in &speeds {
                let near = ways.iter().any(|ours| (ours - way).abs() < 2.0e-5);
                assert!(near, "{case}: BDS went {way}, ours {ways:?}");
            }
            let most = |ways: &[f64]| ways.iter().copied().fold(0.0, f64::max);
            assert!((most(&ways) - most(&speeds)).abs() < 2.0e-5, "{case}");
            let gaps = |ticks: &[u64]| -> Vec<u64> {
                ticks.windows(2).map(|pair| pair[1] - pair[0]).collect()
            };
            let (ours, bds) = (gaps(&told), gaps(&corrected));
            assert_eq!(told.is_empty(), corrected.is_empty(), "{case}");
            // The sessions count a late input one gap longer, the next shorter.
            let mean = |gaps: &[u64]| gaps.iter().sum::<u64>() as f64 / gaps.len() as f64;
            if !bds.is_empty() {
                assert!(
                    (mean(&ours) - mean(&bds)).abs() < 0.5,
                    "{case}: {ours:?}, {bds:?}"
                );
            }
        }
    }

    /// Sending faster is no faster, and what a rider could not send in time it
    /// may catch up on.
    #[test]
    fn a_rider_has_one_input_a_tick_and_some_in_hand() {
        let mut paces = RiderPaces::default();
        let rider = Entity::from_raw_u32(1).unwrap();
        let mut taken = |now, sent| {
            (0..sent)
                .filter(|_| in_time(&mut paces, rider, now))
                .count()
        };
        for tick in 0..50 {
            assert_eq!(taken(tick, 3), 1, "tick {tick}");
        }
        // Silent for six ticks, and for a hundred.
        assert_eq!(taken(55, 30), 6);
        assert_eq!(taken(155, 30), MAX_CREDIT as usize);
        assert_eq!(taken(156, 30), 1);
    }

    /// A driver that lets its boat glide in silence and then sends what it kept
    /// has the way of the glide or of the inputs, not both.
    #[test]
    fn a_drift_is_not_rowed_again() {
        let blocks = TestBlocks::floor("minecraft:ice", 64);
        let mut helm = Helm::default();
        let mut boat = Motion {
            velocity: DVec3::X * 0.05,
            ..lying_at(0.0)
        };
        for _ in 0..SILENCE + 8 {
            boat = take(&blocks, &HULL, boat, &mut helm, &[], &BOAT).motion;
        }
        assert_eq!(helm.drifted, 8);
        let mut kept = claim(0.0, 40.0, 1);
        kept.keys = [0.0, 1.0];
        let after = take(&blocks, &HULL, boat, &mut helm, &[kept; 9], &BOAT);
        let once = take(&blocks, &HULL, boat, &mut Helm::default(), &[kept], &BOAT);
        assert_eq!(after.motion, once.motion);
        assert_eq!(helm.drifted, 0);
        // Without a driver nobody has anything to send.
        let empty = Steered {
            has_driver: false,
            ..BOAT
        };
        helm.drifted = 3;
        take(&blocks, &HULL, boat, &mut helm, &[], &empty);
        assert_eq!(helm.drifted, 0);
    }
}
