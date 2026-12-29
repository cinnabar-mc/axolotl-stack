//! How the dragon flies: always forward, turning towards the point it aims at,
//! along ways through two rings of points around its centre.
//!
//! All of it is measured on BDS 1.26.71 (`docs/research/dragon-bds-1.26.71.md`): flown
//! from a recorded start, a dragon keeps to the recorded course within a hundredth
//! of a block for whole legs (`testdata/bds-1.26.71-flight.json`).
//!
//! The dragon's yaw runs against every other actor's: at yaw 0 it looks north.

use std::collections::VecDeque;

use glam::{DVec3, IVec3};

/// The points of the rings, eight 40 blocks out and four 20 blocks out, cut to
/// whole blocks. BDS never uses a wider ring, however many crystals stand.
const POINTS: [(i32, i32); 12] = [
    (40, 0),
    (28, 28),
    (0, 40),
    (-28, 28),
    (-40, 0),
    (-28, -28),
    (0, -40),
    (28, -28),
    (20, 0),
    (0, 20),
    (-20, 0),
    (0, -20),
];
/// How many of them are on the wide ring, on which it flies its rounds.
const OUTER: usize = 8;
/// How far above the ground the points of each ring are.
const LIFT: (f64, f64) = (15.0, 5.0);
/// Two points this near each other are one flight apart: the neighbours on a
/// ring, and those on the ring next to it. So are any two of the narrow ring, over
/// the middle.
const FLIGHT: f64 = 31.5;
/// A round that turns around starts this many points on.
const ACROSS: usize = 6;

/// The push forward each tick, and the share of its climb that lifts it.
const THRUST: f64 = 0.06;
const LIFTED: f64 = 0.1;
/// What a tick leaves it of its motion: first across, as of any mob, and of its
/// turning; then up, and across between these by how well it flies along its nose.
const AIR: f64 = 0.91;
const TURN_FADES: f64 = 0.9;
const DRAG: (f64, f64) = (0.8, 0.95);
/// The most degrees of a turn that count, the share of its turning it keeps as it
/// steers, and the share of that its yaw follows a tick.
const MAX_TURN: f64 = 50.0;
const TURN_KEPT: f64 = 0.8;
const TURN_SHARE: f64 = 0.1;
/// What a thing in its way leaves of the new part of its step.
const BRAKED: f64 = 0.8;

