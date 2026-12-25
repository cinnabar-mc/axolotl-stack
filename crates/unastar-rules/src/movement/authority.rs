//! What BDS 1.26.51 does with the position a client reports once it has
//! simulated the client's input itself (`player-position-acceptance-threshold`
//! 0.5, the default; measured with the scripted sweep client, which reported
//! positions offset from its own simulation, drifting, ignoring corrections
//! and teleports, and a second client watching BDS's copy of it):
//!
//! - **Far off:** a reported position whose squared distance from BDS's copy
//!   exceeds the threshold (0.5, so about 0.71 blocks) is corrected:
//!   `CorrectPlayerMovePrediction` with BDS's state after that input. At most
//!   one correction every [`COOLDOWN`] inputs; the copy is not pulled towards
//!   such a position.
//! - **Taken:** from a client that says it stands ([`Ground`]), where x and z are each
//!   within [`ACCEPT`] of the copy. The copy goes to the client's place on every axis
//!   that is more than [`LEAST`] off, and keeps its velocity: on x and z however far off
//!   the height is, on y up to the threshold and only while the copy itself does not
//!   fall; there it stands. Not into a block, and only as far as its allowance goes: that
//!   is at most [`MOST`], grows by [`GROWS`] an input and pays for the ways taken, those
//!   along the axes added up. What a client in the air says of its place moves nothing.
//! - **What is left of a difference** pulls the copy towards the
//!   client: the difference, at most [`PULL`] long, is added to its velocity
//!   before the next input's move. A disagreement of more than [`TINY`]
//!   counts; the eleventh in a row (ten pulls that did not bring the copy
//!   close enough) is corrected.
//! - After any correction the next [`QUIET`] inputs pull nothing.
//!
//! A teleport ([`Authority::teleported`]) is not acknowledged by any input
//! flag: BDS keeps the player at rest at the destination for the next input
//! without simulating it and judges that input's position against the
//! destination ([`Authority::judge_rest`]).
//!
//! Positions here are the feet; every pose puts the reported position the
//! same height above them, so the distances are those of the wire.

use super::{Aabb, Body, Changes, Controls, GRAVITY, Terrain, Unconfirmed, VERTICAL_DRAG};

/// The copy takes nothing from a client that is this far off on x or z.
pub const ACCEPT: f32 = 0.1;
/// Nor on an axis on which it is no farther off than this: BDS takes a drift of
/// 0.05000001 an input and leaves one of 0.04999996 (`drift_z_0_05`).
pub const LEAST: f32 = 0.05;
/// The farthest a client's word moves the copy at once, and how much of that comes
/// back with every input: of 0.497 to 0.5 and 0.03495 to 0.035, which give every take of
/// `offset_y_0_09`, `split_x_up_0_3` and `drift_z_0_095`, the round numbers.
pub const MOST: f32 = 0.5;
pub const GROWS: f32 = 0.035;
/// Differences up to this are only pulled and never counted.
pub const TINY: f32 = 0.005;
/// The longest pull per input.
pub const PULL: f32 = 0.005;
/// The disagreement that is corrected when the copy is still not close
/// (counting the first one, so ten pulls).
pub const CORRECT_AFTER: u8 = 11;
/// Inputs after a correction that pull nothing.
pub const QUIET: u8 = 6;
/// Inputs between two threshold corrections.
pub const COOLDOWN: u8 = 6;

/// The vertical velocity of a body at rest on the ground, and of one that fell from there
/// for an input, with a little for the rounding.
const RESTING: f32 = -GRAVITY * VERTICAL_DRAG;
const ONE_FALL: f32 = (RESTING - GRAVITY) * VERTICAL_DRAG - 1.0e-4;

/// What there is to a client's word that it stands (`VerticalCollision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// It does not say so.
    None,
    /// It does, with no ground near under it.
    Claimed,
    /// It does, less than [`MOST`] over some. Only then its height is taken: BDS was
    /// only recorded there, and a word in mid-air would let it jump again.
    Near,
}

/// BDS's default `player-position-acceptance-threshold`, compared with the
/// squared distance.
pub const DEFAULT_THRESHOLD: f32 = 0.5;

