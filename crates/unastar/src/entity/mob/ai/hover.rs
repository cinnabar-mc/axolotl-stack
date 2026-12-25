//! The blaze's native hovering: nothing in its definition lifts it, yet it
//! rises to look down on its target and sinks slowly.
//!
//! Provisional, all of it: no capture shows a blaze flying. The rule and its
//! numbers are Java Edition's `Blaze`. While its target's eyes are more than
//! an offset above its own, its vertical velocity closes
//! [`HoverClass::gain`] of the gap to [`HoverClass::climb`] each tick; the
//! offset is redrawn every [`HoverClass::redraw_ticks`] ticks. Sinking is the
//! living physics step's vertical drag (`PhysicsBody::wing_flap_drag`).

use rand::Rng;

use crate::entity::mob::native::HoverClass;

/// How far above its own eyes a hovering mob lets its target rise.
#[derive(Debug, Default)]
pub struct HoverState {
    offset: f64,
    /// Ticks until the offset is drawn again.
    redraw: u32,
}

impl HoverState {
    /// Never rise to a target (tests).
    #[cfg(test)]
    pub fn stay_down(&mut self) {
        self.offset = f64::INFINITY;
        self.redraw = u32::MAX;
    }

    /// The vertical velocity after one tick, for a target whose eyes are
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
            let spread = rng.r#gen::<f64>() - rng.r#gen::<f64>();
            self.offset = class.offset + class.offset_spread * spread;
        }
        self.redraw -= 1;
        if above.is_some_and(|above| above > self.offset) {
            velocity_y + (class.climb - velocity_y) * class.gain
        } else {
            velocity_y
        }
    }
}
