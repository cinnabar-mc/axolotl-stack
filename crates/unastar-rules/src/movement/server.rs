//! The server's own copy of a player's movement, and how it takes each input:
//! judged against the simulation ([`super::authority`]), or trusted where the
//! simulation does not cover what a vanilla client does.
//!
//! **One rule for every trust a client can bring about.** The copy simulates
//! the input all the same, and the client's state is taken only as far as the
//! copy itself could have come with what the trust is about ([`Allowance`]):
//!
//! - its position no farther sideways than the copy's own move, or than the
//!   boots or current in question can carry it; level with the copy, or
//!   within what the block in question can do to its height;
//! - along a way the player's box fits through, not only to a free place;
//! - its velocity no faster than the copy's own after the input, at that
//!   distance; up no faster than the copy's, down no faster than a fall;
//! - its ground contact only where the copy has it or it stands on something;
//! - and while a knockback plays out, its position and velocity no farther from
//!   the copy's than its keys and the thing in question bring them in one input.
//!
//! A client that goes by only a part of its keys' push, an item in use for example, is
//! recognised by where exactly that part takes it ([`Trust::Slowed`]), and goes on as the
//! simulation says. The velocity it reports is not read there, as BDS 1.26.51 never reads
//! it (`technical/claims.json`). One that is slower in any other way is judged.
//!
//! What a client reports therefore never adds to what it can do: a false
//! position, velocity or landing is worth no more than an honest one. An input
//! outside of that is judged like any other. Only flight, which the server
//! grants itself, takes the client at its word.
//!
//! Free of the server's packets and world: `unastar`
//! (`entity/player_life/authority.rs`) turns a packet into an [`Input`] and
//! says what it knows about the player ([`Situation`]).

#[cfg(test)]
mod attack;
#[cfg(test)]
mod tests;

use super::authority::{self, Authority, Reported, TINY, Verdict};
use super::impulse::{self, Impulse};
use super::{
    Aabb, BASE_GROUND_FRICTION, BlockKind, Body, CLIMB_SPEED, CURRENT, Changes, Controls,
    Enchantments, GRAVITY, IMPULSE_SCALE, JUMP_DELAY, JUMP_VELOCITY, LiquidKind, Pose, STEP_HEIGHT,
    Solid, Terrain, VERTICAL_DRAG, WIDTH, clip_all, collisions, rest, slack,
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
    /// Read only of a client that is trusted with its flight; the copy of any other
    /// glides by its jump key.
    pub start_gliding: bool,
    pub stop_gliding: bool,
}

/// Why an input was not judged: the copy took the client's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// Flying in a game mode that can fly, or a spectator: flight is not
    /// simulated.
    Flight,
    /// A block the simulation does not reproduce is near.
    Block,
    /// The copy is in a space only a crawling player fits.
    Crawl,
    /// Where a part of its keys' push takes it, which the copy does not know of (an item
    /// in use): a player may always press a stick less far, so never an advantage.
    Slowed,
    /// The first input after joining or respawning, close to the spawn
    /// point: the copy starts where the client does.
    Spawn,
    /// The player has no copy (no world to simulate in).
    Unsimulated,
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

/// The fastest velocity, per axis, that anything gives the copy: a flying client,
/// or the server ([`Motion::give`]).
const FASTEST: f32 = 4.0;

/// The vertical velocity of a body at rest on the ground.
const RESTING: f32 = -GRAVITY * VERTICAL_DRAG;

/// How many times its acceleration a walk on ordinary ground reaches a tick.
const WALK_TOP: f32 = IMPULSE_SCALE / (1.0 - BASE_GROUND_FRICTION);

/// What the rounding of the wire can put a client off by that moves as the copy does.
const ROUNDING: f32 = 1.0e-4;

/// The inputs a knockback takes to play out: that long a trusted client goes no farther
/// from it than its keys can bring it ([`Near`]).
const PUSH_SETTLE: u8 = 20;

/// The inputs after which a client has heard of a knockback or a change of its
/// effects, where it is trusted: a second. Only played inputs count, and of those
/// there are no more than the time that went by has ([`super::pace`]): a client
/// that sends 60 a second has a second too, not a third of one. Only one that
/// catches up after a lag has less, until it has sent what it played meanwhile.
const LATE: u8 = 20;

/// The inputs after a knockback a client did not show in time in which each new one
/// is played at once: ten seconds, then it may be late again.
const DEAF: u8 = 200;

/// The moves by something else ([`Motion::moved`]) a client can be behind by: one a tick
/// for as long as it may be late, by two things at once (a lid and a piston). One that
/// sends nothing meanwhile counts as having gone the older ones.
const MOST_MOVES: usize = 2 * LATE as usize;

/// The knockbacks a client can be behind by: a hurt player is safe for ten inputs,
/// so two, and one more by something else.
const MOST_LATE: usize = 3;

/// How far a trusted client may catch up on what it went less far than allowed
/// before (the copy fell behind it for an input, as when a knockback or a turn
/// reaches the two apart): half a block, less than BDS lets a client be off
/// before it corrects it at once.
const SPARE: f32 = 0.5;

/// A player's movement effects as the simulation reads them: levels are
/// amplifier + 1, 0 without the effect.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MovementEffects {
    pub jump_boost: u8,
    pub slow_falling: bool,
    pub speed: u8,
    pub slowness: u8,
    pub levitation: u8,
    pub weaving: bool,
    /// How far the player is frozen, from 0 to 1.
    pub cold: f32,
}

impl MovementEffects {
    /// Carry them on `body`.
    fn act_on(&self, body: &mut Body) {
        body.jump_boost = self.jump_boost;
        body.slow_falling = self.slow_falling;
        body.levitation = self.levitation;
        body.weaving = self.weaving;
        body.speed = self.speed;
        body.slowness = self.slowness;
        body.cold = self.cold;
        body.follow_speed();
    }

    /// These with the cold of `now`: it changes a little with every input, which is
    /// no change a client hears of late.
    fn as_cold_as(self, now: &Self) -> Self {
        Self {
            cold: now.cold,
            ..self
        }
    }
}

/// `what` with one input less left, until there is none.
fn count_down<T>(what: Option<(T, u8)>) -> Option<(T, u8)> {
    what.and_then(|(what, left)| Some((what, left.checked_sub(1)?)))
}

/// What a player wears that changes how it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MovementGear {
    pub enchantments: Enchantments,
    /// Leather boots: powder snow carries it.
    pub leather_boots: bool,
}

/// The elytra a player wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Elytra {
    /// None: it does not glide.
    #[default]
    None,
    /// One too worn to start a glide with; a glide goes on until the server ends it.
    WornOut,
    /// One to glide with.
    Fit,
}

/// What the server knows about a player besides its movement, for one
/// input.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Situation {
    /// Flying in a game mode that can fly, or a spectator.
    pub flight: bool,
    /// Whether the input may start a glide or go on with one.
    pub elytra: Elytra,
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
    /// The copy's velocity after it: what a knockback keeps half of.
    pub velocity: [f32; 3],
    /// The simulation worked out no finite position or velocity
    /// ([`super::Changes::not_finite`]): a bug to log.
    pub not_finite: bool,
    /// The velocity to send with a correction, if the client gets one.
    pub correction: Option<[f32; 3]>,
    pub judgement: Judgement,
    /// If the copy glided through the input, up or down how fast it came into it.
    /// The move itself says less: the ground cuts the last one short.
    pub glide: Option<f32>,
    /// The copy took a velocity the server gave it a while ago, as its client had not
    /// shown it: the player did not stop falling where it was given.
    pub late_push: bool,
}

