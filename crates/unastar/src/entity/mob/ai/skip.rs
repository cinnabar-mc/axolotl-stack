//! The hopping walk of a mob with `minecraft:movement.skip` and
//! `minecraft:jump.dynamic` (the rabbit).
//!
//! The mob follows its path with the ordinary move control, but only moves
//! while it hops: on the ground it rests `jump_delay` ticks, then hops at
//! its movement speed times the hop's `distance_scale`
//! ([`SKIP_SPEED_SCALE`]) and `height` up, through the ordinary travel step.
//! It hops fast when its goal walks faster than [`SKIP_FAST_MULTIPLIER`]
//! (fleeing, panicking, tempted) and slowly otherwise (strolling). A
//! waypoint too high to step onto takes an ordinary jump. In liquids it
//! moves as any mob, and where it climbs too.
//!
//! The threshold, the speed and where the delay counts from are provisional
//! (`mob::constants`): the pack gives the numbers of the two hops, and
//! nobody has measured how BDS uses them.

use super::control::{Body, MoveControl};
use crate::entity::mob::components::DynamicJump;
use crate::entity::mob::constants::{DEFAULT_JUMP_POWER, SKIP_FAST_MULTIPLIER, SKIP_SPEED_SCALE};

/// The hop a mob is in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hop {
    speed: f32,
    /// Ticks it rests once it lands.
    rest: u32,
}

/// What the skip control keeps between ticks.
#[derive(Debug, Default)]
pub struct SkipState {
    hop: Option<Hop>,
    /// Ticks left on the ground before the next hop.
    rest: u32,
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
        if let Some(landed) = self.hop.take() {
            self.rest = landed.rest;
        }
        movement.speed = 0.0;
        if self.rest > 0 {
            self.rest -= 1;
            return None;
        }
        let wanted = movement.wanted?;
        let hop = if movement.speed_multiplier > SKIP_FAST_MULTIPLIER {
            jump.fast
        } else {
            jump.regular
        };
        let speed = body.movement * hop.distance_scale * SKIP_SPEED_SCALE;
        self.hop = Some(Hop {
            speed,
            rest: hop.jump_delay,
        });
        movement.speed = speed;
        movement.jump_cooldown = 0;
        Some(if wanted.y - body.feet.y > body.step_height {
            DEFAULT_JUMP_POWER
        } else {
            hop.height
        })
    }
}
