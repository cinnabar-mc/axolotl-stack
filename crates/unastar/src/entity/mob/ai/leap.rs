//! `minecraft:behavior.leap_at_target`: jump at the target.
//!
//! The goal may start while the mob has a target whose squared distance
//! from the mob's feet to the target's position (a player's eyes) lies in
//! [`LEAP_MIN_DISTANCE_SQ`]`..=`[`LEAP_MAX_DISTANCE_SQ`], it stands on the
//! ground when `must_be_on_ground`, and one roll in [`LEAP_CHANCE`] passes. It never
//! starts in the tick the mob takes its target (BDS 1.26.71, 342 leaps of dropped
//! spiders and cave spiders, `testdata/bds-1.26.71-spider-leaps.json`).
//! Starting sets the mob's velocity to [`LEAP_HORIZONTAL_SPEED`] along the
//! horizontal direction to the target plus [`LEAP_KEEPS`] of its own
//! horizontal motion, and `yd` up, in place of the travel step's; the goal
//! then runs until the mob is on the ground again.
//!
//! It needs the move control, which `behavior.melee_box_attack` (a higher
//! priority for the spider) holds while it chases. A chase cannot start in
//! mid-air (`melee`), so a spider leaps when it takes its target there: as
//! BDS 1.26.51's spiders did, 4 times in 100 cycles of the `leap` sweep
//! (right after they turned angry, knocked into the air) and twice in 10
//! chases (one jumping as it took its target, one shot out of a jump by a
//! skeleton and turning on its target again).

use glam::DVec3;
use rand::Rng;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::components::Velocity;
use crate::entity::mob::components::LeapAtTargetGoal;
use crate::entity::mob::constants::{
    LEAP_CHANCE, LEAP_HORIZONTAL_SPEED, LEAP_KEEPS, LEAP_MAX_DISTANCE_SQ, LEAP_MIN_DISTANCE_SQ,
};
use crate::entity::mob::state::AttackTarget;

/// The velocity a leap from `feet` at a target at `target` gives a mob
/// moving at `velocity`.
fn leap_velocity(feet: DVec3, velocity: DVec3, target: DVec3, yd: f32) -> DVec3 {
    let toward = DVec3::new(target.x - feet.x, 0.0, target.z - feet.z);
    let horizontal = toward.normalize_or_zero() * LEAP_HORIZONTAL_SPEED + velocity * LEAP_KEEPS;
    DVec3::new(horizontal.x, f64::from(yd), horizontal.z)
}