/// The server's copy of a player's movement.
#[derive(Debug, Clone, PartialEq)]
pub struct Motion {
    pub body: Body,
    pub authority: Authority,
    /// A velocity the server gave the player ([`Impulse::To`]): the copy's from
    /// the next input on.
    push: Option<[f32; 3]>,
    /// Inputs left that a firework rocket drives ([`Impulse::Rocket`]).
    rocket: u64,
    /// Corrections sent.
    pub corrections: u32,
    /// How the last input was taken.
    pub last: Option<Judgement>,
    /// Inputs left of the [`PUSH_SETTLE`] after a knockback.
    pushed: u8,
    /// Knockbacks the client had not seen when the copy took its state, the
    /// oldest first, each with the inputs left in which it may still show.
    late: Vec<([f32; 3], u8)>,
    /// Inputs left of the [`DEAF`] after a knockback the client did not show in
    /// time. In the first [`PUSH_SETTLE`] of them nothing is trusted, so it plays
    /// out on the copy.
    deaf: u8,
    unheard: Option<Unheard>,
    /// The effects of the last input, and those before they last changed with
    /// the inputs left in which the client may still go by them.
    effects: MovementEffects,
    late_effects: Option<(MovementEffects, u8)>,
    /// The last input flew: the one that ends a flight still moves as one.
    flew: bool,
    /// The part of its keys' push the client was last seen to move by where that was not
    /// all ([`Way::of_less`]), and the inputs left in which the copy goes on by it while
    /// where the client is does not tell.
    less: Option<(f32, u8)>,
    /// How much less far than allowed the client went while it was trusted, at
    /// most [`SPARE`]: it may still catch up on that.
    spare: f32,
    /// No input since joining or respawning yet.
    settling: bool,
    /// The jump key was pressed, once or an odd number of times, in inputs that were
    /// not played ([`Motion::hold`]): what it does to an elytra is still to come.
    held_press: bool,
    /// A glide of the copy ended since [`Motion::take_closed`] was asked.
    closed: bool,
    /// Where the server moved the copy to ([`Motion::moved`]) and its client may not
    /// have gone yet, the oldest first, each with the inputs left in which it may show.
    moves: Vec<([f32; 3], u8)>,
}

/// The copy as it would be without the last knockback, for a client that has not
/// heard of it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Unheard {
    body: Body,
    /// The knockback.
    push: [f32; 3],
    /// [`Motion::pushed`] without it.
    pushed: u8,
    /// Inputs left in which the client may not have heard of it.
    left: u8,
}

impl Unheard {
    /// One input later, until there is none left.
    fn later(mut self) -> Option<Self> {
        self.left = self.left.checked_sub(1)?;
        self.pushed = self.pushed.saturating_sub(1);
        Some(self)
    }
}

/// `to - from`, per axis.
fn offset(from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|axis| to[axis] - from[axis])
}

/// The length of the way `parts`, by operations that every system rounds alike, which
/// the C library's `hypot` need not.
fn length<const N: usize>(parts: [f32; N]) -> f32 {
    let squares = parts.map(|part| f64::from(part) * f64::from(part));
    squares.iter().sum::<f64>().sqrt() as f32
}

/// How fast `velocity` is in all.
fn speed(velocity: [f32; 3]) -> f32 {
    length(velocity)
}

/// The distance between `a` and `b`.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    speed(offset(a, b))
}

/// The horizontal distance between `a` and `b`.
fn horizontal(a: [f32; 3], b: [f32; 3]) -> f32 {
    length([a[0] - b[0], a[2] - b[2]])
}

/// Whether `test` holds for every block position of `area`, reaching `below`
/// layers under it.
fn every_block(area: &Aabb, below: i32, test: impl Fn([i32; 3]) -> bool) -> bool {
    let (min, max) = area.block_range();
    (min[0]..=max[0])
        .all(|x| (min[1] - below..=max[1]).all(|y| (min[2]..=max[2]).all(|z| test([x, y, z]))))
}

/// Whether a player's box `height` tall gets from `from` to `to` the way the
/// simulation moves one: up or down, then along x, then z, or up a step first
/// ([`go`]). A block the box starts beside is in its way, however far behind it
/// `to` is.
fn fits_through(terrain: &impl Terrain, from: [f32; 3], to: [f32; 3], height: f32) -> bool {
    let start = Aabb::from_feet(from, WIDTH, height);
    let [dx, dy, dz] = offset(from, to);
    let arrives = |bb: Aabb| {
        let at = bb.feet();
        (0..3).all(|axis| (at[axis] - to[axis]).abs() <= 2.0 * slack(to[axis]))
    };
    let straight = || Some(go(terrain, start, [dx, dy, dz])?.0);
    let over_a_step = || {
        let (up, risen) = go(terrain, start, [0.0, STEP_HEIGHT, 0.0])?;
        let (across, _) = go(terrain, up, [dx, 0.0, dz])?;
        Some(go(terrain, across, [0.0, dy - risen[1], 0.0])?.0)
    };
    straight().is_some_and(arrives) || over_a_step().is_some_and(arrives)
}

/// Where `bb` ends that goes `by` along y, then x, then z, and how far it came.
/// The blocks the simulation does not reproduce are not in its way (a client moves
/// through them as vanilla); `None` if one is that is not loaded.
///
/// It reads the blocks along the way alone. The two ends can be far apart (the copy
/// thrown one way, a client that has not heard of it gone the other), and the box
/// between them holds a hundred thousand.
fn go(terrain: &impl Terrain, mut bb: Aabb, by: [f32; 3]) -> Option<(Aabb, [f32; 3])> {
    let mut came = [0.0; 3];
    for axis in [1, 0, 2] {
        if by[axis] == 0.0 {
            continue;
        }
        let mut leg = [0.0; 3];
        leg[axis] = by[axis];
        let area = bb.expand(leg);
        if !terrain.loaded(&area) {
            return None;
        }
        let mut boxes = collisions(terrain, &area.inflate([1.0e-3; 3]));
        boxes.retain(|b| {
            let middle = [0, 1, 2].map(|axis| ((b.min[axis] + b.max[axis]) * 0.5).floor() as i32);
            terrain.confirmed(middle)
        });
        let (end, went) = clip_all(bb, leg, &boxes);
        bb = end;
        came[axis] = went[axis];
    }
    Some((bb, came))
}

/// Whether a player's box at `feet` stands on something: a block's top right
/// under it, or powder snow, if it `treads_snow`. Not a wall it is beside, which
/// the wire's rounding can put it a little into.
fn stands(terrain: &impl Terrain, feet: [f32; 3], height: f32, treads_snow: bool) -> bool {
    let snow = treads_snow
        && feet[1] - feet[1].floor() <= slack(feet[1])
        && snow_at(terrain, [feet[0], feet[1] - 0.5, feet[2]]);
    let under = Aabb::from_feet(feet, WIDTH, height)
        .offset([0.0, -TINY, 0.0])
        .inflate([-slack(feet[0]), 0.0, -slack(feet[2])]);
    let top_under = |b: &Aabb| b.intersects(&under) && (b.max[1] - feet[1]).abs() <= TINY;
    snow || (super::obstacles(terrain, feet[1], &under)
        .iter()
        .any(top_under)
        && !authority::inside_blocks(terrain, feet, height))
}

