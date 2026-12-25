//! The push of a riptide trident, as the server's copy of the player knows it
//! (`player_life::authority`).
//!
//! The client starts the spin and moves itself. The server takes no word for how
//! far: a trident drawn long enough in water or rain arms the copy, the input that
//! starts the spin gives it one push along the look, and the simulation judges this
//! input and the next as any other. One draw is one push, and a push is the release
//! of the trident, which wears it, whether or not the client says so
//! ([`super::trident`]).
//!
//! How hard it pushes is Java Edition's (0.75 blocks a tick and as much per level),
//! not measured on BDS.

use super::launch::view_direction;

const SPEED: f64 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Riptide {
    /// The level of the trident that may push.
    armed: Option<u8>,
    launched: bool,
}

impl Riptide {
    pub fn arm(&mut self, level: u8) {
        self.armed = Some(level);
    }

    pub fn disarm(&mut self) {
        self.armed = None;
    }

    /// The client starts a spin, looking at `yaw` and `pitch` (degrees): its push in
    /// blocks a tick, the one time it is armed.
    pub fn launch(&mut self, yaw: f32, pitch: f32) -> Option<[f32; 3]> {
        let level = self.armed.take()?;
        self.launched = true;
        let push = view_direction(yaw, pitch) * SPEED * (1.0 + f64::from(level));
        Some(push.as_vec3().to_array())
    }

    pub fn has_launched(&self) -> bool {
        self.launched
    }

    /// Whether it pushed since this was asked last.
    pub fn take_launched(&mut self) -> bool {
        std::mem::take(&mut self.launched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draw_pushes_once() {
        let mut riptide = Riptide::default();
        assert_eq!(riptide.launch(0.0, 0.0), None, "nothing is drawn");
        riptide.arm(3);
        riptide.arm(3);
        let [x, y, z] = riptide.launch(0.0, 0.0).unwrap();
        assert!(x.abs() < 1.0e-6 && y.abs() < 1.0e-6 && (z - 3.0).abs() < 1.0e-6);
        assert_eq!(riptide.launch(0.0, 0.0), None);
        assert!(riptide.take_launched() && !riptide.take_launched());
        riptide.arm(1);
        riptide.disarm();
        assert_eq!(riptide.launch(0.0, 0.0), None);
    }
}
