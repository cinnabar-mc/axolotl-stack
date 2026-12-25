//! The server's own copy of a player's movement, and how it takes each input:
//! judged against the simulation ([`super::authority`]), or trusted where the
//! simulation does not cover what a vanilla client does.
//!
//! Free of the server's packets and world: `unastar`
//! (`entity/player_life/authority.rs`) turns a packet into an [`Input`] and
//! says what it knows about the player ([`Situation`]).

use super::authority::{self, Authority, Reported, TINY, Verdict};
use super::{
    Aabb, BlockKind, Body, Controls, JUMP_DELAY, Pose, Terrain, WIDTH, collisions, rest, slack,
    walk_speed,
};

/// One input as a client sends it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Input {
    /// The feet of the position it reports.
    pub feet: [f32; 3],
    /// The velocity it reports to carry into its next input.
    pub velocity: [f32; 3],
    pub controls: Controls,
    pub flags: Flags,
}

/// The input flags the copy reads beside the [`Controls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags {
    pub vertical_collision: bool,
    pub horizontal_collision: bool,
    pub sprinting: bool,
    pub start_jumping: bool,
    pub start_swimming: bool,
    pub stop_swimming: bool,
    pub start_gliding: bool,
    pub stop_gliding: bool,
    pub start_spin: bool,
    pub stop_spin: bool,
}

/// Why an input was not judged: the copy took the client's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// Flying in a game mode that can fly, or a spectator: flight is not
    /// simulated.
    Flight,
    /// A riptide trident's spin, started in water, launches the player.
    Riptide,
    /// A block the simulation does not reproduce is near.
    Block,
    /// A movement enchantment where it acts: depth strider near water,
    /// swift sneak sneaking, soul speed near soul sand or soil.
    Gear,
    /// The copy is in a space only a crawling player fits.
    Crawl,
    /// Only slower than the copy's own simulation of the input, which does
    /// not model every slowdown (an item in use, a sprint the food level
    /// forbids): no farther, level with it, so never an advantage.
    Slowed,
    /// The first input after joining or respawning, close to the spawn
    /// point: the copy starts where the client does.
    Spawn,
    /// The player has no copy (no world to simulate in).
    Unsimulated,
}

/// How far a trusted input may move the copy.
enum Reach {
    /// Up to [`MAX_TRUSTED_MOVE`]; beyond it the input is rejected whole.
    Far,
    /// Each axis within these bounds; beyond them the copy judges the input.
    Near([f32; 3]),
}

impl Trust {
    /// How far the client may be from the copy for this trust to hold: the
    /// server grants flight, while a client can seek out the
    /// rest, which only cover about one tick of vanilla movement.
    fn reach(self) -> Reach {
        match self {
            Trust::Riptide => Reach::Near(RIPTIDE_REACH),
            Trust::Block | Trust::Gear | Trust::Crawl => Reach::Near(NEAR_REACH),
            // Slowed, Spawn and Unsimulated are bounded where they are
            // decided.
            Trust::Flight | Trust::Slowed | Trust::Spawn | Trust::Unsimulated => Reach::Far,
        }
    }
}

/// How the copy took an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judgement {
    /// Simulated and judged.
    Judged(Verdict),
    /// The client's state was taken.
    Trusted(Trust),
    /// Trusted, but farther from the copy than the trust reaches: rejected
    /// whole.
    Refused(Trust),
}

/// How far from the spawn point the first input may put the copy.
const SPAWN_SETTLE: f32 = 2.0;

/// The farthest a trust the server grants (flight) may move the
/// copy: farther, the input is rejected whole and the copy stays.
pub const MAX_TRUSTED_MOVE: f32 = 64.0;

/// The per-axis bounds (x, y, z) of a trust a client can seek out (blocks,
/// gear, crawl spaces): about one tick of the fastest vanilla movement
/// there, a fall at the terminal 3.92 a tick or a sprint-jump on ice. Not a
/// BDS measurement: the limit of what this server takes unjudged.
const NEAR_REACH: [f32; 3] = [1.5, 4.0, 1.5];

/// The same for a riptide spin, which launches the player.
const RIPTIDE_REACH: [f32; 3] = [4.0, 4.0, 4.0];