/// Whether a client at `feet` would be in an actor or the head of a piston that the copy
/// is not in: one it stands on or beside. A place a little into it is not taken, or the
/// copy would fall through what carries it.
fn enters(terrain: &impl Terrain, copy: &Body, feet: [f32; 3]) -> bool {
    let within = feet.map(|v| -slack(v));
    let own = copy.aabb();
    let there = Aabb::from_feet(feet, WIDTH, copy.pose().height()).inflate(within);
    super::obstacles(terrain, own.min[1], &there)
        .iter()
        .any(|solid| solid.intersects(&there) && !own.inflate(within).intersects(solid))
}

/// The terrain to a player in leather boots, `feet` high: the powder snow under
/// them is a block like others (not measured).
struct Booted<'a, T> {
    terrain: &'a T,
    feet: f32,
}

impl<T: Terrain> Terrain for Booted<'_, T> {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.terrain.collisions(area, out);
        let (min, max) = area.block_range();
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    let snow = self.block([x, y, z]).kind == BlockKind::PowderSnow;
                    if snow && (y + 1) as f32 <= self.feet + slack(self.feet) {
                        let min = [x as f32, y as f32, z as f32];
                        let max = min.map(|v| v + 1.0);
                        out.push(Aabb { min, max });
                    }
                }
            }
        }
    }

    fn loaded(&self, area: &Aabb) -> bool {
        self.terrain.loaded(area)
    }

    fn block(&self, pos: [i32; 3]) -> super::Block {
        self.terrain.block(pos)
    }

    fn confirmed(&self, pos: [i32; 3]) -> bool {
        self.terrain.confirmed(pos)
    }

    fn actors(&self, area: &Aabb, out: &mut Vec<Solid>) {
        self.terrain.actors(area, out);
    }
}

/// Whether the block at `at` is powder snow.
fn snow_at(terrain: &impl Terrain, at: [f32; 3]) -> bool {
    terrain.block(at.map(|v| v.floor() as i32)).kind == BlockKind::PowderSnow
}

/// The highest pose there is room for at `feet`: a player crawls while a block is in
/// its ducking box but not in its low one (BDS 1.26.51: stone, glass and oak leaves at
/// eye height), and ducks while one is only in its standing box (`top_slab_at_head` of
/// `corpus-closing.json`). In a block at its feet it stands. `None` while the blocks
/// there are not loaded.
pub fn room_at(terrain: &impl Terrain, feet: [f32; 3]) -> Option<Pose> {
    let standing = Aabb::from_feet(feet, WIDTH, Pose::Standing.height());
    if !terrain.loaded(&standing) {
        return None;
    }
    let inside = |pose: Pose| authority::inside_blocks(terrain, feet, pose.height());
    Some(if !inside(Pose::Standing) || inside(Pose::Low) {
        Pose::Standing
    } else if inside(Pose::Sneaking) {
        Pose::Low
    } else {
        Pose::Sneaking
    })
}

/// How far past the copy's own simulation of an input a client's state is
/// taken: what the thing it is trusted for can add.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Allowance {
    /// What it can add to the copy's sideways move in one input.
    push: f32,
    /// How far over where it started the input a player can be.
    climb: Option<f32>,
    /// How much faster than the copy a player can fall.
    sink: f32,
    /// How fast upwards it carries a player, if it does.
    lift: Option<f32>,
    /// How much farther sideways it may catch up in all, which gives it no
    /// speed.
    spare: f32,
    /// Whether powder snow is ground.
    treads_snow: bool,
    /// How much a current pushes it in one input, any way.
    current: f32,
}

/// The higher of what there is.
fn higher(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    a.zip(b).map(|(a, b)| a.max(b)).or(a).or(b)
}

