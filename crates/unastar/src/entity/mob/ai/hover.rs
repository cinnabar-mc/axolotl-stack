//! The blaze's native hovering: nothing in its definition lifts it, yet while
//! it has a target it keeps a height of its own over or under it.
//!
//! Measured on BDS 1.26.71 (`mob/testdata/bds-1.26.71-nether.json`): it draws
//! an offset as it spawns and every [`HoverClass::redraw_ticks`] ticks from
//! then on. While it has a target its vertical velocity is exactly
//! [`HoverClass::speed`] up or down, or 0 with its eyes within half a step of
//! the target's less the offset; no gravity. Without one it falls, with the
//! living physics step's vertical drag (`PhysicsBody::wing_flap_drag`).

use rand::Rng;

use crate::entity::mob::native::HoverClass;
use crate::entity::projectile::launch::gaussian;

/// How far under its target's eyes a hovering mob keeps its own.
#[derive(Debug, Default)]
pub struct HoverState {
    offset: f64,
    /// Ticks until the offset is drawn again.
    redraw: u32,
}

impl HoverState {
    /// Stay on the ground under any target (tests).
    #[cfg(test)]
    pub fn stay_down(&mut self) {
        self.offset = f64::INFINITY;
        self.redraw = u32::MAX;
    }

    /// The vertical velocity of this tick, for a target whose eyes are
    /// `above` the mob's (`None` without a target).
    pub fn lift(
        &mut self,
        class: &HoverClass,
        above: Option<f64>,
        velocity_y: f64,
        rng: &mut impl Rng,
    ) -> f64 {
        if self.redraw == 0 {
            self.redraw = class.redraw_ticks;
            self.offset = class.offset + class.offset_deviation * gaussian(rng);
        }
        self.redraw -= 1;
        let Some(gap) = above.map(|above| above - self.offset) else {
            return velocity_y;
        };
        if gap.abs() <= class.speed / 2.0 {
            0.0
        } else {
            class.speed.copysign(gap)
        }
    }
}
