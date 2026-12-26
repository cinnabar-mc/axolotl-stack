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
        while let Some(slot) = (0..open.len()).min_by(|&a, &b| far[open[a]].total_cmp(&far[open[b]]))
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
    use super::*;

    const LANDING: Pace = Pace {
        climb: 1.5,
        turn: Turning::Tight,
    };
    const CRUISE: Pace = Pace {
        climb: 0.6,
        turn: Turning::Wide(0.7),
    };

    #[test]
    fn every_point_is_reached_from_every_other_and_only_over_open_ones() {
        for first in [0, OUTER] {
            for from in first..POINTS {
                for to in first..POINTS {
                    let way = way(from, to, first);
                    assert_eq!((way[0], way[way.len() - 1]), (from, to));
                    assert!(way.len() <= 7, "{from} to {to}: {way:?}");
                    assert!(way.iter().all(|&at| at >= first), "{way:?}");
                    for pair in way.windows(2) {
                        let step = point(pair[0]).0.distance(point(pair[1]).0);
                        assert!(step <= FLIGHT, "{pair:?}: {step}");
                    }
                }
            }
        }
    }

    #[test]
    fn rounds_go_from_ring_point_to_ring_point_either_way() {
        for (first, start, count) in [(0, 0, 12), (OUTER, OUTER, 8)] {
            let here = point(start + 3).0;
            assert_eq!(round(here, true, false, first), start + 4);
            assert_eq!(round(here, false, false, first), start + 2);
            let there = start + (3 + count / 2 + 1) % count;
            assert_eq!(round(here, true, true, first), there);
            let last = point(start + count - 1).0;
            assert_eq!(round(last, true, false, first), start);
            assert_eq!(
                round(point(start).0, false, false, first),
                start + count - 1
            );
        }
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

    /// Flying rounds without crystals it keeps between the inner ring and well
    /// inside the outer one, at the speed its drag allows.
    #[test]
    fn rounds_keep_to_their_ring() {
        let (first, _) = point(OUTER);
        let mut feet = DVec3::new(first.x, 25.0, first.y);
        let mut flight = Flight {
            clockwise: true,
            ..Flight::default()
        };
        for tick in 0..3000 {
            if flight.passed(feet, (10.0, 150.0)) {
                let next = round(DVec2::new(feet.x, feet.z), true, false, OUTER);
                let (at, lift) = point(next);
                flight.straight_to(DVec3::new(at.x, lift + 10.0, at.y));
            }
            feet += flight.steer(feet, CRUISE, false);
            let far = feet.with_y(0.0).length();
            assert!(tick < 400 || (30.0..=60.0).contains(&far), "{tick}: {far}");
            assert!(flight.motion.length() < 1.3, "{}", flight.motion);
        }
    }
}
