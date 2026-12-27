//! The hopping walk of a mob with `minecraft:movement.skip` and
//! `minecraft:jump.dynamic` (the rabbit).
//!
//! The mob follows its path with the ordinary move control, but only moves
//! while it hops: at its movement speed times the hop's `distance_scale`
//! ([`SKIP_SPEED_SCALE`]) and `height` up, through the ordinary travel step,
//! whatever its goal's speed. Setting out, it takes the fast hop when its goal
//! walks faster than [`SKIP_FAST_MULTIPLIER`] (tempted, panicking, going to a
//! mate, not strolling); every further hop of the same way is the regular one.
//! Between them it touches the ground for the fast hop's `jump_delay`; the
//! regular one's it rests when it has arrived. A waypoint too high to step
//! onto takes a jump of [`SKIP_STEP_POWER`]. In liquids it moves as any mob,
//! and where it climbs too.
//!
//! The hops are those of BDS 1.26.71 (`docs/research/animals-bds-1.26.71.md`):
//! their speeds to four digits, their heights and their ticks. Provisional:
//! that a regular hop's delay is kept for the end of a way. Two rabbits on
//! their way to each other rested 15 ticks between their hops, and nobody
//! knows why they did. BDS's rabbit does not push itself on in the last ticks
//! of a hop; ours does, and gets six hundredths farther.

use super::control::{Body, MoveControl};
use crate::entity::mob::components::DynamicJump;
use crate::entity::mob::constants::{SKIP_FAST_MULTIPLIER, SKIP_SPEED_SCALE, SKIP_STEP_POWER};

/// The hop a mob is in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hop {
    speed: f32,
}

/// What the skip control keeps between ticks.
#[derive(Debug, Default)]
pub struct SkipState {
    hop: Option<Hop>,
    /// Ticks left on the ground before the next hop.
    rest: u32,
    /// It has hopped on the way it is on.
    underway: bool,
}

impl SkipState {
    /// Replace the walking speed the move control chose with a hop's.
    /// Returns the upward velocity of a hop that starts now.
    pub fn control(
        &mut self,
        jump: &DynamicJump,
        body: &Body,
        movement: &mut MoveControl,
    ) -> Option<f32> {
        if !body.on_ground {
            let gliding = self.hop.filter(|_| movement.wanted.is_some());
            movement.speed = gliding.map_or(0.0, |hop| hop.speed);
            return None;
        }
        let landed = self.hop.take().is_some();
        movement.speed = 0.0;
        let Some(wanted) = movement.wanted else {
            self.underway = false;
            if landed {
                self.rest = jump.regular.jump_delay;
            }
            self.rest = self.rest.saturating_sub(1);
            return None;
        };
        if landed {
            self.rest = jump.fast.jump_delay;
        }
        if self.rest > 0 {
            self.rest -= 1;
            return None;
        }
        let hop = if !self.underway && movement.speed_multiplier > SKIP_FAST_MULTIPLIER {
            jump.fast
        } else {
            jump.regular
        };
        self.underway = true;
        let speed = body.movement * hop.distance_scale * SKIP_SPEED_SCALE;
        self.hop = Some(Hop { speed });
        movement.speed = speed;
        movement.jump_cooldown = 0;
        Some(if wanted.y - body.feet.y > body.step_height {
            SKIP_STEP_POWER
        } else {
            hop.height
        })
    }
}
