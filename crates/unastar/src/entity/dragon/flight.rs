//! How the dragon flies: always forward, turning towards the point it aims at,
//! along ways through three rings of points around its centre.
//!
//! The rings and the turning are Java Edition's, whose dragon the published
//! fields of the Bedrock goals describe number for number (turn speed 0.7, zones
//! of 10 to 150 blocks, one round in eight the other way, charging at 3). How a
//! push becomes speed is fitted to the flight of a dying dragon on BDS 1.26.51:
//! over its 50 ticks these numbers stay within three blocks of it.
//!
//! The dragon's yaw runs against every other actor's: at yaw 0 it looks north.
//! Provisional: Java Edition's does, and bridges between the editions pass it on
//! unchanged.

use std::collections::VecDeque;

use glam::{DVec2, DVec3};

/// The rings, the outermost first: how many points, how far from the centre and
/// how far above the ground.
const RINGS: [(usize, f64, f64); 3] = [(12, 60.0, 5.0), (8, 40.0, 15.0), (4, 20.0, 5.0)];
const OUTER: usize = RINGS[0].0;
const POINTS: usize = RINGS[0].0 + RINGS[1].0 + RINGS[2].0;
/// Two points this near each other are one flight apart: the neighbours on a
/// ring, and those on the rings next to it.
const FLIGHT: f64 = 31.5;

/// The push forward each tick, and the share of its climb that lifts it.
const THRUST: f64 = 0.06;
const LIFT: f64 = 0.1;
/// The motion the air leaves it a tick, and of that across, between these by how
/// well it flies along its nose.
const AIR: f64 = 0.91;
const DRAG: (f64, f64) = (0.8, 0.95);
/// The most degrees of a turn that count, the share of its turning it keeps,
/// and the share of that its yaw follows a tick.
const MAX_TURN: f64 = 50.0;
const TURN_KEPT: f64 = 0.8;
const TURN_SHARE: f64 = 0.1;
/// The speed a thing in its way leaves it.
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

/// Whether the dragon may use the outer ring: only while crystals stand on it.
pub fn first_point(crystals: usize) -> usize {
    if crystals > 0 { 0 } else { OUTER }
}

/// Where `point` is from the centre, and how high over the ground.
pub fn point(point: usize) -> (DVec2, f64) {
    let mut index = point;
    for (count, radius, lift) in RINGS {
        if index < count {
            let angle = std::f64::consts::TAU * index as f64 / count as f64;
            return (DVec2::from_angle(angle) * radius, lift);
        }
        index -= count;
    }
    (DVec2::ZERO, 0.0)
}

fn nearest_of(points: std::ops::Range<usize>, from: DVec2) -> usize {
    let start = points.start;
    points
        .min_by(|&a, &b| {
            let far = |index| point(index).0.distance_squared(from);
            far(a).total_cmp(&far(b))
        })
        .unwrap_or(start)
}

/// The point nearest to `from` (from the centre), of those from `first` on.
pub fn nearest(from: DVec2, first: usize) -> usize {
    nearest_of(first..POINTS, from)
}

/// The next point of a round from `from`: on the outer ring, or without it on
/// the middle one, one on, or (`across`) one on from the opposite side.
pub fn round(from: DVec2, clockwise: bool, across: bool, first: usize) -> usize {
    let (start, count) = if first < OUTER {
        (0, RINGS[0].0)
    } else {
        (OUTER, RINGS[1].0)
    };
    let here = nearest_of(start..start + count, from) - start;
    let there = if across { here + count / 2 } else { here };
    let next = if clockwise {
        there + 1
    } else {
        there + count - 1
    };
    start + next % count
}

/// The shortest way from one point to another over points from `first` on, both
/// ends included.
pub fn way(from: usize, to: usize, first: usize) -> Vec<usize> {
    let mut far = [f64::INFINITY; POINTS];
    let mut before = [usize::MAX; POINTS];
    let mut open: Vec<usize> = (first.min(from)..POINTS)
        .filter(|&at| at >= first || at == from)
        .collect();
    far[from] = 0.0;
    while let Some(slot) = (0..open.len()).min_by(|&a, &b| far[open[a]].total_cmp(&far[open[b]])) {
        let at = open.swap_remove(slot);
        if at == to || far[at].is_infinite() {
            break;
        }
        for &next in &open {
            let step = point(at).0.distance(point(next).0);
            if step <= FLIGHT && far[at] + step < far[next] {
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
    pub fn steer(&mut self, feet: DVec3, pace: Pace, braked: bool) -> DVec3 {
        let Some(aim) = self.aim else {
            self.motion = DVec3::ZERO;
            return DVec3::ZERO;
        };
        let to = aim - feet;
        let across = to.with_y(0.0).length();
        let climb = if across > 0.0 { to.y / across } else { to.y };
        let left = self.motion;
        self.motion.y += climb.clamp(-pace.climb, pace.climb) * LIFT;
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
        let along = (self.motion.normalize_or_zero().dot(nose) + 1.0) / 2.0;
        let level = AIR * (DRAG.0 + (DRAG.1 - DRAG.0) * along);
        // BDS moves it twice a tick: by what the air left of its last motion, and
        // by the new one.
        let step = left + self.motion;
        self.motion *= DVec3::new(level, AIR, level);
        if braked { step * BRAKED } else { step }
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