/// How an input's reported position was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The client agrees with the copy.
    InSync,
    /// The copy took the client's position.
    Accepted,
    /// The copy is pulled towards the client from the next input on.
    Pulled,
    /// Send a correction with the copy's state.
    Correct,
    /// Too far, but a correction was sent less than [`COOLDOWN`] inputs ago.
    Rejected,
}

/// The per-player state of the judgement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Authority {
    /// `player-position-acceptance-threshold`.
    pub threshold: f32,
    pull: [f32; 3],
    count: u8,
    quiet: u8,
    cooldown: u8,
    /// How far the client's word may still move the copy ([`MOST`]).
    allowance: f32,
    rest: bool,
}

impl Default for Authority {
    fn default() -> Self {
        Self::new(DEFAULT_THRESHOLD)
    }
}

impl Authority {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold,
            pull: [0.0; 3],
            count: 0,
            quiet: 0,
            cooldown: 0,
            allowance: MOST,
            rest: false,
        }
    }

    /// The server moved the player (a teleport): the next input rests at
    /// the destination.
    pub fn teleported(&mut self) {
        self.pull = [0.0; 3];
        self.rest = true;
    }

    /// Whether the next input rests (the first after a teleport).
    pub fn resting(&self) -> bool {
        self.rest
    }

    /// An input that was not judged: the copy took the client's state, so
    /// nothing is left to pull and no disagreement is counted. The inputs
    /// still count towards the quiet and cooldown periods.
    pub fn synced(&mut self) {
        self.pull = [0.0; 3];
        self.count = 0;
        self.grow();
        self.quiet = self.quiet.saturating_sub(1);
        self.cooldown = self.cooldown.saturating_sub(1);
    }

    /// The pull to add to the copy's velocity before this input's move;
    /// nothing during the inputs after a correction.
    pub fn take_pull(&mut self) -> [f32; 3] {
        let pull = std::mem::take(&mut self.pull);
        if self.quiet > 0 {
            self.quiet -= 1;
            return [0.0; 3];
        }
        pull
    }

    /// The first input after a teleport: the copy stays at the destination
    /// (`copy`); the reported position `claim` is judged against it.
    pub fn judge_rest(&mut self, copy: [f32; 3], claim: [f32; 3]) -> Verdict {
        self.rest = false;
        self.cooldown = self.cooldown.saturating_sub(1);
        let d = sub(claim, copy);
        if length_sq(d) > self.threshold {
            return self.correct();
        }
        if length_sq(d) > 0.0 {
            self.schedule(d);
            if length(d) > TINY {
                self.count += 1;
            }
            return Verdict::Pulled;
        }
        self.count = 0;
        Verdict::InSync
    }

    /// Judge `claim` (the client's feet) against `copy`, BDS's body after
    /// simulating the input; `ground` is what there is to the client's word that it
    /// stands, `free(feet)` whether a box standing at `feet` is clear of blocks. What is
    /// taken of the position is written to `copy`.
    pub fn judge(
        &mut self,
        copy: &mut Body,
        claim: [f32; 3],
        ground: Ground,
        free: impl Fn([f32; 3]) -> bool,
    ) -> Verdict {
        self.cooldown = self.cooldown.saturating_sub(1);
        self.grow();
        let d = sub(claim, copy.feet);
        if length_sq(d) == 0.0 {
            self.count = 0;
            return Verdict::InSync;
        }
        let far = length_sq(d) > self.threshold;
        let taken = self.take(copy, claim, ground, far, free);
        if far {
            self.count = 0;
            if self.cooldown == 0 {
                return self.correct();
            }
            return Verdict::Rejected;
        }
        let d = sub(claim, copy.feet);
        let distance = length(d);
        if taken && distance <= TINY {
            self.count = 0;
            return Verdict::Accepted;
        }
        self.schedule(d);
        if distance <= TINY {
            self.count = 0;
        } else if self.quiet == 0 {
            self.count += 1;
            if self.count >= CORRECT_AFTER {
                return self.correct();
            }
        }
        Verdict::Pulled
    }

    /// Moves `copy` to `claim` on the axes that are to be taken and that the allowance is
    /// enough for, x and z before the height, which is not taken from `far` off. Whether
    /// it took any.
    fn take(
        &mut self,
        copy: &mut Body,
        claim: [f32; 3],
        ground: Ground,
        far: bool,
        free: impl Fn([f32; 3]) -> bool,
    ) -> bool {
        let d = sub(claim, copy.feet);
        if ground == Ground::None || d[0].abs() >= ACCEPT || d[2].abs() >= ACCEPT {
            return false;
        }
        // Nor a height while the copy falls: from the second input on (`bed_10`, 832).
        let height = ground == Ground::Near && !far && copy.velocity[1] >= ONE_FALL;
        let mut taken = [false; 3];
        for axis in [0, 2, 1] {
            let way = d[axis].abs();
            let mut to = copy.feet;
            to[axis] = claim[axis];
            if way > LEAST && way <= self.allowance && (axis != 1 || height) && free(to) {
                self.allowance -= way;
                copy.feet = to;
                taken[axis] = true;
            }
        }
        if taken[1] {
            // It stands there.
            copy.velocity[1] = RESTING;
            copy.on_ground = true;
        }
        taken.contains(&true)
    }

    fn grow(&mut self) {
        self.allowance = (self.allowance + GROWS).min(MOST);
    }

    /// An input the server does not simulate ([`super::pace`], ours, not BDS's):
    /// `claim` is only held against `copy`, which stays. The judgement of the
    /// simulated inputs goes on as if there was none but for the time between two
    /// corrections: a client whose positions were taken, or that disagrees, could
    /// have that forgotten by one of these.
    pub fn hold(&mut self, copy: [f32; 3], claim: [f32; 3]) -> Verdict {
        self.cooldown = self.cooldown.saturating_sub(1);
        if length(sub(claim, copy)) <= TINY {
            return Verdict::InSync;
        }
        if self.cooldown > 0 {
            return Verdict::Rejected;
        }
        self.cooldown = COOLDOWN;
        Verdict::Correct
    }

    fn schedule(&mut self, d: [f32; 3]) {
        let length = length(d);
        if length <= 0.0 {
            return;
        }
        let scale = length.min(PULL) / length;
        self.pull = d.map(|v| v * scale);
    }

    fn correct(&mut self) -> Verdict {
        self.count = 0;
        self.quiet = QUIET;
        self.cooldown = COOLDOWN;
        self.pull = [0.0; 3];
        Verdict::Correct
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length_sq(d: [f32; 3]) -> f32 {
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

fn length(d: [f32; 3]) -> f32 {
    length_sq(d).sqrt()
}

/// What a client says of its height and swim with an input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reported {
    /// The feet's height.
    pub height: f32,
    /// The vertical velocity it carries into the next input.
    pub rise: f32,
    /// Whether it still swims, or swims now.
    pub swimming: bool,
}

/// Simulate an input on `copy`. Where the simulation is not sure of a swimmer's
/// height or vertical velocity ([`super::Changes::unconfirmed`]) the copy
/// follows the client's, but only as far as the rules in question can take it,
/// so a client gains nothing by repeating a false one. The rest of the input is
/// the simulation's, and the caller judges it like any other: a height the
/// rules cannot reach, a sideways move, a knockback refused.
pub fn follow(
    copy: &mut Body,
    controls: &Controls,
    reported: &Reported,
    terrain: &impl Terrain,
) -> Changes {
    let changes = super::step(copy, controls, terrain);
    if let Some(Unconfirmed { heights, rises }) = changes.unconfirmed {
        // A height past the range by no more than a tiny difference is its
        // end, not beyond it: the range ends where a floor or roof stops the
        // body.
        let height = reported.height.clamp(heights[0], heights[1]);
        let at = [copy.feet[0], height, copy.feet[2]];
        if (height - reported.height).abs() <= TINY
            && !inside_blocks(terrain, at, copy.pose().height())
        {
            copy.on_ground &= height <= copy.feet[1];
            copy.feet = at;
        }
        copy.velocity[1] = reported.rise.clamp(rises[0], rises[1]);
        copy.swimming = reported.swimming;
    }
    changes
}

/// Whether a client standing at `feet` in a box `height` tall would be
/// inside a block (a reported position BDS never takes). Not one the wire's
/// rounding alone puts it in: a body placed there is moved out of it before
/// its next move ([`super::step`]).
pub fn inside_blocks(terrain: &impl Terrain, feet: [f32; 3], height: f32) -> bool {
    let within = feet.map(|v| -super::slack(v));
    let bb = Aabb::from_feet(feet, super::WIDTH, height).inflate(within);
    super::collides(terrain, &bb)
}