/// Degrees in `-180..180`.
pub fn wrap(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// Where a dragon of `yaw` degrees looks.
pub fn heading(yaw: f64) -> DVec3 {
    let (sin, cos) = yaw.to_radians().sin_cos();
    DVec3::new(sin, 0.0, -cos)
}

/// The yaw of a dragon that looks along `to`.
pub fn yaw_along(to: DVec3) -> f64 {
    180.0 - to.x.atan2(to.z).to_degrees()
}

/// The points of a dragon's ways, each at its height.
#[derive(Debug, Clone, PartialEq)]
pub struct Points([DVec3; POINTS.len()]);

impl Points {
    /// The points around `centre`, none lower than `lowest`, over the ground `top`
    /// tells for a place.
    pub fn around(centre: DVec3, lowest: f64, top: impl Fn(DVec3) -> Option<f64>) -> Self {
        let mut index = 0;
        Self(POINTS.map(|(x, z)| {
            let lift = if index < OUTER { LIFT.0 } else { LIFT.1 };
            index += 1;
            let at = centre + DVec3::new(f64::from(x), 0.0, f64::from(z));
            at.with_y(top(at).map_or(lowest, |top| lowest.max(top + lift)))
        }))
    }

    pub fn at(&self, point: usize) -> DVec3 {
        self.0[point]
    }

    /// The point nearest to the block `from` is in, heights and all; of equally
    /// near ones the first.
    pub fn nearest(&self, from: DVec3) -> usize {
        let from = from.floor();
        let far = |point: usize| self.0[point].floor().distance_squared(from);
        (0..POINTS.len())
            .min_by(|&a, &b| far(a).total_cmp(&far(b)))
            .unwrap_or_default()
    }

    /// Where a round goes from the point `from`: one on along the wide ring, or
    /// (`across`) on from the point six further.
    pub fn round(from: usize, clockwise: bool, across: bool) -> usize {
        let there = from + if across { ACROSS } else { 0 };
        let next = if clockwise {
            there + 1
        } else {
            there + OUTER - 1
        };
        next % OUTER
    }

    /// The shortest way from one point to another, both ends included; of equally
    /// short ones that over the later points.
    pub fn way(from: usize, to: usize) -> Vec<usize> {
        let flat = |point: usize| {
            let (x, z) = POINTS[point];
            IVec3::new(x, 0, z).as_dvec3()
        };
        let mut far = [f64::INFINITY; POINTS.len()];
        let mut before = [usize::MAX; POINTS.len()];
        let mut open: Vec<usize> = (0..POINTS.len()).collect();
        far[from] = 0.0;
        while let Some(slot) =
            (0..open.len()).min_by(|&a, &b| far[open[a]].total_cmp(&far[open[b]]))
        {
            let at = open.remove(slot);
            if at == to || far[at].is_infinite() {
                break;
            }
            for &next in &open {
                let step = flat(at).distance(flat(next));
                let linked = step <= FLIGHT || at.min(next) >= OUTER;
                if linked && far[at] + step <= far[next] {
                    far[next] = far[at] + step;
                    before[next] = at;
                }
            }
        }
        let mut way = vec![to];
        let mut at = to;
        while before[at] != usize::MAX {
            at = before[at];
            way.push(at);
        }
        way.reverse();
        way
    }
}

/// How hard a phase climbs and turns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// The steepest climb: blocks up for each across.
    pub climb: f64,
    pub turn: Turning,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turning {
    /// This much, less the faster it flies.
    Wide(f64),
    /// As much at any speed: coming down on one spot.
    Tight,
}

impl Turning {
    fn at(self, speed: f64) -> f64 {
        let speed = speed + 1.0;
        match self {
            Self::Wide(turn) => turn / speed.min(40.0) / speed,
            Self::Tight => speed.min(40.0) / speed,
        }
    }
}

/// The dragon's motion and where it goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Flight {
    pub yaw: f64,
    /// Degrees it turns, eased.
    pub turning: f64,
    pub motion: DVec3,
    /// Without one it coasts.
    pub aim: Option<DVec3>,
    /// The points after the one it aims at. `None`: it has not set off.
    pub route: Option<VecDeque<DVec3>>,
    pub clockwise: bool,
}

impl Flight {
    /// Whether it set off on a way and has no point of it left.
    pub fn arrived(&self) -> bool {
        self.route.as_ref().is_some_and(VecDeque::is_empty)
    }

    /// Whether it needs a new way.
    pub fn idle(&self) -> bool {
        self.route.as_ref().is_none_or(VecDeque::is_empty)
    }

    /// Fly to `aim` and nowhere else.
    pub fn straight_to(&mut self, aim: DVec3) {
        self.aim = Some(aim);
        self.route = None;
    }

    pub fn set_off(&mut self, route: VecDeque<DVec3>) {
        self.route = Some(route);
    }

    /// Aim at nothing and forget the way.
    pub fn drift(&mut self) {
        self.aim = None;
        self.route = None;
    }

    /// Aim at the next point of the way, `lift` blocks above it.
    pub fn next(&mut self, lift: f64) {
        if let Some(point) = self.route.as_mut().and_then(VecDeque::pop_front) {
            self.aim = Some(point + DVec3::Y * lift);
        }
    }

    /// Whether a dragon at `feet` is done with the point it aims at: it is
    /// within `zone.0` of it, or lost it, over `zone.1` away.
    pub fn passed(&self, feet: DVec3, zone: (f64, f64)) -> bool {
        self.aim.is_none_or(|aim| {
            let far = aim.distance(feet);
            far < zone.0 || far > zone.1
        })
    }