impl Allowance {
    /// Both at once.
    fn and(self, other: Self) -> Self {
        Self {
            push: self.push + other.push,
            climb: higher(self.climb, other.climb),
            sink: self.sink + other.sink,
            lift: higher(self.lift, other.lift),
            spare: self.spare.max(other.spare),
            treads_snow: self.treads_snow || other.treads_snow,
            current: self.current + other.current,
        }
    }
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
            rocket: 0,
            corrections: 0,
            last: None,
            pushed: 0,
            late: Vec::new(),
            deaf: 0,
            unheard: None,
            effects: MovementEffects::default(),
            late_effects: None,
            flew: false,
            less: None,
            spare: 0.0,
            settling: true,
            held_press: false,
            closed: false,
            moves: Vec::new(),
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
        self.body.moved = false;
        self.push = None;
        self.rocket = 0;
        self.pushed = 0;
        self.late.clear();
        self.deaf = 0;
        self.unheard = None;
        self.flew = false;
        self.spare = 0.0;
        self.held_press = false;
        self.moves.clear();
    }

    /// Whether a glide of the copy ended since this was last asked, once a server tick:
    /// more than one input can come in one, and a later one can have begun another.
    pub fn take_closed(&mut self) -> bool {
        std::mem::take(&mut self.closed)
    }

    /// The server ended the player's glide (its elytra is worn out or off, or it
    /// never took the start): the copy falls from the next input on.
    pub fn end_glide(&mut self) {
        self.closed |= self.body.gliding;
        self.body.gliding = false;
        if let Some(unheard) = &mut self.unheard {
            unheard.body.gliding = false;
        }
    }

    /// Whether the copy can open an elytra with this input, and what a press of the
    /// jump key did in one that was not played.
    fn wear_elytra(&mut self, elytra: Elytra, terrain: &impl Terrain) {
        if elytra == Elytra::None {
            self.end_glide();
        }
        let pressed = std::mem::take(&mut self.held_press);
        let unheard = self.unheard.as_mut().map(|unheard| &mut unheard.body);
        for body in [Some(&mut self.body), unheard].into_iter().flatten() {
            body.elytra = elytra == Elytra::Fit;
            if pressed {
                super::toggle_glide(body, terrain, &mut Changes::default());
            }
        }
    }

    /// The server gives the player a velocity, which the copy takes before an
    /// input moves it. The one way for the server to move a player that is not a
    /// teleport: the client's own claim has no part in it, and the input is
    /// judged against the result. One that is no number is ignored, and none is
    /// faster than [`FASTEST`]: a caller that adds to the copy's own velocity again
    /// and again (a riptide throw every ten inputs of a glide) would add it up to
    /// 600 blocks a second.
    pub fn give(&mut self, impulse: Impulse) {
        if !impulse.is_finite() {
            return;
        }
        match impulse {
            Impulse::To(velocity) => {
                self.push = Some(velocity.map(|v| v.clamp(-FASTEST, FASTEST)));
            }
            Impulse::Rocket { inputs } => self.rocket = inputs,
        }
    }

    /// Something moved the player by `by` in the server's own tick, as far as there was
    /// room for it: a piston, the lid of a shulker box. BDS moves its own copy of it,
    /// whatever the client reports (1.26.51, `corpus-moved.json`), and slime has it fly
    /// on at `thrown`, whatever its speed was (`walk_up_slime`, `carry_slime_plain`).
    ///
    /// Its client sees that later and goes there by itself. Until it can have, a place
    /// it reports counts as if it had: from the way that is still to come. That is all
    /// it may be behind by: what the copy does after it by its own speed, a flight or a
    /// fall, is judged like any other move, as BDS judges it.
    pub fn moved(&mut self, by: [f32; 3], thrown: Option<[f32; 3]>) {
        if !super::finite(by) || thrown.is_some_and(|speed| !super::finite(speed)) {
            return;
        }
        let thrown = thrown.map(|speed| speed.map(|v| v.clamp(-FASTEST, FASTEST)));
        for body in [
            Some(&mut self.body),
            self.unheard.as_mut().map(|unheard| &mut unheard.body),
        ]
        .into_iter()
        .flatten()
        {
            body.moved_by(by);
            if let Some(thrown) = thrown {
                body.velocity = thrown;
                // Its keys act as in the air right away (`walk_up_slime`), or as on the
                // ground if it is thrown along it (`walk_side_slime`).
                body.on_ground &= thrown[1] <= 0.0;
            }
        }
        if by != [0.0; 3] {
            self.moves.push((by, LATE));
            let most = self.moves.len().saturating_sub(MOST_MOVES);
            self.moves.drain(..most);
        }
    }

    /// `claim` as if its client had gone every way the server moved the copy by: of
    /// those the last ones may be missing, and which is told by where it comes nearest
    /// to the copy at `feet`. What it has gone is not asked again; where it may have
    /// gone some or none (there and back again), it still may have to.
    fn caught_up(&mut self, claim: [f32; 3], feet: [f32; 3]) -> [f32; 3] {
        let (mut nearest, mut gone) = (claim, self.moves.len());
        let mut to = claim;
        for (which, (by, _)) in self.moves.iter().enumerate().rev() {
            to = [0, 1, 2].map(|axis| to[axis] + by[axis]);
            let (left, least) = (distance(to, feet), distance(nearest, feet));
            if left < least {
                nearest = to;
            }
            // As near, but for the rounding of the sums.
            if left <= least + TINY {
                gone = which;
            }
        }
        self.moves.drain(..gone);
        nearest
    }

    /// One input, in `situation`. The judgement is [`Judgement::Refused`] when
    /// the input is trusted but farther from the copy than the trust reaches:
    /// it is rejected whole and the copy does not change. Its angles count as
    /// [`Controls::in_range`] has them.
    pub fn input(
        &mut self,
        input: &Input,
        terrain: &impl Terrain,
        situation: &Situation,
    ) -> Outcome {
        let input = &Input {
            controls: input.controls.in_range(),
            ..*input
        };
        let glided = self.body.gliding;
        let outcome = self.take(input, terrain, situation);
        self.closed |= glided && !self.body.gliding;
        self.moves.retain_mut(|(_, left)| {
            *left = left.saturating_sub(1);
            *left > 0
        });
        // The rocket burns on through inputs that are not simulated.
        self.rocket = self.rocket.saturating_sub(1);
        self.last = Some(outcome.judgement);
        self.corrections += u32::from(outcome.correction.is_some());
        outcome
    }

    /// An input past what the player's time allows ([`super::pace`]): it is not
    /// played, the copy stays as it is, and a client that says it is elsewhere is
    /// corrected to it. A press of its jump key opens or closes an elytra with the
    /// next one that is played.
    pub fn hold(&mut self, input: &Input) -> Outcome {
        self.held_press ^= input.controls.jump && !self.body.jump_held;
        self.body.jump_held = input.controls.jump;
        if let Some(unheard) = &mut self.unheard {
            unheard.body.jump_held = input.controls.jump;
        }
        let verdict = self.authority.hold(self.body.feet, input.feet);
        let judgement = Judgement::Judged(verdict);
        let corrected = verdict == Verdict::Correct;
        self.last = Some(judgement);
        self.corrections += u32::from(corrected);
        Outcome {
            feet: self.body.feet,
            on_ground: self.body.on_ground,
            jumped: false,
            velocity: self.body.velocity,
            not_finite: false,
            correction: corrected.then_some(self.body.velocity),
            judgement,
            glide: None,
            late_push: false,
        }
    }

    /// The velocity the next input starts from: what the server last gave the
    /// player, if no input has played it yet, or the copy's own.
    pub fn next_velocity(&self) -> [f32; 3] {
        self.push.unwrap_or(self.body.velocity)
    }

    /// Whether a velocity the server gave the player ([`Impulse::To`]) is still to be
    /// played, the last input played one, or something moved it a moment ago.
    pub fn just_pushed(&self) -> bool {
        self.push.is_some() || self.pushed == PUSH_SETTLE || !self.moves.is_empty()
    }

    /// What `input` is trusted for besides flight and what that allows: the
    /// blocks around the copy or a crawl space. Both at once add up.
    fn allowance(
        &self,
        input: &Input,
        terrain: &impl Terrain,
        gear: &MovementGear,
    ) -> Option<(Trust, Allowance)> {
        let body = &self.body;
        let search = body.reach();
        let mut found: Option<(Trust, Allowance)> = None;
        let mut add = |trust, allowance: Allowance| {
            found = Some(match found {
                Some((first, before)) => (first, before.and(allowance)),
                None => (trust, allowance),
            });
        };
        if !every_block(&search, 1, |pos| terrain.confirmed(pos)) {
            add(Trust::Block, unmeasured_blocks(body, input, terrain, gear));
        }
        if room_at(terrain, body.feet).is_some_and(|pose| pose != Pose::Standing) {
            add(Trust::Crawl, Allowance::default());
        }
        found
    }

    /// Carry the player's movement effects and `gear` on the copy, and remember the
    /// effects it had before.
    fn follow(&mut self, effects: &MovementEffects, gear: &MovementGear) {
        let before = self.effects.as_cold_as(effects);
        self.late_effects = if before == *effects {
            count_down(self.late_effects).map(|(late, left)| (late.as_cold_as(effects), left))
        } else {
            Some((before, LATE))
        };
        self.effects = *effects;
        self.body.enchantments = gear.enchantments;
        effects.act_on(&mut self.body);
    }

    /// The input, judged, trusted or refused.
    fn take(&mut self, input: &Input, terrain: &impl Terrain, situation: &Situation) -> Outcome {
        let claim = input.feet;
        self.follow(&situation.effects, &situation.gear);
        // Asked of the first input after the blocks around the spawn point are loaded:
        // before that nobody can say where the client may be, and the copy stays put.
        let spawn = Aabb::from_feet(self.body.feet, WIDTH, Pose::Standing.height());
        if self.settling && terrain.loaded(&spawn) {
            self.settling = false;
            if self.settles(input, terrain) {
                return self.settled(input, terrain, &situation.gear);
            }
        }
        if self.authority.resting() {
            // The first input after a teleport: the copy stays at rest at
            // the destination, whatever the input says.
            let verdict = self.authority.judge_rest(self.body.feet, claim);
            rest(&mut self.body, terrain);
            self.body.jump_held = input.controls.jump;
            return Outcome {
                feet: self.body.feet,
                on_ground: true,
                jumped: false,
                velocity: self.body.velocity,
                not_finite: false,
                correction: (verdict == Verdict::Correct).then_some([0.0; 3]),
                judgement: Judgement::Judged(verdict),
                glide: None,
                late_push: false,
            };
        }
        if std::mem::replace(&mut self.flew, situation.flight) || situation.flight {
            return self.fly(input, terrain, situation);
        }
        self.simulate(input, terrain, situation)
    }

    /// Simulate `input` on the copy, then take the client's state as far as
    /// something it is trusted for allows, or judge its position.
    fn simulate(
        &mut self,
        input: &Input,
        terrain: &impl Terrain,
        situation: &Situation,
    ) -> Outcome {
        let (claim, controls) = (input.feet, input.controls);
        self.deaf = self.deaf.saturating_sub(1);
        self.pushed = self.pushed.saturating_sub(1);
        self.unheard = self.unheard.and_then(Unheard::later);
        self.less = count_down(self.less);
        let mut late_push = false;
        if let Some(push) = self.overdue() {
            late_push = self.push.is_none();
            // Played now, by a newer one if there is one, and judged.
            self.push = self.push.or(Some(push));
            self.deaf = DEAF;
        }
        let trusted = if self.deaf <= DEAF - PUSH_SETTLE {
            self.allowance(input, terrain, &situation.gear)
        } else {
            None
        };
        if let Some(push) = self.push.take() {
            // The copy plays it now; its client may not have heard of it yet.
            self.unheard = (self.deaf == 0).then_some(Unheard {
                body: self.body,
                push,
                pushed: self.pushed,
                left: LATE,
            });
            self.body.velocity = push;
            self.pushed = PUSH_SETTLE;
        }
        let pull = self.authority.take_pull();
        let own = self.body.velocity;
        for (velocity, pull) in self.body.velocity.iter_mut().zip(pull) {
            *velocity += pull;
        }
        self.wear_elytra(situation.elytra, terrain);
        if self.rocket > 0 {
            impulse::drive(&mut self.body, &controls);
            if let Some(unheard) = &mut self.unheard {
                impulse::drive(&mut unheard.body, &controls);
            }
        }
        let before = self.body;
        let mut after = Way::of(before, controls, input, terrain);
        let mut heard = Heard::All;
        if trusted.is_none() {
            for (which, (velocity, _)) in self.late.iter().enumerate() {
                // A push the copy still owes its client, which shows it now.
                let velocity = *velocity;
                let now = Way::of(Body { velocity, ..before }, controls, input, terrain);
                if now.apart(claim) < after.apart(claim) {
                    heard = Heard::Now(which);
                    after = now;
                }
            }
            if after.apart(claim) > TINY
                && let Some((effects, _)) = self.late_effects
            {
                // Effects that changed a moment ago, which it still moves by.
                let mut before = after.before;
                effects.act_on(&mut before);
                let still = Way::of(before, controls, input, terrain);
                if still.apart(claim) < after.apart(claim) {
                    after = still;
                }
            }
        }
        if after.meets(claim) {
            self.less = None;
        }
        if let Some((trust, allowance)) = trusted {
            let ways = self.ways(after, &allowance, input, terrain);
            if let Some(taken) = self.nearest(&ways, &allowance, input, terrain) {
                let way = taken.way;
                let far = way.far(&allowance);
                let went = horizontal(taken.body.feet, way.before.feet);
                self.spare = (self.spare + far - went).clamp(0.0, SPARE);
                heard = way.heard;
                if taken.left <= TINY {
                    self.unheard = None;
                    self.hears(heard, input, terrain);
                    let late_push = late_push || matches!(heard, Heard::Now(_));
                    let outcome = self.trusted(taken.body, trust, &way.changes);
                    return self.told(outcome, &way.before, late_push);
                }
                // As far as the client can have come, and judged for the rest.
                after = Way {
                    after: taken.body,
                    ..way
                };
            }
        } else if keys(&controls) && self.deaf <= DEAF - PUSH_SETTLE && !after.meets(claim) {
            // The pull is the copy's, not the client's.
            let unpulled = match heard {
                Heard::Now(_) => after.before,
                _ => Body {
                    velocity: own,
                    ..after.before
                },
            };
            let less = Way::of_less(unpulled, input, terrain);
            if let Some((part, way)) = less.filter(|(_, way)| way.meets(claim)) {
                if after.apart(claim) > TINY {
                    self.less = Some((part, LATE));
                }
                self.hears(heard, input, terrain);
                let late_push = late_push || matches!(heard, Heard::Now(_));
                let outcome = self.trusted(way.after, Trust::Slowed, &way.changes);
                return self.told(outcome, &way.before, late_push);
            }
            if let Some((part, _)) = self.less {
                // Off for another reason: far off it does not tell what its keys do, and
                // they most likely still do what they did.
                let less = Way::of(after.before, only(&controls, part), input, terrain);
                let apart = after.apart(claim);
                if apart > authority::ACCEPT || less.apart(claim) < apart {
                    after = less;
                }
            }
        }
        self.hears(heard, input, terrain);
        let late_push = late_push || matches!(heard, Heard::Now(_));
        let outcome = self.judged(after, input, terrain);
        self.told(outcome, &after.before, late_push)
    }

    /// Every copy the client can be in this input: `own`, the server's, and
    /// where that does not agree with it, those without what it has not heard of
    /// yet, or that it may be for all the server knows.
    fn ways(
        &self,
        own: Way,
        allowance: &Allowance,
        input: &Input,
        terrain: &impl Terrain,
    ) -> Vec<Way> {
        if own.apart(input.feet) <= TINY {
            // Where the client is agrees; how fast it says it goes may not.
            let near = (self.pushed > 0).then(|| {
                let still = Way::of(own.before, let_go(&input.controls), input, terrain);
                Near::of(&still, &own, allowance)
            });
            return vec![Way { near, ..own }];
        }
        let mut ways = Vec::new();
        let before = own.before;
        let now = |(which, (velocity, _)): (usize, &([f32; 3], u8))| {
            let velocity = *velocity;
            (Body { velocity, ..before }, Heard::Now(which))
        };
        let bodies = [
            Some((before, Heard::All)),
            // Held crouching under a ceiling, or crawling there.
            before.crouched.then_some((
                Body {
                    crouched: false,
                    ..before
                },
                Heard::All,
            )),
            self.unheard
                .map(|unheard| (unheard.body, Heard::Not(unheard))),
        ];
        let bodies = bodies.into_iter().flatten();
        let bodies = bodies.chain(self.late.iter().enumerate().map(now));
        let effects = [Some(self.effects), self.late_effects.map(|late| late.0)];
        for (body, heard) in bodies {
            let knocked = match heard {
                Heard::All => self.pushed > 0,
                Heard::Now(_) => true,
                Heard::Not(unheard) => unheard.pushed > 0,
            };
            for effects in effects.into_iter().flatten() {
                let mut before = body;
                before.enchantments = self.body.enchantments;
                effects.act_on(&mut before);
                let mut add = |of: &dyn Fn(Controls) -> Way| {
                    // Any client may let go of the keys, so it need not brake as
                    // hard as the copy.
                    let still = of(let_go(&input.controls));
                    let near = |way: &Way| knocked.then(|| Near::of(&still, way, allowance));
                    let pressed = keys(&input.controls).then(|| {
                        let way = of(input.controls);
                        Way {
                            heard,
                            near: near(&way),
                            ..way
                        }
                    });
                    let near = pressed.map_or_else(|| near(&still), |way| way.near);
                    let still = Way {
                        heard,
                        coasts: pressed.is_some(),
                        near,
                        ..still
                    };
                    ways.extend(pressed);
                    ways.push(still);
                };
                add(&|controls| Way::of(before, controls, input, terrain));
                if allowance.treads_snow {
                    let feet = before.feet[1];
                    let booted = Booted { terrain, feet };
                    add(&|controls| Way::of(before, controls, input, &booted));
                }
            }
        }
        ways
    }

    /// The nearest to where `input` says the client is that one of `ways` takes
    /// it: by what `allowance` adds alone, and only if nothing gets there so by
    /// what the client went less far before ([`SPARE`]). That is for catching up.
    /// Of several that get equally near, the likeliest: the one that comes nearest
    /// to it by itself.
    fn nearest(
        &self,
        ways: &[Way],
        allowance: &Allowance,
        input: &Input,
        terrain: &impl Terrain,
    ) -> Option<Taken> {
        let from = self.body.feet;
        let catching_up = Allowance {
            spare: self.spare,
            ..*allowance
        };
        let left = |way: &Way, allowance| {
            distance(way.within(input.feet, allowance), input.feet).max(TINY)
        };
        let mut nearest: Option<Taken> = None;
        for allowance in [allowance, &catching_up] {
            let most = nearest.as_ref().map_or(f32::INFINITY, |taken| taken.left);
            if most <= TINY {
                break;
            }
            // Ranked by where each would end: only the best need a way there.
            let mut ranked: Vec<(f32, &Way)> = ways
                .iter()
                .map(|way| (left(way, allowance), way))
                .filter(|(left, _)| *left < most)
                .collect();
            ranked.sort_by(|(left, a), (other, b)| {
                let apart = |way: &Way| way.apart(input.feet);
                left.total_cmp(other)
                    .then(a.coasts.cmp(&b.coasts))
                    .then_with(|| apart(a).total_cmp(&apart(b)))
            });
            let taken = ranked.into_iter().find_map(|(left, way)| {
                let body = way.take(input, allowance, terrain)?;
                // Also from where the copy is, if that is elsewhere.
                let height = body.pose().height().min(way.before.pose().height());
                let gets_there =
                    way.before.feet == from || fits_through(terrain, from, body.feet, height);
                gets_there.then_some(Taken {
                    body,
                    way: *way,
                    left,
                })
            });
            nearest = taken.or(nearest);
        }
        nearest
    }

    /// One input less for the knockbacks the client has not shown; the last of
    /// them, all given up, if it had the time to hear of the first.
    fn overdue(&mut self) -> Option<[f32; 3]> {
        for (_, left) in &mut self.late {
            *left = left.saturating_sub(1);
        }
        if self.late.first()?.1 > 0 {
            return None;
        }
        let (push, _) = self.late.pop()?;
        self.late.clear();
        Some(push)
    }

    /// What the client has `heard` of the last push by this input, for the next.
    fn hears(&mut self, heard: Heard, input: &Input, terrain: &impl Terrain) {
        match heard {
            // What the copy has not played stays to come.
            Heard::Not(Unheard { push, pushed, .. }) => {
                self.pushed = pushed;
                self.unheard = None;
                // Past the most it can be behind by, the newest counts, by the time
                // the client had for the one before.
                self.late.truncate(MOST_LATE);
                match self.late.get_mut(MOST_LATE - 1) {
                    Some(last) => last.0 = push,
                    None => self.late.push((push, LATE)),
                }
            }
            // It hears of them in order.
            Heard::Now(which) => {
                self.pushed = PUSH_SETTLE;
                self.late.drain(..=which);
            }
            Heard::All => {}
        }
        if let Some(Unheard { body, .. }) = &mut self.unheard {
            *body = Way::of(*body, input.controls, input, terrain).after;
        }
    }

    /// Judge where `input` says the client is against the copy after `way`.
    fn judged(&mut self, way: Way, input: &Input, terrain: &impl Terrain) -> Outcome {
        self.body = way.after;
        let height = self.body.pose().height();
        let copy = self.body;
        let free = |feet| {
            !authority::inside_blocks(terrain, feet, height) && !enters(terrain, &copy, feet)
        };
        let claim = self.caught_up(input.feet, self.body.feet);
        // With no ground near under it, its word would let it jump in the air.
        let below = [claim[0], claim[1] - authority::MOST, claim[2]];
        let under = Aabb::from_feet(below, WIDTH, authority::MOST).inflate([
            -slack(claim[0]),
            0.0,
            -slack(claim[2]),
        ]);
        let stands = input.flags.vertical_collision && super::collides(terrain, &under);
        let verdict = self.authority.judge(&mut self.body, claim, stands, free);
        Outcome {
            feet: self.body.feet,
            on_ground: self.body.on_ground,
            jumped: way.changes.jumped,
            velocity: self.body.velocity,
            not_finite: way.changes.not_finite,
            correction: (verdict == Verdict::Correct).then_some(self.body.velocity),
            judgement: Judgement::Judged(verdict),
            glide: None,
            late_push: false,
        }
    }

    /// `outcome` of an input the copy came into as `before`, with what a fall is
    /// counted by.
    fn told(&self, outcome: Outcome, before: &Body, late_push: bool) -> Outcome {
        Outcome {
            glide: self.body.gliding.then_some(before.velocity[1]),
            late_push,
            ..outcome
        }
    }

    /// The copy becomes `body`, the client's state as far as it was taken.
    fn trusted(&mut self, body: Body, trust: Trust, changes: &Changes) -> Outcome {
        self.body = body;
        self.authority.synced();
        Outcome {
            feet: body.feet,
            on_ground: body.on_ground,
            jumped: changes.jumped,
            velocity: body.velocity,
            not_finite: changes.not_finite,
            correction: None,
            judgement: Judgement::Trusted(trust),
            glide: None,
            late_push: false,
        }
    }

    /// Whether a client that joined or respawned is where it can be by now:
    /// within [`SPAWN_SETTLE`] of the spawn point, in no block, and with a way
    /// there. The spawn point is the server's choice (a configured location can
    /// sit inside a block): from inside one there is no way to ask for.
    /// Elsewhere the input is simulated from the spawn point and judged, as BDS
    /// judges the first input after a respawn.
    fn settles(&self, input: &Input, terrain: &impl Terrain) -> bool {
        let (spawn, claim) = (self.body.feet, input.feet);
        let d = offset(spawn, claim);
        let height = room_at(terrain, claim).unwrap_or(Pose::Standing).height();
        let inside = |feet| authority::inside_blocks(terrain, feet, height);
        d.iter().map(|v| v * v).sum::<f32>() <= SPAWN_SETTLE * SPAWN_SETTLE
            && (d == [0.0; 3]
                || (!inside(claim)
                    && (inside(spawn) || fits_through(terrain, spawn, claim, height))))
    }

    /// The copy starts where the client is, no faster than a player that came
    /// to rest at the spawn point can be by its first input: walking off,
    /// jumping or falling.
    fn settled(&mut self, input: &Input, terrain: &impl Terrain, gear: &MovementGear) -> Outcome {
        let mut body = self.body;
        body.feet = input.feet;
        let walk = body.sprint_speed() * WALK_TOP;
        body.velocity = slower(input.velocity, walk);
        // Two blocks of falling, or a jump's first input.
        let jump = (JUMP_VELOCITY - GRAVITY) * VERTICAL_DRAG;
        let fall = (2.0 * GRAVITY * SPAWN_SETTLE).sqrt();
        body.velocity[1] = input.velocity[1].clamp(-fall, jump);
        let height = body.pose().height();
        body.on_ground = input.flags.vertical_collision
            && stands(terrain, body.feet, height, gear.leather_boots);
        body.vertical_collision = body.on_ground;
        body.horizontal_collision = input.flags.horizontal_collision;
        body.sneaking = input.controls.sneak;
        body.crouched = false;
        carry_on(&mut body, input);
        body.jump_held = input.controls.jump;
        body.jump_delay = if input.controls.jump && input.flags.start_jumping {
            JUMP_DELAY - 1
        } else {
            0
        };
        self.push = None;
        let changes = Changes {
            jumped: input.flags.start_jumping,
            ..Changes::default()
        };
        self.trusted(body, Trust::Spawn, &changes)
    }

    /// A flying client's position and velocity, which the server lets it
    /// choose, and the state the simulation carries from one input to the next
    /// as the client's flags report it, so the copy picks up where the client
    /// is when it lands. Too far, the input is rejected whole.
    ///
    /// So BDS still moves the input a flight ends with, and the press of the jump key
    /// that ends it opens an elytra, which carries the player from the next one on
    /// (1.26.51, `fly_stop_double`).
    fn fly(&mut self, input: &Input, terrain: &impl Terrain, situation: &Situation) -> Outcome {
        let (controls, flags, elytra) = (input.controls, input.flags, situation.elytra);
        let d = offset(self.body.feet, input.feet);
        if d.iter().map(|v| v * v).sum::<f32>() > MAX_TRUSTED_MOVE * MAX_TRUSTED_MOVE {
            return Outcome {
                feet: self.body.feet,
                on_ground: self.body.on_ground,
                jumped: false,
                velocity: self.body.velocity,
                not_finite: false,
                correction: None,
                judgement: Judgement::Refused(Trust::Flight),
                glide: None,
                late_push: false,
            };
        }
        let mut body = self.body;
        body.feet = input.feet;
        body.velocity = input.velocity.map(|v| v.clamp(-FASTEST, FASTEST));
        body.on_ground = flags.vertical_collision;
        body.vertical_collision = flags.vertical_collision;
        body.horizontal_collision = flags.horizontal_collision;
        body.sneaking = controls.sneak;
        body.crouched = false;
        super::count_sneak(&mut body, controls.sneak);
        super::remember(&mut body, &controls, self.body.feet);
        carry_on(&mut body, input);
        if flags.start_swimming {
            body.swimming = true;
        }
        if flags.stop_gliding || elytra == Elytra::None {
            body.gliding = false;
        } else if flags.start_gliding && elytra == Elytra::Fit {
            body.gliding = true;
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
        self.late.clear();
        self.unheard = None;
        let mut changes = Changes {
            jumped: flags.start_jumping,
            ..Changes::default()
        };
        let before = self.body;
        body.elytra = elytra == Elytra::Fit;
        if !situation.flight && controls.jump && !before.jump_held {
            super::toggle_glide(&mut body, terrain, &mut changes);
        }
        let outcome = self.trusted(body, Trust::Flight, &changes);
        self.told(outcome, &before, false)
    }
}

