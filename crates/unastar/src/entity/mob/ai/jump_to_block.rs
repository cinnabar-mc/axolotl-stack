//! `minecraft:behavior.jump_to_block`: long jumps onto blocks that are far
//! to walk to, or cannot be walked to at all (the goat).
//!
//! After each cooldown (the first one too: BDS 1.26.51's goats sat in a pit
//! three blocks deep for 947 and 1,083 ticks, inside the authored 30 to 60
//! seconds, before they jumped out) a mob standing on the ground tries one
//! random spot of its search box a tick, [`JUMP_TO_BLOCK_TRIES`] in all. A
//! spot will do when the mob fits there, stands dry, is at least
//! `minimum_distance` away and is not reached by a walk of fewer than
//! `minimum_path_length` steps, and when a launch at [`JUMP_TO_BLOCK_ANGLE`]
//! lands on it below `max_velocity` without touching a block. The mob stands
//! [`JUMP_TO_BLOCK_WINDUP_TICKS`], then is thrown there with `JUMP_GOAL_JUMP`
//! raised until it lands. In flight only gravity slows it: BDS 1.26.71's goats
//! crossed 0.149 to 0.217 blocks every tick of their 19 to 32 and lost 0.08 a
//! tick upwards.
//!
//! With `preferred_blocks` a try looks only at spots on one of them with
//! `preferred_blocks_chance`, and none is ever on a `forbidden_blocks` one.
//!
//! The choice of the spot is provisional (Java Edition's long jump). On BDS the
//! shrunken box hangs in the middle of the body, so that a goat starts 0.26
//! blocks higher and lands as much lower; here its feet stay where they are.

use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::GoalContext;
use super::path::ground_below;
use crate::entity::mob::components::{JumpToBlockGoal, NamedBlocks};
use crate::entity::mob::constants::{
    JUMP_TO_BLOCK_ANGLE, JUMP_TO_BLOCK_CLEARANCE, JUMP_TO_BLOCK_MAX_TICKS, JUMP_TO_BLOCK_SAMPLES,
    JUMP_TO_BLOCK_SOUND, JUMP_TO_BLOCK_TRIES, JUMP_TO_BLOCK_WINDUP_TICKS, LIVING_GRAVITY,
};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::{collides_with_blocks, living_liquid};
use crate::registry::collision::Aabb;

/// A try for a preferred block looks at this many times as many spots.
const JUMP_TO_BLOCK_PICKY_FACTOR: u32 = 8;

/// Launch speeds are tried in steps of one over this, blocks a tick.
const SPEED_STEPS: f64 = 20.0;

/// A path that ends this close to a spot ends in its block.
const SAME_BLOCK: f64 = 1.0;

/// Runtime state of the jump-to-block goal.
#[derive(Debug, Default)]
pub struct JumpState {
    /// The tick the goal may look for a spot again; drawn when first asked.
    ready_tick: Option<u64>,
    /// Spots left to try before the next cooldown.
    tries: u32,
    launch: DVec3,
    /// Ticks the mob still stands before it jumps.
    stands: u32,
    /// Ticks the mob has flown.
    flown: u32,
    boxes: Vec<Aabb>,
}

/// How far a body thrown off the ground at `velocity` has come after each
/// tick of its flight.
fn flight(mut velocity: DVec3) -> impl Iterator<Item = DVec3> {
    let mut at = DVec3::ZERO;
    std::iter::repeat_with(move || {
        at += velocity;
        velocity.y -= LIVING_GRAVITY;
        at
    })
    .take(JUMP_TO_BLOCK_MAX_TICKS as usize)
}

/// The slowest launch at least [`JUMP_TO_BLOCK_ANGLE`] steep and no faster
/// than `max` that lands `delta` away.
fn launch_velocity(delta: DVec3, max: f64) -> Option<DVec3> {
    let across = delta.with_y(0.0);
    let distance = across.length();
    let (rise, run) = JUMP_TO_BLOCK_ANGLE.to_radians().sin_cos();
    (1..=(max * SPEED_STEPS) as u32).find_map(|step| {
        let speed = f64::from(step) / SPEED_STEPS;
        let (mut last, mut peak) = (0.0, 0.0f64);
        // With a unit of horizontal speed: `at.x` is how far it carries.
        for at in flight(DVec3::new(1.0, speed * rise, 0.0)) {
            if at.y < last && at.y <= delta.y {
                let needed = distance / at.x;
                let lands = peak >= delta.y + JUMP_TO_BLOCK_CLEARANCE && needed <= speed * run;
                return lands.then(|| across / distance * needed + DVec3::Y * (speed * rise));
            }
            peak = peak.max(at.y);
            last = at.y;
        }
        None
    })
}