/// The inputs a riptide spin is trusted for at most.
const RIPTIDE_INPUTS: u8 = 20;

/// The fastest velocity, per axis, a trusted input gives the copy (falling
/// tops out at 3.92 a tick).
const MAX_TRUSTED_SPEED: f32 = 4.0;

/// The inputs after a knockback during which a client slower than the
/// copy is judged, not taken: the knockback must play out as BDS's.
const PUSH_SETTLE: u8 = 20;

/// A player's movement effects as the simulation reads them: levels are
/// amplifier + 1, 0 without the effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MovementEffects {
    pub jump_boost: u8,
    pub slow_falling: bool,
    pub speed: u8,
    pub slowness: u8,
    pub levitation: u8,
}

/// Movement enchantments a player wears, and a riptide trident in hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MovementGear {
    /// Depth strider boots: faster in water.
    pub depth_strider: bool,
    /// Soul speed boots: faster on soul sand and soil.
    pub soul_speed: bool,
    /// Swift sneak leggings: faster sneaking.
    pub swift_sneak: bool,
    /// A riptide trident held: its spin launches the player.
    pub riptide: bool,
}

/// What the server knows about a player besides its movement, for one
/// input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Situation {
    /// Flying in a game mode that can fly, or a spectator.
    pub flight: bool,
    /// An elytra is worn: the input may start a glide.
    pub glide: bool,
    pub effects: MovementEffects,
    pub gear: MovementGear,
}

/// What an input did to the copy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    /// The copy's feet after it.
    pub feet: [f32; 3],
    /// The copy's ground contact after it.
    pub on_ground: bool,
    /// The copy jumped.
    pub jumped: bool,
    /// The simulation worked out no finite position or velocity
    /// ([`super::Changes::not_finite`]): a bug to log.
    pub not_finite: bool,
    /// The velocity to send with a correction, if the client gets one.
    pub correction: Option<[f32; 3]>,
    pub judgement: Judgement,
}

/// The server's copy of a player's movement.
#[derive(Debug, Clone, PartialEq)]
pub struct Motion {
    pub body: Body,
    pub authority: Authority,
    /// A velocity the server gave the player (a knockback): the copy's
    /// velocity from the next input on.
    pub push: Option<[f32; 3]>,
    /// Corrections sent.
    pub corrections: u32,
    /// How the last input was taken.
    pub last: Option<Judgement>,
    /// Inputs left after a knockback in which a slower client is judged.
    pushed: u8,
    /// Inputs left of a riptide spin.
    spin: u8,
    /// No input since joining or respawning yet.
    settling: bool,
}

/// `to - from`, per axis.
fn offset(from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|axis| to[axis] - from[axis])
}