/// The sprint and swim a client says it goes on with, for a copy that takes its
/// state: a sprint with its speed, which the simulation sets only when one starts.
fn carry_on(body: &mut Body, input: &Input) {
    let (controls, flags) = (input.controls, input.flags);
    body.sprinting = flags.sprinting;
    body.resume_sprint_inputs([controls.strafe, controls.forward]);
    body.follow_speed();
    if flags.stop_swimming {
        body.swimming = false;
    }
}

/// The keys of `controls` let go; it still looks, jumps and sneaks.
fn let_go(controls: &Controls) -> Controls {
    Controls {
        forward: 0.0,
        strafe: 0.0,
        ..*controls
    }
}

/// The keys of `controls` pressed so far that they push `part` as much.
fn only(controls: &Controls, part: f32) -> Controls {
    // Two keys at once push no more than one.
    let part = part / length([controls.forward, controls.strafe]).max(1.0);
    Controls {
        forward: controls.forward * part,
        strafe: controls.strafe * part,
        ..*controls
    }
}

/// `velocity` no faster sideways than `most`, in its own direction.
fn slower(velocity: [f32; 3], most: f32) -> [f32; 3] {
    let speed = length([velocity[0], velocity[2]]);
    if speed <= most {
        return velocity;
    }
    let share = most / speed;
    [velocity[0] * share, velocity[1], velocity[2] * share]
}

