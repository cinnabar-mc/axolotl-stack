//! The wither's goals and flight.
//!
//! - `behavior.wither_target_highest_damage`: of those who hurt it, the one
//!   who did most is its target, before any other target goal.
//! - `behavior.wither_random_attack_pos_goal`: its three heads shoot. The
//!   middle one shoots at the target; each side head looks for a mob or player
//!   of its own that the wither may attack, and one that finds none for a while
//!   shoots a blue skull at a random point nearby.
//! - `behavior.look_at_target`.
//! - With a target it flies ([`fly`]): over it until the wither is armoured,
//!   then at its height, and no nearer than a few blocks.
//!
//! The components say no more than what they are for; the numbers are Java
//! Edition's (`mob::constants`, all provisional). Which skull each head
//! shoots shows in the actor data the client turns the heads by.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;

use super::goals::{Goal, GoalContext, view_range};
use super::targeting::{Candidate, TargetSource};
use crate::entity::mob::boss::wither::{Growing, Wither};
use crate::entity::mob::components::{
    HighestDamageGoal, LookAtTargetGoal, NearestAttackableTargetGoal, WitherSkullsGoal,
};
use crate::entity::mob::constants::{
    LOOK_AT_PLAYER_HEAD_TURN, WITHER_BLUE_CHANCE, WITHER_FLIGHT_DRAG, WITHER_FLIGHT_SPEED,
    WITHER_HEAD_LOOK_TICKS, WITHER_HEAD_RANGE, WITHER_HEAD_RELOAD_TICKS, WITHER_HEAD_SEARCH,
    WITHER_HOVER_ABOVE, WITHER_IDLE_LOOKS, WITHER_NEAR, WITHER_RANDOM_AIM, WITHER_SKULL_INTERVAL,
    WITHER_SKULL_RANGE,
};
use crate::world::rules::Difficulty;

/// Actors a side head checks when it looks for a target: each costs a sight
/// line.
const HEAD_TRIES: usize = 4;
/// Where the heads are: the middle one's height and the side ones', and how
/// far these stand out.
const HEAD_HEIGHT: f64 = 3.0;
const SIDE_HEAD_HEIGHT: f64 = 2.2;
const SIDE_HEAD_ASIDE: f64 = 1.3;

/// A side head.
#[derive(Debug, Default, Clone, Copy)]
struct Head {
    target: Option<Entity>,
    /// The tick it looks or shoots again.
    ready: u64,
    /// Looks without a target.
    idle: u32,
}

/// Runtime state of the wither's goals.
#[derive(Debug, Default)]
pub struct WitherState {
    /// The tick the middle head shoots again.
    ready: u64,
    sides: [Head; 2],
    /// The targets the viewers know of.
    shown: [Option<Entity>; 3],
    look_ticks: i32,
}

/// A skull a head shoots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkullShot {
    pub from: DVec3,
    pub at: DVec3,
    /// The slow blue skull that breaks harder blocks.
    pub blue: bool,
}

/// The velocity of a wither at `feet` after its own push this tick, for a
/// target standing at `target`.
pub fn fly(velocity: DVec3, feet: DVec3, target: Option<DVec3>, armoured: bool) -> DVec3 {
    let mut velocity = velocity;
    velocity.y *= WITHER_FLIGHT_DRAG;
    let Some(target) = target else {
        return velocity;
    };
    let above = if armoured { 0.0 } else { WITHER_HOVER_ABOVE };
    if feet.y < target.y + above {
        velocity.y = velocity.y.max(0.0);
        velocity.y += WITHER_FLIGHT_SPEED - velocity.y * WITHER_FLIGHT_DRAG;
    }
    let across = (target - feet).with_y(0.0);
    if across.length_squared() > WITHER_NEAR * WITHER_NEAR {
        let push = across.normalize() * WITHER_FLIGHT_SPEED;
        velocity.x += push.x - velocity.x * WITHER_FLIGHT_DRAG;
        velocity.z += push.z - velocity.z * WITHER_FLIGHT_DRAG;
    }
    velocity
}

/// A wait of `(least, spread)` ticks.
fn wait((least, spread): (u32, u32), rng: &mut impl Rng) -> u64 {
    u64::from(least + rng.gen_range(0..spread.max(1)))
}

