//! The velocities a server gives a player: a knockback, a wind charge's burst,
//! a spear's lunge, a riptide trident's launch, a firework rocket's drive.
//!
//! Each acts on the server's copy of the player before an input moves it
//! ([`super::server::Motion::give`]) and is worked out from the copy's own
//! velocity and the way the player looks. Nothing in it comes from what the
//! client says about its position or velocity: the input is judged against the
//! result like any other.

use super::{Body, Controls};
// The same on every system, which the C library's need not be.
use libm::{cos, sin};

/// A velocity a server gives a player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Impulse {
    /// The velocity becomes this before the next input: a knockback, a burst, a
    /// lunge, a riptide trident's launch, a rider let go in the air. The server works it out from the
    /// velocity of the copy's last outcome ([`super::server::Outcome::velocity`]).
    To([f32; 3]),
    /// A firework rocket drives the glide of the next `inputs` inputs
    /// ([`boosted`]). They count whether they glide or not, and a second
    /// rocket starts the count over: it does not push twice as hard.
    Rocket { inputs: u64 },
}

impl Impulse {
    /// Whether every number in it is one a body can move by.
    pub fn is_finite(&self) -> bool {
        match self {
            Self::To(velocity) => super::finite(*velocity),
            Self::Rocket { .. } => true,
        }
    }
}

/// A rocket's drive on `body`, if it glides.
pub(super) fn drive(body: &mut Body, controls: &Controls) {
    if body.gliding && !body.on_ground && !body.in_water {
        body.velocity = boosted(body.velocity, controls.yaw, controls.pitch);
    }
}

/// The share of the velocity a boosted input keeps, and what it gains along
/// the look: a tenth, and half of 1.5.
const KEPT: f64 = 0.5;
const GAINED: f64 = 0.1 + 0.5 * 1.5;

/// The glide's constants (its step in [`super::step`], which the server's tests
/// hold [`boosted`] against).
const GRAVITY: f64 = 0.08;
const LIFT: f64 = 0.75;

/// Where a rotation (degrees) looks: a unit vector.
fn view(yaw: f32, pitch: f32) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [
        -sin(yaw) * cos(pitch),
        -sin(pitch),
        cos(yaw) * cos(pitch),
    ]
}

/// The glide's steering of `velocity` for the look vector `look` at `pitch`
/// degrees: its step before the drag.
fn steer(velocity: [f64; 3], look: [f64; 3], pitch: f32) -> [f64; 3] {
    let [mut x, mut y, mut z] = velocity;
    let speed = (x * x + z * z).sqrt();
    let level = (look[0] * look[0] + look[2] * look[2]).sqrt();
    let pitch = f64::from(pitch).to_radians();
    let lift = cos(pitch) * cos(pitch);
    y += (LIFT * lift - 1.0) * GRAVITY;
    if level <= 0.0 {
        return [x, y, z];
    }
    let ahead = [look[0] / level, look[2] / level];
    if y < 0.0 {
        let gain = y * -0.1 * lift;
        x += ahead[0] * gain;
        y += gain;
        z += ahead[1] * gain;
    }
    if pitch < 0.0 {
        let climb = speed * -sin(pitch) * 0.04;
        x -= ahead[0] * climb;
        y += climb * 3.2;
        z -= ahead[1] * climb;
    }
    x += (ahead[0] * speed - x) * 0.1;
    z += (ahead[1] * speed - z) * 0.1;
    [x, y, z]
}

/// The velocity whose next plain glide ends like BDS's glide with a rocket from
/// `velocity`, looking at `yaw` and `pitch` (degrees).
///
/// In a boosted input BDS's velocity goes halfway to 1.5 times the look and
/// gains a tenth of the look, after the glide's steering and before its drag
/// (BDS 1.26.51, two rockets in one glide: played back from one correction, that
/// meets the 19 later ones within 0.0001 blocks a tick). The simulation's glide
/// knows no boost, so the body takes this velocity before it.
pub fn boosted(velocity: [f32; 3], yaw: f32, pitch: f32) -> [f32; 3] {
    let look = view(yaw, pitch);
    let steered = steer(velocity.map(f64::from), look, pitch);
    let wanted = [0, 1, 2].map(|axis| steered[axis] * KEPT + look[axis] * GAINED);
    // The steering changes a velocity little, so taking off what it adds
    // closes in on the velocity it turns into `wanted`.
    let mut before = wanted;
    for _ in 0..12 {
        let steered = steer(before, look, pitch);
        before = [0, 1, 2].map(|axis| before[axis] + wanted[axis] - steered[axis]);
    }
    before.map(|v| v as f32)
}

#[cfg(test)]
mod tests {
    use super::super::tests::Dice;
    use super::super::{Terrain, step};
    use super::*;
    use crate::movement::{Aabb, Block};

    struct Sky;

    impl Terrain for Sky {
        fn collisions(&self, _: &Aabb, _: &mut Vec<Aabb>) {}
        fn loaded(&self, _: &Aabb) -> bool {
            true
        }
        fn block(&self, _: [i32; 3]) -> Block {
            Block::AIR
        }
    }

    /// A glide's step from [`boosted`] ends where the measured rule puts it:
    /// halfway to 1.5 times the look and a tenth of the look on, between the
    /// steering of the plain glide and its drag.
    #[test]
    fn a_boosted_glide_ends_as_measured() {
        const DRAG: [f64; 3] = [0.99, 0.98, 0.99];
        let mut dice = Dice(7);
        let mut part = |of: f32| dice.roll(1_000) as f32 / 1_000.0 * of;
        for _ in 0..500 {
            let mut body = Body::at([0.5, 100.0, 0.5]);
            body.gliding = true;
            body.velocity = [part(3.0) - 1.5, part(3.0) - 1.5, part(3.0) - 1.5];
            let controls = Controls {
                yaw: part(360.0) - 180.0,
                pitch: part(160.0) - 80.0,
                ..Default::default()
            };
            let end = |mut body: Body| {
                step(&mut body, &controls, &Sky);
                [0, 1, 2].map(|axis| f64::from(body.velocity[axis]) / DRAG[axis])
            };
            let (look, plain) = (view(controls.yaw, controls.pitch), end(body));
            let mut driven = body;
            drive(&mut driven, &controls);
            let driven = end(driven);
            for axis in 0..3 {
                let wanted =
                    plain[axis] + (look[axis] * 1.5 - plain[axis]) * 0.5 + look[axis] * 0.1;
                assert!(
                    (driven[axis] - wanted).abs() < 2.0e-3,
                    "{axis}: {driven:?}, not {wanted}, from {:?} looking {} {}",
                    body.velocity,
                    controls.yaw,
                    controls.pitch
                );
            }
        }
    }
}