/// What the blocks around `body` that no BDS run confirmed can do to it, that
/// their simulation does not: falling water pulls down as much as a current
/// pushes (measured, 0.014 an input), flowing lava pushes along its flow
/// (measured, 0.0035), and powder snow carries a player in leather boots, who
/// climbs in it with the jump key as on a ladder (not measured).
fn unmeasured_blocks(
    body: &Body,
    input: &Input,
    terrain: &impl Terrain,
    gear: &MovementGear,
) -> Allowance {
    let mut allowance = Allowance::default();
    let around = body.aabb();
    let liquid = |kind| {
        !every_block(&around, 0, |pos| {
            terrain.confirmed(pos) || terrain.block(pos).liquid.is_none_or(|l| l.kind != kind)
        })
    };
    if liquid(LiquidKind::Water) || liquid(LiquidKind::Lava) {
        allowance.push = CURRENT;
        allowance.current = CURRENT;
        allowance.sink = CURRENT;
    }
    let [x, y, z] = body.feet;
    let snow = snow_at(terrain, [x, y - 0.5, z]) || snow_at(terrain, body.feet);
    if gear.leather_boots && snow {
        allowance.treads_snow = true;
        allowance.climb = Some(0.0);
        if input.controls.jump {
            allowance.climb = Some(CLIMB_SPEED);
            allowance.lift = Some((CLIMB_SPEED - GRAVITY) * VERTICAL_DRAG);
        }
    }
    allowance
}