impl GoalContext<'_> {
    pub(super) fn jump_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<JumpToBlockGoal>() else {
            return false;
        };
        let ready = match self.states.jump.ready_tick {
            Some(ready) => ready,
            None => {
                let ready = self.tick + goal.cooldown.draw(self.rng);
                self.states.jump.tries = JUMP_TO_BLOCK_TRIES;
                *self.states.jump.ready_tick.insert(ready)
            }
        };
        if self.tick < ready || !self.body.on_ground || self.body.liquid.is_some() {
            return false;
        }
        self.states.jump.tries -= 1;
        if self.states.jump.tries == 0 {
            self.states.jump.ready_tick = None;
        }
        let Some(spot) = self.jump_spot(goal) else {
            return false;
        };
        match self.jump_launch(goal, spot) {
            Some(launch) => {
                self.states.jump.launch = launch;
                true
            }
            None => false,
        }
    }

    /// A random block of the search box worth jumping to. At most one path
    /// is searched for.
    fn jump_spot(&mut self, goal: &JumpToBlockGoal) -> Option<DVec3> {
        let origin = self.body.feet.floor().as_ivec3();
        let picky = !goal.preferred.is_empty() && self.rng.r#gen::<f32>() < goal.preferred_chance;
        // Few blocks are preferred ones, and a look at one block is cheap.
        let samples = if picky {
            JUMP_TO_BLOCK_SAMPLES * JUMP_TO_BLOCK_PICKY_FACTOR
        } else {
            JUMP_TO_BLOCK_SAMPLES
        };
        for _ in 0..samples {
            let offset = IVec3::new(
                self.rng.gen_range(-goal.reach_xz..=goal.reach_xz),
                self.rng.gen_range(-goal.reach_y..=goal.reach_y),
                self.rng.gen_range(-goal.reach_xz..=goal.reach_xz),
            );
            if offset.x == 0 && offset.z == 0 {
                continue;
            }
            let cell = origin + offset;
            if picky && !self.holds(&goal.preferred, cell) {
                continue;
            }
            let point = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
            let Some(spot) =
                ground_below(self.world, self.physics, point, &mut self.states.jump.boxes)
            else {
                continue;
            };
            let landed = Aabb::from_feet(spot, self.body.width, self.body.height);
            if spot.distance(self.body.feet) < goal.minimum_distance
                || collides_with_blocks(self.world, landed)
                || living_liquid(self.world, landed).is_some()
                // The block under its feet: a lily pad, not the water below it.
                || self.holds(&goal.forbidden, (spot - DVec3::Y * 0.01).floor().as_ivec3())
            {
                continue;
            }
            // The path starts with the block the mob stands on. An amphibious
            // mob's may end short of the spot, which it then cannot walk to.
            let near = self.path_to(spot) && {
                let route = &self.states.staging.waypoints;
                route.len() <= goal.minimum_path_length
                    && route
                        .last()
                        .is_some_and(|end| end.feet.distance(spot) < SAME_BLOCK)
            };
            return (!near).then_some(spot);
        }
        None
    }

    /// Whether `cell` holds one of `blocks`.
    fn holds(&self, blocks: &NamedBlocks, cell: IVec3) -> bool {
        self.world
            .block_at(cell)
            .is_some_and(|state| blocks.contains(state))
    }

    /// The launch that lands on `spot` with nothing in the way.
    fn jump_launch(&self, goal: &JumpToBlockGoal, spot: DVec3) -> Option<DVec3> {
        let delta = spot - self.body.feet;
        launch_velocity(delta, goal.max_velocity)
            .filter(|&launch| self.flight_clear(launch, delta, goal.flying_size))
    }

    /// Whether the mob's box, `size` times its own, flies free until it comes
    /// down on `delta`.
    fn flight_clear(&self, launch: DVec3, delta: DVec3, size: f64) -> bool {
        let (width, height) = (self.body.width * size, self.body.height * size);
        let body = Aabb::from_feet(self.body.feet, width, height);
        let mut last = DVec3::ZERO;
        for at in flight(launch) {
            if at.y < last.y && at.y <= delta.y {
                return true;
            }
            let blocked = [(last + at) / 2.0, at]
                .into_iter()
                .any(|by| collides_with_blocks(self.world, body.offset(by)));
            if blocked {
                return false;
            }
            last = at;
        }
        false
    }

    pub(super) fn jump_start(&mut self) {
        self.nav.stop(self.movement);
        self.states.jump.flown = 0;
        self.states.jump.stands = JUMP_TO_BLOCK_WINDUP_TICKS;
    }

    pub(super) fn jump_can_continue(&self) -> bool {
        self.body.liquid.is_none()
            && (self.states.jump.flown == 0
                || !self.body.on_ground && self.states.jump.flown < JUMP_TO_BLOCK_MAX_TICKS)
    }

    pub(super) fn jump_tick(&mut self) {
        if self.states.jump.stands > 0 {
            self.states.jump.stands -= 1;
            return;
        }
        if self.states.jump.flown == 0 {
            self.effects.flags.push((actor_flags::JUMP_GOAL_JUMP, true));
            self.effects.sounds.push(JUMP_TO_BLOCK_SOUND.into());
        }
        // No drag: the speed is what it left the ground with, less the pull.
        let fallen = LIVING_GRAVITY * f64::from(self.states.jump.flown);
        self.effects.leap = Some(self.states.jump.launch - DVec3::Y * fallen);
        self.states.jump.flown += 1;
    }

    pub(super) fn jump_stop(&mut self) {
        self.effects
            .flags
            .push((actor_flags::JUMP_GOAL_JUMP, false));
        self.states.jump.ready_tick = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feet to landing on level ground, up and down: within the last move of
    /// the spot, at most `max` fast, and as steep as BDS's.
    #[test]
    fn a_launch_lands_where_it_was_aimed() {
        for delta in [
            DVec3::new(2.0, 3.0, 0.0),
            DVec3::new(-2.0, 0.0, 1.0),
            DVec3::new(1.0, -4.0, 2.0),
        ] {
            let launch = launch_velocity(delta, 1.5).expect("a jump");
            assert!(launch.length() <= 1.5 + 1.0e-9, "{launch}");
            let steep = launch.y.atan2(launch.with_y(0.0).length()).to_degrees();
            assert!(steep >= JUMP_TO_BLOCK_ANGLE - 1.0e-6, "{steep}");
            let mut last = DVec3::ZERO;
            let end = flight(launch)
                .find(|at| std::mem::replace(&mut last, *at).y > at.y && at.y <= delta.y)
                .expect("it lands");
            let miss = (end - delta).with_y(0.0).length();
            assert!(miss < 1.0e-9, "{delta}: misses by {miss}");
        }
        // Too far for the fastest launch.
        assert!(launch_velocity(DVec3::new(12.0, 0.0, 0.0), 1.5).is_none());
    }

    /// The four jumps of BDS 1.26.71's goats: how far across and up they went,
    /// how fast across, and how long. Theirs were as fast to within a step of
    /// the search here.
    #[test]
    fn goats_jump_as_on_bds() {
        for (delta, across, ticks) in [
            (DVec3::new(-3.46, 3.0, 5.06), 0.211, 29),
            (DVec3::new(-4.86, 0.0, -4.96), 0.217, 32),
            (DVec3::new(-1.46, 3.0, 5.11), 0.197, 27),
            (DVec3::new(2.74, 3.0, -0.74), 0.149, 19),
        ] {
            let launch = launch_velocity(delta, 1.5).expect("a jump");
            let speed = launch.with_y(0.0).length();
            assert!((speed - across).abs() < 0.015, "{delta}: {speed}");
            let flown = delta.with_y(0.0).length() / speed;
            assert!((flown - f64::from(ticks)).abs() <= 2.0, "{delta}: {flown}");
        }
    }
}