/// The horizontal distance between `a` and `b`.
fn horizontal(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

/// Whether `test` holds for every block position of `area`, reaching `below`
/// layers under it.
fn every_block(area: &Aabb, below: i32, test: impl Fn([i32; 3]) -> bool) -> bool {
    let (min, max) = area.block_range();
    (min[0]..=max[0])
        .all(|x| (min[1] - below..=max[1]).all(|y| (min[2]..=max[2]).all(|z| test([x, y, z]))))
}

/// Whether water is in or around `area`.
fn water_near(terrain: &impl Terrain, area: &Aabb) -> bool {
    !every_block(area, 0, |pos| !terrain.block(pos).water())
}

/// Whether a block whose family passes `test` is in or around `area` (and the
/// layer under it).
fn kind_near(terrain: &impl Terrain, area: &Aabb, test: impl Fn(BlockKind) -> bool) -> bool {
    !every_block(area, 1, |pos| !test(terrain.block(pos).kind))
}

/// Whether a player box `height` tall moved from `from` to `to` passes
/// through no block the simulation reproduces (the blocks it does not, a
/// client moves through as vanilla) and no unloaded one.
fn clear_path(terrain: &impl Terrain, from: [f32; 3], to: [f32; 3], height: f32) -> bool {
    let swept = Aabb::from_feet(from, WIDTH, height)
        .expand(offset(from, to))
        .inflate(to.map(|v| -slack(v)));
    terrain.loaded(&swept)
        && !collisions(terrain, &swept).iter().any(|b| {
            let middle = [0, 1, 2].map(|axis| ((b.min[axis] + b.max[axis]) * 0.5).floor() as i32);
            b.intersects(&swept) && terrain.confirmed(middle)
        })
}

/// Whether a player at `feet` crawls: a block is in its standing box but
/// not in its low one (BDS 1.26.51: stone, glass and oak leaves at eye
/// height). `None` while the blocks there are not loaded.
pub fn crawl_space(terrain: &impl Terrain, feet: [f32; 3]) -> Option<bool> {
    let standing = Aabb::from_feet(feet, WIDTH, Pose::Standing.height());
    if !terrain.loaded(&standing) {
        return None;
    }
    Some(
        authority::inside_blocks(terrain, feet, Pose::Standing.height())
            && !authority::inside_blocks(terrain, feet, Pose::Low.height()),
    )
}

impl Motion {
    /// A player that joined at `feet`, at rest.
    pub fn spawned(feet: [f32; 3]) -> Self {
        let mut body = Body::at(feet);
        body.on_ground = true;
        Self {
            body,
            authority: Authority::default(),
            push: None,
            corrections: 0,
            last: None,
            pushed: 0,
            spin: 0,
            settling: true,
        }
    }

    /// The server moved the player to `feet` (a teleport): the next input
    /// rests there and is judged against it.
    pub fn teleported(&mut self, feet: [f32; 3]) {
        self.place(feet);
        self.settling = false;
        self.authority.teleported();
    }

    /// The player is put at `feet` at rest without a teleport: the next input
    /// is simulated from there.
    pub fn placed(&mut self, feet: [f32; 3]) {
        self.place(feet);
        self.settling = false;
    }

    /// The player respawned at `feet`: placed there at rest without a
    /// teleport, the next input simulated from there as BDS does, unless
    /// the client is within [`SPAWN_SETTLE`] of it (as after joining).
    pub fn respawned(&mut self, feet: [f32; 3]) {
        self.place(feet);
        self.settling = true;
    }

    fn place(&mut self, feet: [f32; 3]) {
        self.body.feet = feet;
        self.body.velocity = [0.0; 3];
        self.body.on_ground = true;
        self.body.gliding = false;
        self.body.swimming = false;
        self.body.resume_sprint_inputs([0.0; 2]);
        self.push = None;
        self.pushed = 0;
        self.spin = 0;
    }

    /// The server pushed the player (a knockback).
    pub fn pushed(&mut self, velocity: [f32; 3]) {
        self.push = Some(velocity);
    }

    /// One input, in `situation`. The judgement is [`Judgement::Refused`] when
    /// the input is trusted but farther from the copy than the trust reaches:
    /// it is rejected whole and the copy does not change.
    pub fn input(
        &mut self,
        input: &Input,
        terrain: &impl Terrain,
        situation: &Situation,
    ) -> Outcome {
        let outcome = self.take(input, terrain, situation);
        self.last = Some(outcome.judgement);
        self.corrections += u32::from(outcome.correction.is_some());
        outcome
    }

    /// Why `input` is trusted, if it is: the player's `situation`, the
    /// blocks around the copy, a riptide spin or a crawl space.
    fn trust(&self, input: &Input, terrain: &impl Terrain, situation: &Situation) -> Option<Trust> {
        let search = self.body.reach();
        let gear = situation.gear;
        let sneaking = input.controls.sneak || self.body.sneaking;
        if situation.flight {
            Some(Trust::Flight)
        } else if self.spin > 0 {
            Some(Trust::Riptide)
        } else if !every_block(&search, 1, |pos| terrain.confirmed(pos)) {
            Some(Trust::Block)
        } else if (gear.swift_sneak && sneaking)
            || (gear.depth_strider && water_near(terrain, &search))
            || (gear.soul_speed
                && kind_near(terrain, &search, |kind| {
                    matches!(kind, BlockKind::SoulSand | BlockKind::SoulSoil)
                }))
        {
            Some(Trust::Gear)
        } else if crawl_space(terrain, self.body.feet) == Some(true) {
            Some(Trust::Crawl)
        } else {
            None
        }
    }

    /// Follow the riptide spin `input` starts, goes on with or ends: it
    /// starts in water (this server has no rain) with a riptide trident in
    /// hand and lasts at most [`RIPTIDE_INPUTS`] inputs.
    fn follow_spin(&mut self, input: &Input, terrain: &impl Terrain, situation: &Situation) {
        self.spin = if !situation.gear.riptide || input.flags.stop_spin {
            0
        } else if input.flags.start_spin && water_near(terrain, &self.body.reach()) {
            RIPTIDE_INPUTS
        } else {
            self.spin.saturating_sub(1)
        };
    }

    /// Carry the player's movement effects on the copy: the walk speed of
    /// speed and slowness, jump boost, slow falling and levitation.
    fn follow_effects(&mut self, effects: &MovementEffects) {
        let body = &mut self.body;
        body.jump_boost = effects.jump_boost;
        body.slow_falling = effects.slow_falling;
        body.levitation = effects.levitation;
        body.set_walk_speed(walk_speed(effects.speed, effects.slowness));
    }

    /// The input, judged, trusted or refused.
    fn take(&mut self, input: &Input, terrain: &impl Terrain, situation: &Situation) -> Outcome {
        let claim = input.feet;
        self.follow_spin(input, terrain, situation);
        self.follow_effects(&situation.effects);
        if std::mem::take(&mut self.settling) {
            // The spawn point is the server's choice (a configured location
            // can sit inside a block); a client that joined or respawned
            // there starts the copy where it is. Farther off, the input is
            // simulated from the spawn and judged, as BDS judges the first
            // input after a respawn.
            let d = offset(self.body.feet, claim);
            if d.iter().map(|v| v * v).sum::<f32>() <= SPAWN_SETTLE * SPAWN_SETTLE {
                return self.trusted(input, Trust::Spawn, situation.glide);
            }
        }
        if self.authority.resting() {
            // The first input after a teleport: the copy stays at rest at
            // the destination, whatever the input says.
            let verdict = self.authority.judge_rest(self.body.feet, claim);
            rest(&mut self.body, terrain);
            return Outcome {
                feet: self.body.feet,
                on_ground: true,
                jumped: false,
                not_finite: false,
                correction: (verdict == Verdict::Correct).then_some([0.0; 3]),
                judgement: Judgement::Judged(verdict),
            };
        }
        if let Some(trust) = self.trust(input, terrain, situation) {
            let d = offset(self.body.feet, claim);
            let height = if trust == Trust::Crawl {
                Pose::Low.height()
            } else {
                self.body.pose().height()
            };
            match trust.reach() {
                Reach::Far
                    if d.iter().map(|v| v * v).sum::<f32>()
                        > MAX_TRUSTED_MOVE * MAX_TRUSTED_MOVE =>
                {
                    return Outcome {
                        feet: self.body.feet,
                        on_ground: self.body.on_ground,
                        jumped: false,
                        not_finite: false,
                        correction: None,
                        judgement: Judgement::Refused(trust),
                    };
                }
                // Out of a near trust's reach, or through a block the
                // simulation reproduces: the copy judges the input.
                Reach::Near(bounds)
                    if d.iter().zip(bounds).any(|(d, bound)| d.abs() > bound)
                        || !clear_path(terrain, self.body.feet, claim, height) => {}
                _ => return self.trusted(input, trust, situation.glide),
            }
        }
        self.simulate(input, terrain, situation)
    }

    /// Simulate `input` on the copy and judge its position against it.
    fn simulate(
        &mut self,
        input: &Input,
        terrain: &impl Terrain,
        situation: &Situation,
    ) -> Outcome {
        let (claim, controls, flags) = (input.feet, input.controls, input.flags);
        if let Some(push) = self.push.take() {
            self.body.velocity = push;
            self.pushed = PUSH_SETTLE;
        } else {
            self.pushed = self.pushed.saturating_sub(1);
        }
        let pull = self.authority.take_pull();
        for (velocity, pull) in self.body.velocity.iter_mut().zip(pull) {
            *velocity += pull;
        }
        // Only a move the keys drive can be slowed: a pull, or momentum
        // after the keys are let go, moves the copy as BDS's.
        let driven = pull == [0.0; 3] && (controls.forward != 0.0 || controls.strafe != 0.0);
        if situation.glide
            && flags.start_gliding
            && !self.body.on_ground
            && !self.body.gliding
            && !self.body.in_water
        {
            self.body.gliding = true;
        }
        let start = self.body.feet;
        let reported = Reported {
            height: claim[1],
            rise: input.velocity[1],
            swimming: !flags.stop_swimming && (self.body.swimming || flags.start_swimming),
        };
        let changes = authority::follow(&mut self.body, &controls, &reported, terrain);
        let moved = self.body.feet[0] != start[0] || self.body.feet[2] != start[2];
        let height = self.body.pose().height();
        let free = |feet| !authority::inside_blocks(terrain, feet, height);
        if driven && free(claim) && self.slowed(start, claim) {
            return self.trusted(input, Trust::Slowed, situation.glide);
        }
        let verdict = self.authority.judge(&mut self.body, claim, moved, free);
        Outcome {
            feet: self.body.feet,
            on_ground: self.body.on_ground,
            jumped: changes.jumped,
            not_finite: changes.not_finite,
            correction: (verdict == Verdict::Correct).then_some(self.body.velocity),
            judgement: Judgement::Judged(verdict),
        }
    }

    /// Whether `claim` is only slower than the copy's simulation of the
    /// input from `start`: apart from it, but no farther horizontally and
    /// level with it. Not while a knockback plays out, nor after a teleport
    /// until a correction was sent.
    fn slowed(&self, start: [f32; 3], claim: [f32; 3]) -> bool {
        let simulated = self.body.feet;
        let reach = horizontal(simulated, start);
        self.pushed == 0
            && self.authority.trusting()
            && reach > TINY
            && horizontal(claim, simulated) > TINY
            && horizontal(claim, start) <= reach
            && (claim[1] - simulated[1]).abs() <= TINY
    }

    /// Take the client's position and velocity (the fail-safe), and the
    /// state the simulation carries from one input to the next as the
    /// client's flags report it, so the copy picks up where the client is
    /// when it judges again.
    fn trusted(&mut self, input: &Input, trust: Trust, glide: bool) -> Outcome {
        let (controls, flags) = (input.controls, input.flags);
        let body = &mut self.body;
        body.feet = input.feet;
        body.velocity = input
            .velocity
            .map(|v| v.clamp(-MAX_TRUSTED_SPEED, MAX_TRUSTED_SPEED));
        // The landing a trusted client reports, as the server took it before
        // it simulated movement.
        body.on_ground = flags.vertical_collision;
        body.vertical_collision = flags.vertical_collision;
        body.horizontal_collision = flags.horizontal_collision;
        body.sneaking = controls.sneak;
        // A client that reports no sneak is taken as standing (a crouch under
        // a ceiling is a crawl space, trusted on its own).
        body.crouched = false;
        // A sprint with its speed: the simulation sets the speed only when a
        // sprint starts.
        body.sprinting = flags.sprinting;
        body.resume_sprint_inputs([controls.strafe, controls.forward]);
        body.set_walk_speed(body.walk_speed);
        if flags.start_swimming {
            body.swimming = true;
        }
        if flags.stop_swimming {
            body.swimming = false;
        }
        if flags.start_gliding && glide {
            body.gliding = true;
        }
        if flags.stop_gliding {
            body.gliding = false;
        }
        // The held jump key's delay as the simulation counts it: a jump
        // leaves it one tick down from the full delay.
        body.jump_delay = if !controls.jump {
            0
        } else if flags.start_jumping {
            JUMP_DELAY - 1
        } else {
            body.jump_delay.saturating_sub(1)
        };
        self.push = None;
        self.authority.synced();
        Outcome {
            feet: input.feet,
            on_ground: self.body.on_ground,
            jumped: flags.start_jumping,
            not_finite: false,
            correction: None,
            judgement: Judgement::Trusted(trust),
        }
    }
}