/// Whether a move key is pressed.
fn keys(controls: &Controls) -> bool {
    controls.forward != 0.0 || controls.strafe != 0.0
}

/// The client's state as far as a way takes it, and how far from where it says
/// it is.
#[derive(Debug, Clone, Copy)]
struct Taken {
    body: Body,
    way: Way,
    left: f32,
}

/// What a client a copy stands for has heard of the last knockback.
#[derive(Debug, Clone, Copy)]
enum Heard {
    /// As the server's copy has it.
    All,
    /// Nothing yet: it is still to come.
    Not(Unheard),
    /// Now, later than the copy: this one of [`Motion::late`] and those before it.
    Now(usize),
}

/// One input simulated on the copy, or on one a client that has not heard of
/// something yet can still be.
#[derive(Debug, Clone, Copy)]
struct Way {
    before: Body,
    after: Body,
    changes: Changes,
    /// The keys the client pressed count as let go.
    coasts: bool,
    heard: Heard,
    /// While a knockback plays out, where the client can be. A shorter move is no
    /// slower one then.
    near: Option<Near>,
}

/// The places and velocities, x and z, that one input's keys can bring a body to:
/// from what it has without them (a slowdown the simulation does not know) to what
/// it has with them and what it is trusted for. Any of them is one an honest player
/// gets to with other keys or none.
#[derive(Debug, Clone, Copy)]
struct Near {
    feet: [[f32; 2]; 2],
    velocity: [[f32; 2]; 2],
}