impl GoalContext<'_> {
    pub(super) fn wither_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::HighestDamage => self.strongest_can_start(),
            Goal::WitherSkulls => {
                self.config::<WitherSkullsGoal>().is_some() && self.config::<Growing>().is_none()
            }
            _ => self.look_at_target_can_start(),
        }
    }

    pub(super) fn wither_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::HighestDamage => self.strongest_can_continue(),
            Goal::WitherSkulls => self.config::<WitherSkullsGoal>().is_some(),
            _ => self.states.wither.look_ticks > 0 && self.wither_target().is_some(),
        }
    }

    pub(super) fn wither_start(&mut self, goal: Goal) {
        match goal {
            Goal::HighestDamage => {
                if let Some(goal) = self.config::<HighestDamageGoal>() {
                    self.start_staged_target(&goal.base, TargetSource::HighestDamage);
                }
            }
            Goal::WitherSkulls => {
                self.states.wither.ready = self.tick + u64::from(WITHER_SKULL_INTERVAL);
            }
            _ => {
                let ticks = self
                    .config::<LookAtTargetGoal>()
                    .map_or((0, 0), |goal| goal.0.look_ticks);
                self.states.wither.look_ticks = view_range(ticks, self.rng);
            }
        }
    }

    pub(super) fn wither_stop(&mut self, goal: Goal) {
        match goal {
            Goal::HighestDamage => self.target_stop(TargetSource::HighestDamage),
            Goal::WitherSkulls => {
                self.states.wither.sides = Default::default();
                self.show_heads(None);
            }
            _ => self.states.wither.look_ticks = 0,
        }
    }

    pub(super) fn wither_tick(&mut self, goal: Goal) {
        match goal {
            Goal::HighestDamage => self.target_tick(),
            Goal::WitherSkulls => self.skulls_tick(),
            _ => {
                if let Some(target) = self.wither_target() {
                    self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
                }
                self.states.wither.look_ticks -= 1;
            }
        }
    }

    fn wither_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    // ----- behavior.wither_target_highest_damage -----

    /// The one of those who hurt the mob most that it may attack, staged as
    /// its next target.
    fn strongest_can_start(&mut self) -> bool {
        let (Some(goal), Some(wither)) =
            (self.config::<HighestDamageGoal>(), self.config::<Wither>())
        else {
            return false;
        };
        wither
            .attackers()
            .into_iter()
            .any(|attacker| self.stage_if_accepted(&goal.base, attacker))
    }

    fn strongest_can_continue(&mut self) -> bool {
        let (Some(goal), Some(wither)) =
            (self.config::<HighestDamageGoal>(), self.config::<Wither>())
        else {
            return false;
        };
        if !self.keep_target(&goal.base) {
            return false;
        }
        // Another did more by now: start over with that one.
        let strongest = wither
            .attackers()
            .into_iter()
            .find(|attacker| Candidate::of(self.world, *attacker).is_some());
        if strongest == self.states.targets.target {
            return true;
        }
        let taken = strongest.is_some_and(|actor| self.stage_if_accepted(&goal.base, actor));
        !taken
    }

    // ----- behavior.look_at_target -----

    fn look_at_target_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LookAtTargetGoal>() else {
            return false;
        };
        let Some(target) = self.wither_target() else {
            return false;
        };
        let range = f64::from(goal.0.look_distance);
        target.pos.distance_squared(self.body.feet) <= range * range
            && self.eye_in_view(&goal.0, target.eye)
            && self.rng.r#gen::<f32>() < goal.0.probability
    }

    // ----- behavior.wither_random_attack_pos_goal -----

    /// Where `head` (0 the middle one) shoots from.
    fn head_at(&self, head: usize) -> DVec3 {
        if head == 0 {
            return self.body.feet + DVec3::Y * HEAD_HEIGHT;
        }
        let turn = f64::from(self.yaw).to_radians() + std::f64::consts::PI * (head as f64 - 1.0);
        self.body.feet
            + DVec3::new(
                turn.cos() * SIDE_HEAD_ASIDE,
                SIDE_HEAD_HEIGHT,
                turn.sin() * SIDE_HEAD_ASIDE,
            )
    }

    fn shoot_skull(&mut self, head: usize, at: DVec3, blue: bool) {
        let from = self.head_at(head);
        self.effects.skulls.push(SkullShot { from, at, blue });
    }

    fn skulls_tick(&mut self) {
        let target = self.wither_target();
        if let Some(target) = target
            && self.tick >= self.states.wither.ready
            && target.feet().distance(self.body.feet) <= WITHER_SKULL_RANGE
            && self.sees(&target)
        {
            self.states.wither.ready = self.tick + u64::from(WITHER_SKULL_INTERVAL);
            let blue = self.rng.r#gen::<f32>() < WITHER_BLUE_CHANCE;
            self.shoot_skull(0, middle(&target), blue);
        }
        for side in 0..2 {
            if self.tick >= self.states.wither.sides[side].ready {
                self.side_head(side);
            }
        }
        self.show_heads(target.map(|target| target.entity));
    }

    /// A side head's turn: shoot at its target, or look for one.
    fn side_head(&mut self, side: usize) {
        let mut head = self.states.wither.sides[side];
        head.ready = self.tick + wait(WITHER_HEAD_LOOK_TICKS, self.rng);
        let target = head.target.and_then(|target| self.head_target(target));
        if let Some(target) = target {
            head.ready = self.tick + wait(WITHER_HEAD_RELOAD_TICKS, self.rng);
            head.idle = 0;
            self.shoot_skull(side + 1, middle(&target), false);
        } else {
            head.target = self.find_head_target();
            head.idle += 1;
            let difficulty = self.world.get_resource::<Difficulty>();
            if head.idle > WITHER_IDLE_LOOKS
                && matches!(difficulty, Some(Difficulty::Normal | Difficulty::Hard))
            {
                head.idle = 0;
                let (across, up) = WITHER_RANDOM_AIM;
                let aim = DVec3::new(
                    self.rng.gen_range(-across..across),
                    self.rng.gen_range(-up..up),
                    self.rng.gen_range(-across..across),
                );
                self.shoot_skull(side + 1, self.body.feet + aim, true);
            }
        }
        self.states.wither.sides[side] = head;
    }

    /// `actor` while a side head may shoot at it.
    fn head_target(&mut self, actor: Entity) -> Option<Candidate> {
        let goal = self.config::<NearestAttackableTargetGoal>()?;
        let target = Candidate::of(self.world, actor)?;
        let near = target.feet().distance(self.body.feet) <= WITHER_HEAD_RANGE;
        (near && self.can_attack(&goal.base, &target, false).is_some()).then_some(target)
    }

    /// A random actor around the wither that its target goal would take.
    fn find_head_target(&mut self) -> Option<Entity> {
        let (across, up) = WITHER_HEAD_SEARCH;
        let area = self.aabb().inflate(DVec3::new(across, up, across));
        let nearby = self.nearby;
        let mut around: Vec<Entity> = nearby
            .players_within(self.body.feet, across)
            .map(|player| player.entity)
            .chain(nearby.mobs_in(area).map(|mob| mob.entity))
            .filter(|&actor| actor != self.entity)
            .collect();
        for _ in 0..HEAD_TRIES.min(around.len()) {
            let picked = around.swap_remove(self.rng.gen_range(0..around.len()));
            if self.head_target(picked).is_some() {
                return Some(picked);
            }
        }
        None
    }

    /// Tell the viewers what each head looks at, when that changed.
    fn show_heads(&mut self, middle: Option<Entity>) {
        let [left, right] = self.states.wither.sides.map(|head| head.target);
        let targets = [middle, left, right];
        if self.states.wither.shown != targets {
            self.states.wither.shown = targets;
            self.effects.heads = Some(targets);
        }
    }
}

/// The middle of the target's box, where a skull aims.
fn middle(target: &Candidate) -> DVec3 {
    (target.aabb.min + target.aabb.max) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flown by [`fly`] and the living step's gravity and drag, an unarmoured
    /// wither ends up above its target and an armoured one level with it, both
    /// some blocks off.
    #[test]
    fn a_wither_hovers_over_its_target_until_it_is_armoured() {
        let target = DVec3::new(20.0, 64.0, 0.0);
        for (armoured, heights) in [(false, 67.0..71.0), (true, 62.0..66.0)] {
            let (mut feet, mut velocity) = (DVec3::new(0.0, 64.0, 0.0), DVec3::ZERO);
            for _ in 0..400 {
                velocity = fly(velocity, feet, Some(target), armoured);
                feet += velocity;
                velocity.y = (velocity.y - 0.08) * 0.98;
                velocity.x *= 0.91;
                velocity.z *= 0.91;
            }
            assert!(heights.contains(&feet.y), "armoured {armoured}: {feet}");
            let across = (target - feet).with_y(0.0).length();
            assert!((0.5..=4.0).contains(&across), "armoured {armoured}: {feet}");
        }
    }
}