    /// One tick of flight from `feet`: how far it moves. `braked`: it is in
    /// something it cannot break.
    ///
    /// BDS moves it twice a tick: by the motion it has, as any mob, and then, from
    /// there, by the one it steers itself.
    pub fn steer(&mut self, feet: DVec3, pace: Pace, braked: bool) -> DVec3 {
        let coasted = self.motion;
        self.motion *= DVec3::new(AIR, 1.0, AIR);
        self.turning *= TURN_FADES;
        let Some(aim) = self.aim else {
            return coasted;
        };
        let to = aim - (feet + coasted);
        let across = to.with_y(0.0).length();
        let climb = if across > 0.0 { to.y / across } else { to.y };
        self.motion.y += climb.clamp(-pace.climb, pace.climb) * LIFTED;
        let nose = (heading(self.yaw) + DVec3::Y * self.motion.y).normalize();
        let facing = ((nose.dot(to.normalize_or_zero()) + 0.5) / 1.5).max(0.0);
        if across > 1.0e-5 {
            let off = wrap(yaw_along(to) - self.yaw).clamp(-MAX_TURN, MAX_TURN);
            let speed = self.motion.with_y(0.0).length();
            self.turning = self.turning * TURN_KEPT + off * pace.turn.at(speed);
            self.yaw = wrap(self.yaw + self.turning * TURN_SHARE);
        }
        // Close to its aim it slows down until it faces it.
        let close = 2.0 / (to.length_squared() + 1.0);
        self.motion += heading(self.yaw) * (THRUST * (facing * close + (1.0 - close)));
        let own = if braked {
            self.motion * BRAKED
        } else {
            self.motion
        };
        let along = (self.motion.normalize_or_zero().dot(nose) + 1.0) / 2.0;
        let level = DRAG.0 + (DRAG.1 - DRAG.0) * along;
        self.motion *= DVec3::new(level, AIR, level);
        coasted + own
    }
}

#[cfg(test)]
mod tests {
    use super::super::phases::{Phase, pace};
    use super::*;
    use crate::entity::definition::apply_pending_definitions;
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::server::{GameServer, ServerConfig};

    const LANDING: Pace = Pace {
        climb: 1.5,
        turn: Turning::Tight,
    };

    /// How a dragon of the vanilla definition flies its rounds: as steep as its
    /// `flying_speed` says.
    fn cruise() -> Pace {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        let name = "minecraft:ender_dragon";
        let dragon = spawn_mob(world, name, DVec3::Y * 90.0, 0.0, SpawnCause::Spawned).unwrap();
        apply_pending_definitions(world);
        pace(world, dragon, Phase::Circling).expect("it flies")
    }

    fn flat() -> Points {
        Points::around(DVec3::ZERO, 73.0, |_| Some(64.0))
    }

    fn numbers(row: &serde_json::Value) -> Vec<f64> {
        let row = row.as_array().unwrap().iter();
        row.map(|number| number.as_f64().unwrap()).collect()
    }