impl Near {
    /// Between `still`, without the keys, and `way`, with them pressed.
    fn of(still: &Way, way: &Way, allowance: &Allowance) -> Self {
        let range = |a: f32, b: f32| [a.min(b) - allowance.current, a.max(b) + allowance.current];
        let feet = |axis: usize| range(still.after.feet[axis], way.after.feet[axis]);
        let velocity = |axis: usize| range(still.after.velocity[axis], way.after.velocity[axis]);
        Self {
            feet: [feet(0), feet(2)],
            velocity: [velocity(0), velocity(2)],
        }
    }
}

/// `v`, or the end of `low` to `high` it is past. A tiny difference more is the
/// wire's rounding, which buys no speed.
fn reach([low, high]: [f32; 2], v: f32) -> f32 {
    if (low - TINY..=high + TINY).contains(&v) {
        v
    } else {
        v.clamp(low, high)
    }
}

impl Way {
    fn of(before: Body, controls: Controls, input: &Input, terrain: &impl Terrain) -> Self {
        let mut after = before;
        let flags = input.flags;
        let reported = Reported {
            height: input.feet[1],
            rise: input.velocity[1],
            swimming: !flags.stop_swimming && (before.swimming || flags.start_swimming),
        };
        let changes = authority::follow(&mut after, &controls, &reported, terrain);
        Self {
            before,
            after,
            changes,
            coasts: false,
            heard: Heard::All,
            near: None,
        }
    }

    /// The way of a client from `before` that the keys of `input` push less than they do
    /// the copy, by an item in use for example: by the part that brings it nearest to
    /// where it says it is. `None` if that is none or more than all. A player may always
    /// press a stick less far, so there is nothing to gain by it.
    fn of_less(before: Body, input: &Input, terrain: &impl Terrain) -> Option<(f32, Self)> {
        let keys = input.controls;
        let still = Self::of(before, let_go(&keys), input, terrain).after.feet;
        let full = Self::of(before, keys, input, terrain).after.feet;
        let (push, gone) = (offset(still, full), offset(still, input.feet));
        let along = |by: [f32; 3]| by[0] * push[0] + by[2] * push[2];
        let part = along(gone) / along(push);
        (0.0..1.0).contains(&part).then(|| {
            let way = Self::of(before, only(&keys, part), input, terrain);
            (part, way)
        })
    }

    /// Whether this ends where `claim` is, but for the wire's rounding over some inputs.
    fn meets(&self, claim: [f32; 3]) -> bool {
        self.apart(claim) <= ROUNDING
    }

    /// How far `claim` is from where this ends.
    fn apart(&self, claim: [f32; 3]) -> f32 {
        distance(self.after.feet, claim)
    }

    /// The client's state after `input` as far as `allowance` takes it on top
    /// of this way: at the position it says, or the nearest it can have got to.
    /// `None` if there is no way there.
    fn take(&self, input: &Input, allowance: &Allowance, terrain: &impl Terrain) -> Option<Body> {
        let (before, after) = (&self.before, &self.after);
        let to = self.within(input.feet, allowance);
        let low = Pose::Low.height();
        // A crawling client fits where the copy's pose may not say so yet.
        let height = if authority::inside_blocks(terrain, to, after.pose().height()) {
            low
        } else {
            after.pose().height()
        };
        if authority::inside_blocks(terrain, to, height)
            || !fits_through(terrain, before.feet, to, height)
        {
            return None;
        }
        let mut body = *after;
        body.feet = to;
        body.on_ground = (after.on_ground && to[1] <= after.feet[1] + TINY)
            || (input.flags.vertical_collision
                && stands(terrain, to, height, allowance.treads_snow));
        body.vertical_collision = after.vertical_collision || body.on_ground;
        // What a body keeps of the move the client made, by the simulation's own
        // drags, slowdowns and gravity. Not a glider: it trades height for
        // speed, so it keeps the copy's.
        let glides = before.gliding || after.gliding;
        let kept = if glides {
            after.velocity
        } else {
            let mut kept = *before;
            // A current pushes before the move: it is in it already.
            kept.velocity = [0.0; 3];
            if after.in_water {
                super::push_by_current(&mut kept, terrain);
            }
            let gone = slower(offset(before.feet, to), self.far(allowance));
            kept.velocity = offset(kept.velocity, gone);
            let still = Controls {
                sneak: input.controls.sneak,
                ..Controls::default()
            };
            super::step(&mut kept, &still, terrain);
            kept.velocity
        };
        let fast = |velocity: [f32; 3]| length([velocity[0], velocity[2]]);
        let velocity = input.velocity;
        body.velocity = slower(velocity, fast(after.velocity).max(fast(kept)));
        if let Some(Near { velocity, .. }) = self.near {
            for (axis, range) in [0, 2].into_iter().zip(velocity) {
                body.velocity[axis] = body.velocity[axis].clamp(range[0], range[1]);
            }
        }
        if body.on_ground && after.in_water {
            // With depth strider the floor pushes and drags more than the water. A
            // client that says it is a hair higher every input has left it for the
            // simulation, and must not keep its push without its drag.
            let on_floor = Body {
                on_ground: true,
                ..*after
            };
            let most = horizontal(before.feet, to) * super::water_drag(&on_floor);
            body.velocity = slower(body.velocity, most);
        }
        // Up no faster than the copy, or than what lifts the client; down no
        // faster than a fall that started with this input.
        let mut up = after.velocity[1].max(kept[1]);
        let down = if glides {
            after.velocity[1]
        } else {
            (before.velocity[1] - GRAVITY) * VERTICAL_DRAG
        };
        if let Some(lift) = allowance.lift {
            up = up.max(lift);
        }
        let mut down = down.min(kept[1]);
        if body.on_ground {
            // It has landed: the fall it reports does not go on.
            up = up.max(RESTING);
            down = down.max(RESTING);
        }
        let down = down.min(after.velocity[1]) - allowance.sink;
        body.velocity[1] = velocity[1].clamp(down.min(up), up);
        carry_on(&mut body, input);
        if input.flags.start_swimming && after.in_water {
            body.swimming = true;
        }
        Some(body)
    }

    /// The nearest place to `claim` that this way and `allowance` reach.
    fn within(&self, claim: [f32; 3], allowance: &Allowance) -> [f32; 3] {
        let (start, after) = (self.before.feet, self.after.feet);
        // Up and down: level with the copy, also where a slower client is not
        // up the step yet.
        let stepped = self.after.on_ground && after[1] > start[1];
        let lowest = if stepped { start[1] } else { after[1] } - allowance.sink;
        let highest = allowance
            .climb
            .map_or(after[1], |climb| after[1].max(start[1] + climb));
        let height = reach([lowest, highest], claim[1]);
        let far = self.far(allowance) + allowance.spare;
        // The nearest place to `to` no farther than `most` sideways from `from`.
        let towards = |from: [f32; 3], to: [f32; 3], most: f32| {
            let by = horizontal(to, from);
            if by <= most + TINY {
                // To the bit: a block's edge can be between it and the next.
                return to;
            }
            let share = most / by;
            [
                from[0] + (to[0] - from[0]) * share,
                to[1],
                from[2] + (to[2] - from[2]) * share,
            ]
        };
        let to = towards(start, [claim[0], height, claim[2]], far);
        let Some(Near { feet: [x, z], .. }) = self.near else {
            return to;
        };
        [reach(x, to[0]), to[1], reach(z, to[2])]
    }

    /// How far sideways this way and `allowance` reach in one input: the copy's
    /// own move and what is allowed on top.
    fn far(&self, allowance: &Allowance) -> f32 {
        horizontal(self.after.feet, self.before.feet) + allowance.push
    }
}
