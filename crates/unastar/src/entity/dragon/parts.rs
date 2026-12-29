//! The dragon's parts: where its head, neck, body, tail and wings are, and
//! which of them a hit meets.
//!
//! Its definition has one box, 13 blocks wide and 4 high, which is all the clients are
//! told. The parts are Java Edition's. BDS 1.26.71 bears out those of the body and the neck
//! of a perched dragon, block for block of what it clears, and the reach of its wings and
//! its bite; the tail is provisional, and so is where the head begins ([`super::hits`]).
//! The body follows the head's turns and climbs a few ticks late, as the client
//! animates it.

use std::collections::VecDeque;

use glam::DVec3;

use super::flight::{heading, wrap};
use crate::entity::projectile::segment_entry;
use crate::registry::collision::Aabb;

/// Ticks of its course the dragon remembers: the end of its tail is where its
/// body was 16 ticks ago.
const TRAIL: usize = 17;
/// Ticks the body, and the tail's three pieces, follow behind.
const BODY_LATE: usize = 5;
const TAIL_LATE: [usize; 3] = [12, 14, 16];
/// Degrees the body tips for each block it climbed in five ticks.
const TIP: f64 = 10.0;
/// How far below its flying place a perching dragon holds its head.
const DUCK: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Part {
    Head,
    Neck,
    /// What a hit from no direction meets.
    #[default]
    Body,
    Wing,
    Tail,
}

/// The dragon's last yaws and heights, the newest first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Trail(VecDeque<(f64, f64)>);

impl Trail {
    pub fn note(&mut self, yaw: f64, height: f64) {
        self.0.truncate(TRAIL - 1);
        self.0.push_front((yaw, height));
    }

    /// The yaw and height `ago` ticks back, or the oldest it knows.
    fn at(&self, ago: usize) -> (f64, f64) {
        self.0
            .get(ago)
            .or_else(|| self.0.back())
            .copied()
            .unwrap_or_default()
    }
}

/// How the dragon holds itself.
#[derive(Debug, Clone, Copy)]
pub struct Pose<'a> {
    pub feet: DVec3,
    pub yaw: f64,
    pub turning: f64,
    pub trail: &'a Trail,
    pub perched: bool,
}

/// The dragon's parts, the head first.
pub type Parts = [(Part, Aabb); 8];

impl Pose<'_> {
    pub fn parts(&self) -> Parts {
        let (body_yaw, body_height) = self.trail.at(BODY_LATE);
        let (_, height) = self.trail.at(0);
        let (_, before) = self.trail.at(2 * BODY_LATE);
        let (rise, level) = ((body_height - before) * TIP).to_radians().sin_cos();
        let ahead = heading(self.yaw);
        // It turns its head further than its body.
        let nose = heading(self.yaw - self.turning.to_degrees() * 0.01);
        let duck = if self.perched {
            -DUCK
        } else {
            body_height - height
        };
        let front = |far: f64| nose * (far * level) + DVec3::Y * (duck + rise * far);
        // The wings lie across its heading.
        let side = heading(self.yaw + 90.0) * 4.5 + DVec3::Y * 2.0;
        let at =
            |part, by: DVec3, width, height| (part, Aabb::from_feet(self.feet + by, width, height));
        let tail = |piece: usize| {
            let (yaw, height) = self.trail.at(TAIL_LATE[piece]);
            let out = 2.0 * (piece + 1) as f64;
            let behind = heading(self.yaw + wrap(yaw - body_yaw)) * out + ahead * 1.5;
            let lift = height - body_height - (out + 1.5) * rise + 1.5;
            at(Part::Tail, DVec3::Y * lift - behind * level, 2.0, 2.0)
        };
        [
            at(Part::Head, front(6.5), 1.0, 1.0),
            at(Part::Neck, front(5.5), 3.0, 3.0),
            at(Part::Body, ahead * 0.5, 5.0, 3.0),
            at(Part::Wing, side, 4.0, 2.0),
            at(Part::Wing, side.with_y(-side.y) * -1.0, 4.0, 2.0),
            tail(0),
            tail(1),
            tail(2),
        ]
    }
}

/// The part `delta` from `from` meets first, each grown by `grow`, and how much
/// of the way that is.
pub fn met(parts: &Parts, from: DVec3, delta: DVec3, grow: f64) -> Option<(Part, f64)> {
    parts
        .iter()
        .filter_map(|(part, aabb)| {
            let way = segment_entry(&aabb.inflate(DVec3::splat(grow)), from, delta)?;
            Some((*part, way))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The part nearest to `at`, and the square of how far that is.
pub fn nearest(parts: &Parts, at: DVec3) -> (Part, f64) {
    parts
        .iter()
        .map(|(part, aabb)| (*part, at.distance_squared(at.clamp(aabb.min, aabb.max))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(trail: &Trail, yaw: f64) -> Parts {
        Pose {
            feet: DVec3::ZERO,
            yaw,
            turning: 0.0,
            trail,
            perched: false,
        }
        .parts()
    }

    fn middle(aabb: &Aabb) -> DVec3 {
        (aabb.min + aabb.max) / 2.0
    }

    #[test]
    fn the_head_leads_the_tail_follows_and_the_wings_stand_aside() {
        let mut trail = Trail::default();
        for _ in 0..40 {
            trail.note(90.0, 0.0);
        }
        // At yaw 90 it looks east.
        let parts = pose(&trail, 90.0);
        let centres = parts.map(|(_, aabb)| middle(&aabb));
        assert!((centres[0] - DVec3::new(6.5, 0.5, 0.0)).length() < 1.0e-9);
        assert!((centres[2] - DVec3::new(0.5, 1.5, 0.0)).length() < 1.0e-9);
        for (wing, side) in [(centres[3], 1.0), (centres[4], -1.0)] {
            assert!((wing - DVec3::new(0.0, 3.0, 4.5 * side)).length() < 1.0e-9);
        }
        for (piece, far) in [(5, -3.5), (6, -5.5), (7, -7.5)] {
            assert!((centres[piece] - DVec3::new(far, 2.5, 0.0)).length() < 1.0e-9);
        }
        // It holds its head lower as it perches.
        let perched = Pose {
            feet: DVec3::ZERO,
            yaw: 90.0,
            turning: 0.0,
            trail: &trail,
            perched: true,
        };
        assert!((perched.parts()[0].1.min.y + DUCK).abs() < 1.0e-9);
    }

    #[test]
    fn a_line_meets_the_part_in_its_way_and_a_point_finds_the_nearest() {
        let mut trail = Trail::default();
        trail.note(90.0, 0.0);
        let parts = pose(&trail, 90.0);
        let from_ahead = met(&parts, DVec3::new(12.0, 0.5, 0.0), DVec3::X * -10.0, 0.0);
        let (part, way) = from_ahead.unwrap();
        assert_eq!(part, Part::Head);
        assert!((way - 0.5).abs() < 1.0e-9, "{way}");
        let from_behind = met(&parts, DVec3::new(-12.0, 2.0, 0.0), DVec3::X * 20.0, 0.0);
        assert_eq!(from_behind.map(|(part, _)| part), Some(Part::Tail));
        // Between the wing and the neck there is nothing, but in one box.
        let gap = met(&parts, DVec3::new(4.0, 10.0, 4.0), DVec3::Y * -20.0, 0.0);
        assert_eq!(gap, None);
        assert_eq!(nearest(&parts, DVec3::new(0.0, 3.0, 9.0)).0, Part::Wing);
        assert_eq!(nearest(&parts, DVec3::new(9.0, 0.0, 0.0)).0, Part::Head);
    }
}