    /// Ten courses of BDS 1.26.71, with and without crystals, each through two points
    /// at least: flown from the same start at the same points, at the pace of a dragon
    /// that was spawned, ours never strays.
    #[test]
    fn a_dragon_keeps_to_the_courses_of_bds() {
        let cruise = cruise();
        let native: serde_json::Value =
            serde_json::from_str(include_str!("testdata/bds-1.26.71-flight.json")).unwrap();
        let runs = native["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 10);
        for run in runs {
            let start = numbers(&run["start"]);
            let mut feet = DVec3::new(start[0], start[1], start[2]);
            let mut flight = Flight {
                yaw: start[3],
                turning: run["turning"].as_f64().unwrap(),
                ..Flight::default()
            };
            let aims = run["steps"].as_array().unwrap().iter().flat_map(|step| {
                let aim = step[1].as_array().map(|_| {
                    let aim = numbers(&step[1]);
                    assert!(POINTS.contains(&(aim[0] as i32, aim[2] as i32)), "{aim:?}");
                    DVec3::new(aim[0], aim[1], aim[2])
                });
                std::iter::repeat_n(aim, step[0].as_u64().unwrap() as usize)
            });
            let mut course = run["course"]
                .as_array()
                .unwrap()
                .iter()
                .map(numbers)
                .peekable();
            for (tick, aim) in aims.enumerate() {
                flight.aim = aim;
                feet += flight.steer(feet, cruise, false);
                let Some(there) = course.next_if(|row| row[0] == (tick + 1) as f64) else {
                    continue;
                };
                let off = feet.distance(DVec3::new(there[1], there[2], there[3]));
                assert!(off < 0.02, "tick {tick}: {off} blocks");
                let turned = wrap(flight.yaw - there[4]).abs();
                assert!(turned < 0.05, "tick {tick}: {turned} degrees");
            }
            assert!(course.next().is_none());
        }
    }

    #[test]
    fn the_points_are_whole_blocks_over_the_ground_and_never_low() {
        let points = Points::around(DVec3::ZERO, 73.0, |at| Some(at.x + 60.0));
        assert_eq!(points.at(0), DVec3::new(40.0, 115.0, 0.0));
        assert_eq!(points.at(1), DVec3::new(28.0, 103.0, 28.0));
        assert_eq!(points.at(8), DVec3::new(20.0, 85.0, 0.0));
        assert_eq!(points.at(5), DVec3::new(-28.0, 73.0, -28.0));
        let nowhere = Points::around(DVec3::ZERO, 73.0, |_| None);
        assert_eq!(nowhere.at(3).y, 73.0);
    }

    /// The ways BDS was seen to take: straight over the middle between the points of
    /// the narrow ring, and by the later of two equally short ones.
    #[test]
    fn ways_go_as_on_bds() {
        for (from, to, way) in [
            (2, 6, vec![2, 9, 11, 6]),
            (1, 5, vec![1, 8, 11, 5]),
            (1, 6, vec![1, 8, 11, 6]),
            (3, 6, vec![3, 10, 11, 6]),
            (10, 1, vec![10, 9, 1]),
            (3, 0, vec![3, 9, 8, 0]),
            (7, 6, vec![7, 6]),
            (6, 6, vec![6]),
        ] {
            assert_eq!(Points::way(from, to), way);
        }
        assert_eq!(flat().nearest(DVec3::new(-0.01, 70.0, -0.7)), 10);
        assert_eq!(flat().nearest(DVec3::new(0.01, 70.0, -0.7)), 11);
    }

    #[test]
    fn rounds_go_from_point_to_point_either_way() {
        assert_eq!(Points::round(1, false, false), 0);
        assert_eq!(Points::round(0, false, false), 7);
        assert_eq!(Points::round(7, true, false), 0);
        // Turned around, BDS goes one on, or three back.
        assert_eq!(Points::round(1, true, true), 0);
        assert_eq!(Points::round(3, false, true), 0);
        // From the narrow ring, as after a landing.
        assert_eq!(Points::round(10, false, false), 1);
    }

    /// A dragon that aims at a spot lands on it, whichever way it looked, within
    /// fifteen seconds: coming down to perch must not circle for ever.
    #[test]
    fn a_landing_dragon_comes_down_on_its_spot() {
        for start in 0..64 {
            let angle = f64::from(start) * 0.7;
            let mut feet = DVec3::new(
                angle.cos() * f64::from(15 + start % 30),
                f64::from(5 + start % 35),
                angle.sin() * f64::from(15 + start % 30),
            );
            let mut flight = Flight {
                yaw: f64::from(start) * 47.0,
                aim: Some(DVec3::ZERO),
                ..Flight::default()
            };
            flight.motion = heading(flight.yaw) * 0.4;
            let landed = (0..300).any(|_| {
                feet += flight.steer(feet, LANDING, false);
                feet.length() < 1.0
            });
            assert!(landed, "from {start}: {feet}");
        }
    }
}