impl GoalContext<'_> {
    fn leap_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    pub(super) fn leap_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LeapAtTargetGoal>() else {
            return false;
        };
        let Some(target) = self.leap_target() else {
            return false;
        };
        // The mirror of last tick's target.
        let taken = self.world.get::<AttackTarget>(self.entity);
        if taken.is_none_or(|taken| taken.0 != target.entity) {
            return false;
        }
        let distance_sq = self.body.feet.distance_squared(target.pos);
        if !(LEAP_MIN_DISTANCE_SQ..=LEAP_MAX_DISTANCE_SQ).contains(&distance_sq) {
            return false;
        }
        if goal.must_be_on_ground && !self.body.on_ground {
            return false;
        }
        if self.rng.gen_range(0..LEAP_CHANCE) != 0 {
            return false;
        }
        if goal.set_persistent && target.player {
            self.effects.persistent = true;
        }
        true
    }

    pub(super) fn leap_start(&mut self) {
        let (Some(goal), Some(target)) = (self.config::<LeapAtTargetGoal>(), self.leap_target())
        else {
            return;
        };
        let velocity = self
            .config::<Velocity>()
            .map_or(DVec3::ZERO, |velocity| velocity.0);
        self.effects.leap = Some(leap_velocity(self.body.feet, velocity, target.pos, goal.yd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `normal/approach-1` of BDS 1.26.51's spiders: one that jumped as it
    /// took its target leapt at tick 43, falling away from the player. Its
    /// leap step is our leap from where and how fast it was.
    #[test]
    fn a_spider_leaping_in_mid_air_keeps_its_motion_like_bds() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("testdata/bds-1.26.51-spider.json")).unwrap();
        let item = fixture["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["key"] == "normal/approach-1")
            .unwrap();
        let feet = |tick: u64| {
            let row = item["moves"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row[0] == tick)
                .unwrap();
            assert_eq!(row[4], false, "in the air at tick {tick}");
            DVec3::new(
                row[1].as_f64().unwrap(),
                row[2].as_f64().unwrap(),
                row[3].as_f64().unwrap(),
            )
        };
        let player = item["player"].as_array().unwrap();
        let eyes = DVec3::new(
            player[0].as_f64().unwrap(),
            player[1].as_f64().unwrap() + crate::entity::PLAYER_EYE_HEIGHT,
            player[2].as_f64().unwrap(),
        );
        // Air friction follows the move.
        let velocity = (feet(42) - feet(41)) * 0.91;
        let leap = leap_velocity(feet(42), velocity, eyes, 0.4);
        let bds = feet(43) - feet(42);
        assert!((leap - bds).length() < 1.0e-3, "{leap} vs BDS {bds}");
        let distance_sq = feet(42).distance_squared(eyes);
        assert!((LEAP_MIN_DISTANCE_SQ..=LEAP_MAX_DISTANCE_SQ).contains(&distance_sq));
    }

    /// What BDS 1.26.71's dropped spiders and cave spiders did
    /// (`tools/bds-gametest/scenarios/monster_spiders.js`).
    #[derive(serde::Deserialize)]
    struct Dropped {
        /// Kind, ticks since it took its target, from its feet to the player's, its
        /// velocity (after gravity, before the air's friction) and its leap step.
        leaps: Vec<(String, u32, [f64; 3], [f64; 3], [f64; 3])>,
        /// Lower bound of a half block of distance, ticks it fell there, leaps.
        by_distance: Vec<(f64, u32, u32)>,
        /// Ticks since it took its target, ticks 2 to 4 blocks away, leaps.
        by_ticks: Vec<(u32, u32, u32)>,
    }

    #[test]
    fn dropped_spiders_leap_like_bds_1_26_71() {
        let bds: Dropped =
            serde_json::from_str(include_str!("../testdata/bds-1.26.71-spider-leaps.json"))
                .unwrap();
        for kind in ["spider", "cave_spider"] {
            assert!(bds.leaps.iter().filter(|leap| leap.0 == kind).count() > 100);
        }
        let mut outside = 0;
        for (kind, _, way, velocity, step) in &bds.leaps {
            let [way, velocity, step] = [way, velocity, step].map(|v| DVec3::from_array(*v));
            let eyes = way + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
            let ours = leap_velocity(DVec3::ZERO, velocity * 0.91, eyes, 0.4);
            assert!((ours - step).length() < 1.0e-3, "{kind}: {ours} vs {step}");
            let range = LEAP_MIN_DISTANCE_SQ..=LEAP_MAX_DISTANCE_SQ;
            outside += u32::from(!range.contains(&eyes.length_squared()));
        }
        // One of 342 leapt from 1.17: the player had just been pushed.
        assert_eq!(outside, 1);
        // They fell long enough outside the range to have leapt there.
        let (short, far) = bds.by_distance.iter().fold((0, 0), |(short, far), row| {
            (
                short + if row.0 < 2.0 { row.1 } else { 0 },
                far + if row.0 >= 4.0 { row.1 } else { 0 },
            )
        });
        assert!(short > 500 && far > 5000);
        // Never in the tick it takes its target; from the second after on, one
        // roll in five.
        assert_eq!((bds.by_ticks[0].0, bds.by_ticks[0].2), (0, 0));
        assert!(bds.by_ticks[0].1 > 400);
        let (ticks, leaps) = bds
            .by_ticks
            .iter()
            .filter(|row| row.0 >= 2)
            .fold((0, 0), |(ticks, leaps), row| (ticks + row.1, leaps + row.2));
        let rate = f64::from(leaps) / f64::from(ticks);
        let ours = 1.0 / f64::from(LEAP_CHANCE);
        let error = (ours * (1.0 - ours) / f64::from(ticks)).sqrt();
        assert!((rate - ours).abs() < 2.0 * error, "{rate} vs {ours}");
    }
}
