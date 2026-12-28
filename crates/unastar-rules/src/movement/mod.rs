//! Player movement as Bedrock simulates it, shared by the server's movement
//! authority (`unastar`) and the scripted sweep client (`bds-sweep`) that
//! measures it on BDS 1.26.51, so both run the same `f32` arithmetic.
//!
//! BDS replays every `PlayerAuthInput` (move vector, rotation, input flags)
//! through this simulation and keeps its own copy of the player
//! ([`authority`] decides when that copy takes the client's position, is
//! pulled towards it, or corrects it). A client that reports what this
//! module computes is never corrected; `tools/bds-sweep/README.md` lists the
//! movements checked that way.
//!
//! One tick on land: friction and acceleration from the block under the feet
//! (`0.91 × friction` on the ground, where the input accelerates by the
//! speed times `(0.546 / f)³`, rounded after each factor; 0.02 in the air,
//! 0.026 sprinting), the
//! move vector × 0.98 turned by the yaw, the jump (0.42 up, 0.2 forward when
//! sprinting, then a 10-tick delay while the key stays down), the sneak's
//! edge avoidance, collisions on y, then x, then z with a 0.5625 step, the
//! landing (slime and beds bounce), and gravity `vy = (vy - 0.08) × 0.98`
//! with the friction on x and z. Water and elytra gliding have their own
//! branches.
//!
//! Positions are the feet; the wire position is the feet plus
//! [`Pose::network_offset`].

pub mod authority;
pub mod impulse;
pub mod pace;
pub mod server;
#[cfg(test)]
mod tests;

use crate::math::{cos, sin, table_cos, table_sin};

/// Gravity per tick.
pub const GRAVITY: f32 = 0.08;
/// Gravity per tick under slow falling.
pub const SLOW_FALLING_GRAVITY: f32 = 0.01;
/// Vertical drag after gravity.
const VERTICAL_DRAG: f32 = 0.98;
/// What being wholly frozen takes off the walking speed (BDS 1.26.51,
/// `powder_snow_10`: 0.05 times the freezing strength).
pub const FREEZE_SLOWDOWN: f32 = 0.05;
/// Horizontal friction in the air (times the block's friction on ground).
const AIR_FRICTION: f32 = 0.91;
/// Friction of ordinary ground (0.6) in the air's 0.91: the reference of the
/// ground acceleration.
const BASE_GROUND_FRICTION: f32 = AIR_FRICTION * 0.6;
/// Input acceleration in the air.
const AIR_SPEED: f32 = 0.02;
/// Input acceleration in the air while sprinting: 0.025999999, one `f32` ULP
/// under 0.026 (BDS 1.26.51, `random_a123`: a strafing sprint jump's
/// velocity after two air ticks is 2 ULP lower with 0.026, and it matches
/// only this way; the sprint's 0.13 on the ground is exact).
const AIR_SPEED_SPRINTING: f32 = 0.025_999_999;
/// Jump velocity, and per jump boost level.
const JUMP_VELOCITY: f32 = 0.42;
const JUMP_BOOST_STEP: f32 = 0.1;
/// Climbing speed on ladders and vines, and their slowest fall.
const CLIMB_SPEED: f32 = 0.2;
/// The slowest fall onto slime or a bed that bounces (just over a standing
/// player's 0.0784; BDS 1.26.51, `bedfit_6_3`: a bed landing at 0.0409 rests
/// with the full gravity after it).
const MIN_BOUNCE: f32 = 0.080_000_12;
/// The share of a fall's speed a bed returns ([`Bounce`]).
const BED_BOUNCE: f32 = 0.75;
/// Scaffolding: climbed and descended at this speed a tick.
const SCAFFOLDING_SPEED: f32 = 0.15;
/// The fastest slide down a honey block's side.
const HONEY_SLIDE: f32 = 0.12;
/// The horizontal velocity beside a honey block is scaled by this.
const HONEY_BESIDE: f32 = 0.4;
/// A fall longer than this lands on powder snow instead of sinking in.
const POWDER_SNOW_LANDING: f32 = 2.5;
/// Soul sand's friction is scaled by this for the acceleration only.
const SOUL_SAND_ACCELERATION: f32 = 1.225;
/// Levitation's pull per level each tick: a fifth of its 0.05 speed.
const LEVITATION_LIFT: f32 = 0.01;
/// A jump from honey is this much of a jump.
const HONEY_JUMP: f32 = 0.6;
/// Forward push of a sprinting jump.
const SPRINT_JUMP: f32 = 0.2;
/// Ticks before a held jump key jumps again.
pub const JUMP_DELAY: u8 = 10;
/// Highest step the player walks up.
pub const STEP_HEIGHT: f32 = 0.5625;
/// The move vector is scaled by this before it accelerates the player.
const IMPULSE_SCALE: f32 = 0.98;
/// The move vector's factor while sneaking.
const SNEAK_IMPULSE: f32 = 0.3;
/// Default `minecraft:movement`, and its sprinting value (×1.3).
pub const WALK_SPEED: f32 = 0.1;
pub const SPRINT_MULTIPLIER: f32 = 1.3;
/// The forward part a sprint needs to start and to last, of the move vector
/// brought to length 1 when it is longer ([`sprints`]): a diagonal's (BDS
/// 1.26.51, `share_keep_*`, `share_start_*`: one `f32` step less ends it).
const SPRINT_FORWARD: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// The largest turn a wall may give a sprinter's move, in radians.
const SPRINT_WALL_ANGLE: f32 = std::f32::consts::FRAC_PI_4;
/// Inputs, the first press included, in which a second forward press starts
/// a sprint (BDS 1.26.51, `dt_gap_*`: 5 idle inputs between the presses
/// sprint, 6 do not).
const SPRINT_TAP: u8 = 7;
/// The push of a water's and a lava's current a tick ([`push_by_current`]). The lava's is
/// measured in the overworld alone.
const CURRENT: f32 = 0.014;
const LAVA_CURRENT: f32 = 0.0035;
/// Bubble columns' pushes and their limits ([`bubble_columns`]).
const BUBBLE_UP: f32 = 0.06;
const BUBBLE_UP_MAX: f32 = 0.7;
const BUBBLE_UP_TOP: f32 = 0.1;
const BUBBLE_UP_TOP_MAX: f32 = 1.8;
const BUBBLE_DOWN: f32 = 0.03;
const BUBBLE_DOWN_MAX: f32 = 0.3;
const BUBBLE_DOWN_TOP_MAX: f32 = 0.9;
/// A body standing up into blocks less deep than this on x or z is pushed
/// out of them ([`room_to_stand`]).
const STAND_PUSH: f32 = 0.01;
/// Penetrations this small count as touching (BDS 1.26.51, `random_248`: a
/// box 3e-7 into a slab's side is stopped by it; 1e-7 lets it through).
const EPSILON: f32 = 1.0e-6;
/// How far into a block a position a client reports may be and still count as
/// beside it, at least ([`slack`]).
const SLACK: f32 = 1.0e-5;
/// Water: input acceleration, drag, sink rate, jump push.
const WATER_SPEED: f32 = 0.02;
/// The squared distance of a move that counts as one (`MOVING` goes by it too).
const MOVED_SQ: f32 = 0.001;
/// What soul speed adds to the walking speed, and more each level.
const SOUL_SPEED: f32 = 0.03;
const SOUL_SPEED_LEVEL: f32 = 0.0105;
/// What each level of swift sneak adds to [`SNEAK_IMPULSE`], and the inputs of a
/// sneak that go without.
const SWIFT_SNEAK_LEVEL: f32 = 0.15;
const SWIFT_SNEAK_DELAY: u8 = 2;
/// The level of depth strider with which a body in water moves as on land.
const DEPTH_STRIDER_MAX: u8 = 3;
const WATER_DRAG: f32 = 0.8;
const WATER_DRAG_SPRINTING: f32 = 0.9;
const WATER_SINK: f32 = 0.005;
/// The jump key's lift in water and lava.
const LIQUID_JUMP: f32 = 0.04;
/// How far over the feet a swimmer's water must reach to keep steering:
/// the whole block there holds water ([`Surroundings::deep`]).
const SWIM_DEEP: f32 = 0.4;
/// How far over the feet the water must reach for a swim to start again that ended at
/// the surface, if the swimmer looked up: BDS starts it 1.9104 deep and not 1.8875
/// (`surface_breach_*`).
const SUNK: f32 = 1.9;
/// A look counts as level up to this sine, 11.5 degrees, up or down. Measured at the
/// surface: level and 10 up are, 20 up and 30 down are not.
const LEVEL: f32 = 0.2;
/// Lava: input acceleration and drag.
const LAVA_SPEED: f32 = 0.02;
const LAVA_DRAG: f32 = 0.5;
/// Player box width and its height standing, sneaking and low (swimming,
/// gliding, crawling).
pub const WIDTH: f32 = 0.6;
/// The wire position's height above the feet, in every pose (BDS's
/// teleport `MovePlayer` puts the eyes 1.62001 above the feet, and its
/// corrections of a sneaking player do the same).
pub const NETWORK_OFFSET: f32 = 1.620_01;
/// The eyes' height above the feet, standing.
pub const EYE_HEIGHT: f32 = 1.62;

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    /// The box of a body `width` wide and `height` tall standing at `feet`.
    pub fn from_feet(feet: [f32; 3], width: f32, height: f32) -> Self {
        let half = width / 2.0;
        Self {
            min: [feet[0] - half, feet[1], feet[2] - half],
            max: [feet[0] + half, feet[1] + height, feet[2] + half],
        }
    }

    pub fn offset(&self, d: [f32; 3]) -> Self {
        Self {
            min: [self.min[0] + d[0], self.min[1] + d[1], self.min[2] + d[2]],
            max: [self.max[0] + d[0], self.max[1] + d[1], self.max[2] + d[2]],
        }
    }

    /// The box stretched towards `d` (the space a move of `d` sweeps).
    pub fn expand(&self, d: [f32; 3]) -> Self {
        let mut out = *self;
        for (axis, d) in d.into_iter().enumerate() {
            if d < 0.0 {
                out.min[axis] += d;
            } else {
                out.max[axis] += d;
            }
        }
        out
    }

    /// The box grown by `d` on every side (shrunk for negative `d`).
    pub fn inflate(&self, d: [f32; 3]) -> Self {
        Self {
            min: [self.min[0] - d[0], self.min[1] - d[1], self.min[2] - d[2]],
            max: [self.max[0] + d[0], self.max[1] + d[1], self.max[2] + d[2]],
        }
    }

    pub fn intersects(&self, other: &Aabb) -> bool {
        (0..3).all(|axis| self.min[axis] < other.max[axis] && self.max[axis] > other.min[axis])
    }

    /// The box with its top `height` over its bottom.
    fn with_height(mut self, height: f32) -> Self {
        self.max[1] = self.min[1] + height;
        self
    }

    /// Whether the box is in `block` by more than collisions bridge
    /// ([`EPSILON`]) on every axis, so that they ignore it: worked out from the
    /// same differences as [`Aabb::clip`]. Shrinking the box instead rounds
    /// away an overlap of one `f32` step from 16 up.
    fn is_in(&self, block: &Aabb) -> bool {
        (0..3).all(|axis| {
            self.max[axis] - block.min[axis] > EPSILON && block.max[axis] - self.min[axis] > EPSILON
        })
    }

    /// The blocks the box covers, inclusive.
    pub fn block_range(&self) -> ([i32; 3], [i32; 3]) {
        (
            self.min.map(|v| v.floor() as i32),
            self.max.map(|v| v.floor() as i32),
        )
    }

    /// The blocks the box overlaps, inclusive: not those it only touches.
    pub fn inner_block_range(&self) -> ([i32; 3], [i32; 3]) {
        (
            self.min.map(|v| v.floor() as i32),
            self.max.map(|v| v.ceil() as i32 - 1),
        )
    }

    /// The feet of the body this box is.
    pub fn feet(&self) -> [f32; 3] {
        [
            (self.min[0] + self.max[0]) * 0.5,
            self.min[1],
            (self.min[2] + self.max[2]) * 0.5,
        ]
    }

    /// `velocity` on `axis` clipped so this box does not move into `block`.
    fn clip(&self, block: &Aabb, axis: usize, velocity: f32) -> f32 {
        if velocity == 0.0 {
            // Keeps the sign: BDS carries a stopped backward slide as -0.
            return velocity;
        }
        for other in 0..3 {
            if other == axis {
                continue;
            }
            let below = self.max[other] - block.min[other];
            let above = block.max[other] - self.min[other];
            if below <= EPSILON || above <= EPSILON {
                return velocity;
            }
        }
        // A gap within the rounding is none, and is not closed either (`random_388`).
        if velocity > 0.0 {
            let gap = block.min[axis] - self.max[axis];
            if gap >= -EPSILON && gap < velocity {
                return if gap <= EPSILON { 0.0 } else { gap };
            }
        } else {
            let gap = block.max[axis] - self.min[axis];
            if gap <= EPSILON && gap > velocity {
                return if gap >= -EPSILON { 0.0 } else { gap };
            }
        }
        velocity
    }
}

/// The body's shape, which sets its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    Standing,
    Sneaking,
    /// Swimming, gliding and crawling: 0.6 tall.
    Low,
}

impl Pose {
    pub const fn height(self) -> f32 {
        match self {
            Pose::Standing => 1.8,
            Pose::Sneaking => 1.49,
            Pose::Low => 0.6,
        }
    }

    /// The wire position is the feet plus this, in every pose.
    pub fn network_offset(self) -> f32 {
        NETWORK_OFFSET
    }
}

/// What the player's keys and mouse do this tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Controls {
    /// Forward (W positive) and strafe (A positive), each in -1..=1.
    pub forward: f32,
    pub strafe: f32,
    /// Degrees.
    pub yaw: f32,
    pub pitch: f32,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
}

impl Controls {
    /// `[strafe, forward]` of an input as BDS reads it: the `analog` vector the client
    /// sends, or, where that is zero, the direction keys it says are down (up, down, left,
    /// right), at full length. The plain move vector counts for nothing (BDS 1.26.51,
    /// `vector_*`, `key_*` and `share_*` of `corpus-measure.json`, in mouse input mode).
    pub fn vector(analog: [f32; 2], [up, down, left, right]: [bool; 4]) -> [f32; 2] {
        let axis = |plus: bool, minus: bool| f32::from(i8::from(plus) - i8::from(minus));
        if analog == [0.0; 2] {
            [axis(left, right), axis(up, down)]
        } else {
            analog
        }
    }

    /// The same keys with the angles a server goes by ([`pitch_in_range`],
    /// [`yaw_in_range`]): a client can send any number.
    pub fn in_range(self) -> Self {
        Self {
            yaw: yaw_in_range(self.yaw),
            pitch: pitch_in_range(self.pitch),
            ..self
        }
    }
}

/// `degrees` wrapped into -180..180.
fn wrapped(degrees: f32) -> f32 {
    let degrees = degrees % 360.0;
    if degrees >= 180.0 {
        degrees - 360.0
    } else if degrees < -180.0 {
        degrees + 360.0
    } else {
        degrees
    }
}

/// The pitch a server goes by: `pitch`, or for one no head can have, the one from
/// -90 to 90 with the same sine (60 for 120, 40 for -320).
///
/// BDS 1.26.51 neither refuses nor clamps one: a swimmer steers by its sine
/// (`pitch_120_swim`, `pitch_m320_swim`), so this corrects none. A glide it takes as
/// sent (`pitch_m320_glide`): at -320 that dives by the sine and climbs by the sign,
/// and gains 20 blocks a tick out of nothing. That is not copied.
pub fn pitch_in_range(pitch: f32) -> f32 {
    let pitch = wrapped(pitch);
    if pitch > 90.0 {
        180.0 - pitch
    } else if pitch < -90.0 {
        -180.0 - pitch
    } else {
        pitch
    }
}

/// The yaw a server goes by, a body's or a head's: as sent up to a whole turn
/// either way, wrapped past that.
///
/// BDS 1.26.51 walks by the yaw as sent (`sprint_turn_jump`, up to 200) and passes a
/// head's on as sent (-210 to 360); larger ones are not measured. An `f32` has no
/// digits left for the direction in a large one.
pub fn yaw_in_range(yaw: f32) -> f32 {
    if yaw.abs() <= 360.0 {
        yaw
    } else {
        wrapped(yaw)
    }
}

/// A liquid's material, resolved once from the block data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiquidKind {
    Water,
    Lava,
}

/// The liquid in a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LiquidState {
    pub kind: LiquidKind,
    /// Native `liquid_depth`: 0 for a source, 1..=7 flowing, 8..=15 falling.
    pub depth: u8,
}

/// What a block is to a moving player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    /// Native block friction (0.6 for ordinary blocks).
    pub friction: f32,
    pub kind: BlockKind,
    /// The liquid in the block: its own, or the water of a waterlogged
    /// block (the second layer).
    pub liquid: Option<LiquidState>,
    /// It stops a body, so also a current, though what is there may have no collision box
    /// (a sign, an open fence gate).
    pub dams: bool,
}

impl Block {
    /// Air, and what an unloaded block reads as.
    pub const AIR: Block = Block {
        friction: 0.6,
        kind: BlockKind::Air,
        liquid: None,
        dams: false,
    };

    /// Water in the block: still, flowing or a waterlogged block's.
    pub fn water(&self) -> bool {
        self.liquid.is_some_and(|l| l.kind == LiquidKind::Water)
    }

    pub fn lava(&self) -> bool {
        self.liquid.is_some_and(|l| l.kind == LiquidKind::Lava)
    }

    /// Whether BDS runs confirmed how this block moves a player, bit for bit
    /// (the movement differential, `tools/movement-diff`). They did for every liquid.
    pub fn confirmed(&self) -> bool {
        self.kind.confirmed()
    }
}

/// The movement families of blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Plain,
    Slime,
    Bed,
    Air,
    /// A cobweb: scales the move while the body is in it.
    Cobweb,
    /// Powder snow: scales the move while the feet are in it.
    PowderSnow,
    /// Ladders and vines: climbed at 0.2 a tick.
    Climbable,
    /// Soul sand: accelerates as if its friction were 1.225 times higher.
    SoulSand,
    /// Honey: slows like slime underfoot, and jumps lower.
    Honey,
    /// Soul soil: moved as a plain block, but soul speed acts on it (as on
    /// soul sand); soul speed is not simulated.
    SoulSoil,
    /// Scaffolding: climbed with the jump key, descended sneaking.
    Scaffolding,
    /// A sweet berry bush: slows the body in it.
    SweetBerryBush,
    /// A bubble column: lifts (soul sand under it) or drags down (magma).
    BubbleColumn {
        down: bool,
    },
    /// A door: shut on a player it does nothing, and it does not crawl under one.
    Door,
    /// A trapdoor or a fence gate: shut on a player it does not push it out.
    Gate,
    /// The head of a piston that is out, which points this way: it has no box of its own
    /// in the block data, and stops and carries a body all the same ([`head_boxes`]).
    PistonHead {
        towards: [i8; 3],
    },
}

impl BlockKind {
    /// The family of the block named `identifier` (any of its states).
    pub fn of(identifier: &str) -> Self {
        match identifier {
            "minecraft:slime" => Self::Slime,
            "minecraft:bed" => Self::Bed,
            "minecraft:air" => Self::Air,
            "minecraft:web" => Self::Cobweb,
            "minecraft:powder_snow" => Self::PowderSnow,
            "minecraft:ladder"
            | "minecraft:vine"
            | "minecraft:twisting_vines"
            | "minecraft:weeping_vines"
            | "minecraft:cave_vines"
            | "minecraft:cave_vines_body_with_berries"
            | "minecraft:cave_vines_head_with_berries" => Self::Climbable,
            "minecraft:scaffolding" => Self::Scaffolding,
            "minecraft:sweet_berry_bush" => Self::SweetBerryBush,
            // Its direction is the state's `drag_down` (`unastar_data::motion`).
            "minecraft:bubble_column" => Self::BubbleColumn { down: false },
            "minecraft:soul_sand" => Self::SoulSand,
            "minecraft:honey_block" => Self::Honey,
            "minecraft:soul_soil" => Self::SoulSoil,
            // The names end alike: `minecraft:trapdoor` is the oak one.
            name if name.ends_with("trapdoor") || name.ends_with("fence_gate") => Self::Gate,
            // Its way is the state's `facing_direction` (`unastar_data::motion`).
            name if name.ends_with("piston_arm_collision") => Self::PistonHead { towards: [0; 3] },
            name if name.ends_with("_door") => Self::Door,
            _ => Self::Plain,
        }
    }

    /// The share of a fall's speed the family returns.
    fn bounce(self) -> Option<f32> {
        match self {
            Self::Slime => Some(1.0),
            Self::Bed => Some(BED_BOUNCE),
            _ => None,
        }
    }

    /// Whether BDS runs confirmed how this family moves a player, bit for
    /// bit (the movement differential's scenarios, `tools/movement-diff`):
    /// powder snow is simulated but not yet BDS's. The slower walk of a frozen
    /// player is the speed BDS sends it; no recording has a player walk while it
    /// is frozen.
    pub fn confirmed(self) -> bool {
        self != Self::PowderSnow
    }
}

/// What movement needs from the world.
pub trait Terrain {
    /// Append the collision boxes (world coordinates) of the blocks that can
    /// touch `area` to `out`. Blocks that are not loaded add nothing;
    /// callers check [`Terrain::loaded`] first.
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>);
    /// Every block of `area` is loaded.
    fn loaded(&self, area: &Aabb) -> bool;
    /// What the block at `pos` is to movement ([`Block::AIR`] when not
    /// loaded).
    fn block(&self, pos: [i32; 3]) -> Block;
    /// Whether BDS runs confirmed how everything in the block at `pos` moves a
    /// player ([`Block::confirmed`]).
    fn confirmed(&self, pos: [i32; 3]) -> bool {
        self.block(pos).confirmed()
    }
    /// Append the actors a body stands on or runs into that can touch `area` to `out`.
    /// They are no blocks: none pushes a body out of itself, and none has it crawl.
    fn actors(&self, _area: &Aabb, _out: &mut Vec<Solid>) {}
}

/// An actor that is solid to others (`minecraft:is_collidable`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solid {
    pub aabb: Aabb,
    /// Only its top is: a happy ghast carries a player and does not stop one that walks
    /// into its side (BDS 1.26.51, `on_happy_ghast` and `into_happy_ghast` of
    /// `corpus-moved.json`), while a boat and a shulker do.
    pub top_only: bool,
}

/// A terrain with the actors `solids` in it.
#[derive(Debug, Clone, Copy)]
pub struct Among<'a, T> {
    pub terrain: &'a T,
    pub solids: &'a [Solid],
}

impl<T: Terrain> Terrain for Among<'_, T> {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.terrain.collisions(area, out);
    }

    fn loaded(&self, area: &Aabb) -> bool {
        self.terrain.loaded(area)
    }

    fn block(&self, pos: [i32; 3]) -> Block {
        self.terrain.block(pos)
    }

    fn confirmed(&self, pos: [i32; 3]) -> bool {
        self.terrain.confirmed(pos)
    }

    fn actors(&self, area: &Aabb, out: &mut Vec<Solid>) {
        self.terrain.actors(area, out);
        out.extend(
            self.solids
                .iter()
                .filter(|solid| solid.aabb.intersects(area)),
        );
    }
}

/// The plate of a piston's head in the block at `pos` and the rod behind it: what a head
/// is to everything that moves. That a player stands on the plate, at the block's edge, is measured (BDS 1.26.51,
/// `up_head_plain` of `corpus-moved.json`); how thick both are is the block's look.
pub fn head_boxes(pos: [i32; 3], towards: [i8; 3]) -> [Aabb; 2] {
    let origin = pos.map(|v| v as f32);
    let part = |from: f32, to: f32, wide: [f32; 2]| {
        let along = |axis: usize| match towards[axis] {
            0 => wide,
            1.. => [from, to],
            _ => [1.0 - to, 1.0 - from],
        };
        Aabb {
            min: [0, 1, 2].map(|axis| origin[axis] + along(axis)[0]),
            max: [0, 1, 2].map(|axis| origin[axis] + along(axis)[1]),
        }
    };
    [part(0.75, 1.0, [0.0, 1.0]), part(0.0, 0.75, [0.375, 0.625])]
}

/// What a body with its feet at `y` stands on and runs into in `area`: blocks, the heads
/// of pistons and actors.
fn obstacles(terrain: &impl Terrain, y: f32, area: &Aabb) -> Vec<Aabb> {
    let mut boxes = collisions(terrain, area);
    boxes.extend(beside_blocks(terrain, y, area));
    boxes
}

/// What is solid in `area` to a body with its feet at `y` beside the blocks' own shapes:
/// the heads of pistons and actors.
pub fn beside_blocks(terrain: &impl Terrain, y: f32, area: &Aabb) -> Vec<Aabb> {
    let mut boxes = Vec::new();
    let (min, max) = area.block_range();
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                if let BlockKind::PistonHead { towards } = terrain.block([x, y, z]).kind {
                    let heads = head_boxes([x, y, z], towards);
                    boxes.extend(heads.into_iter().filter(|head| head.intersects(area)));
                }
            }
        }
    }
    let mut solids = Vec::new();
    terrain.actors(area, &mut solids);
    boxes.extend(
        solids
            .iter()
            .filter(|solid| !solid.top_only || y >= solid.aabb.max[1] - slack(y))
            .map(|solid| solid.aabb),
    );
    boxes
}

/// The collision boxes that can touch `area`.
fn collisions(terrain: &impl Terrain, area: &Aabb) -> Vec<Aabb> {
    let mut out = Vec::new();
    terrain.collisions(area, &mut out);
    out
}

/// Whether any block `area` touches passes `test`.
fn any_block(terrain: &impl Terrain, area: &Aabb, test: impl Fn(&Block) -> bool) -> bool {
    blocks_in(terrain, area.block_range(), test)
}

/// Whether any block `area` overlaps (not only touches) passes `test`.
fn any_block_inside(terrain: &impl Terrain, area: &Aabb, test: impl Fn(&Block) -> bool) -> bool {
    blocks_in(terrain, area.inner_block_range(), test)
}

fn blocks_in(
    terrain: &impl Terrain,
    (min, max): ([i32; 3], [i32; 3]),
    test: impl Fn(&Block) -> bool,
) -> bool {
    (min[0]..=max[0]).any(|x| {
        (min[1]..=max[1]).any(|y| (min[2]..=max[2]).any(|z| test(&terrain.block([x, y, z]))))
    })
}

/// Water in any block `area` touches.
fn water(terrain: &impl Terrain, area: &Aabb) -> bool {
    any_block(terrain, area, Block::water)
}

/// Whether a body's box is in powder snow, which slows and chills it from the input
/// after it got there (BDS 1.26.51, `wv_powder_snow_0`, `powder_snow_walk_into`).
pub fn in_powder_snow(terrain: &impl Terrain, body: &Aabb) -> bool {
    any_block_inside(terrain, body, |b| b.kind == BlockKind::PowderSnow)
}

/// How a block the body is in scales its move, if it does: powder snow, a cobweb or
/// a sweet berry bush anywhere in the box.
fn stuck(terrain: &impl Terrain, body: &Aabb, weaving: bool) -> Option<[f32; 3]> {
    if in_powder_snow(terrain, body) {
        return Some([0.9, 1.5, 0.9]);
    }
    // A block the box only touches does not hold it (BDS 1.26.51,
    // `random_297`: a box ending exactly on a web's side moves freely).
    if any_block_inside(terrain, body, |b| b.kind == BlockKind::Cobweb) {
        return Some(if weaving {
            [0.5, 0.25, 0.5]
        } else {
            [0.25, 0.05, 0.25]
        });
    }
    // BDS 1.26.51, `sweet_berry_jump`: a jump of 0.315 (0.42 x 0.75), then a
    // fall of 0.0588 a tick (0.0784 x 0.75); walking in, 0.0784 a tick.
    any_block_inside(terrain, body, |b| b.kind == BlockKind::SweetBerryBush)
        .then_some([0.8, 0.75, 0.8])
}

/// The levels of the worn enchantments that change how a body moves, 0 without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Enchantments {
    pub depth_strider: u8,
    pub soul_speed: u8,
    pub swift_sneak: u8,
}

/// How deep in a block a body is set beside it at once: twice what [`slack`] allows.
const BARELY: f32 = 2.0 * authority::TINY;

/// How fast a block that something set into a body pushes it out (BDS 1.26.51).
const PUSHED_OUT: f32 = 0.1;

/// The block a collision box belongs to.
fn cell(block: &Aabb) -> [i32; 3] {
    block.min.map(|v| v.floor() as i32)
}

/// The simulated player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub feet: [f32; 3],
    pub velocity: [f32; 3],
    pub on_ground: bool,
    pub jump_delay: u8,
    pub sprinting: bool,
    pub sneaking: bool,
    /// The sneak key is let go but there is no room to stand: the body keeps
    /// the sneaking box and the sneak's slow move ([`update_state`]).
    pub crouched: bool,
    /// The body's box does not fit where it is, but a low one does: it is
    /// simulated as low as a swimmer ([`Body::fit`]).
    pub crawling: bool,
    /// The move vector is slowed as a sneak's this tick: sneaking, or let
    /// go of the sneak in this input ([`update_state`]).
    pub sneak_slowed: bool,
    /// The last input's move vector could start a sprint: forward
    /// enough ([`sprints`]) and not slowed by a sneak (a wall does not count).
    pub sprint_ready: bool,
    /// Inputs left in which the move vector becoming ready again starts a
    /// sprint without the sprint key (a double tap of forward).
    pub sprint_tap: u8,
    pub swimming: bool,
    pub gliding: bool,
    /// The inputs since the one that opened its elytra, while it glides.
    pub glided: u8,
    /// It wears an elytra it can open ([`toggle_glide`]).
    pub elytra: bool,
    pub in_water: bool,
    /// In lava (and not in water), as last checked.
    pub in_lava: bool,
    /// `minecraft:movement` as last set (0.1, 0.13 sprinting).
    pub movement_speed: f32,
    /// The speed and slowness effects' levels (1-based, 0 for none).
    pub speed: u8,
    pub slowness: u8,
    /// How far powder snow has frozen the body, from 0 to 1.
    pub cold: f32,
    pub enchantments: Enchantments,
    /// The level of soul speed that quickens the body: that of its boots when it
    /// last moved and stood on soul sand or soul soil, 0 since it moved on other
    /// ground. It stays in the air, and while the body rests.
    pub soul: u8,
    /// The last input ended in a block, whose push it has already ([`Body::push_out`]).
    pub squeezed: bool,
    /// The last input moved the body over soul ground in soul speed boots, which
    /// takes that level anew.
    pub soul_renewed: bool,
    /// The yaw of the last input, wrapped ([`look_yaw`]).
    pub yaw: f32,
    /// The last input moved it by more than `MOVING` takes.
    pub moved: bool,
    /// The last input held the jump key.
    pub jump_held: bool,
    /// The level of swift sneak it sneaks with ([`remember`]).
    pub swift_sneak: u8,
    /// The inputs in a row slowed as a sneak's, as far as they matter
    /// ([`sneak_impulse`]).
    pub sneaked: u8,
    /// The weaving effect.
    pub weaving: bool,
    pub jump_boost: u8,
    pub slow_falling: bool,
    /// The levitation effect's level (1-based, 0 for none).
    pub levitation: u8,
    /// How far the body has fallen since it last stood or swam.
    pub fall_distance: f32,
    /// The last tick's move collided horizontally / vertically.
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
    /// The last move hit a wall that ends a sprint ([`wall_stops_sprint`]).
    pub sprint_blocked: bool,
    /// The body swam up to the surface and may still swim or sprint there
    /// ([`surfaced`]).
    pub surfaced: bool,
    /// The sine of its look, up positive, in the last input but one and the last: a
    /// swimmer at the surface goes by what it was two inputs earlier.
    pub looks: [f32; 2],
    /// The box the last move left, with the feet and pose it was left at.
    /// Moves translate the box and the feet are its centre, so a box rebuilt
    /// from the rounded feet differs by an ULP; BDS keeps the box.
    swept: Option<(Aabb, [f32; 3], Pose)>,
    /// It was not low when it last settled ([`Body::fit`]).
    stood: bool,
}

impl Body {
    pub fn at(feet: [f32; 3]) -> Self {
        Self {
            feet,
            velocity: [0.0; 3],
            on_ground: false,
            jump_delay: 0,
            sprinting: false,
            sneaking: false,
            crouched: false,
            crawling: false,
            squeezed: false,
            sneak_slowed: false,
            sprint_ready: false,
            sprint_tap: 0,
            swimming: false,
            gliding: false,
            glided: 0,
            elytra: false,
            in_water: false,
            in_lava: false,
            movement_speed: WALK_SPEED,
            speed: 0,
            slowness: 0,
            cold: 0.0,
            enchantments: Enchantments::default(),
            soul: 0,
            soul_renewed: false,
            yaw: 0.0,
            moved: false,
            jump_held: false,
            swift_sneak: 0,
            sneaked: 0,
            weaving: false,
            jump_boost: 0,
            slow_falling: false,
            levitation: 0,
            fall_distance: 0.0,
            horizontal_collision: false,
            vertical_collision: false,
            sprint_blocked: false,
            surfaced: false,
            looks: [0.0; 2],
            swept: None,
            stood: false,
        }
    }

    /// Take the sprint state a client reports after inputs the copy did not
    /// simulate (trusted, or before a teleport): no wall holds the sprint, no
    /// double tap is pending, and the move vector of the client's last input
    /// (`[strafe, forward]`) is as ready to sprint as it was.
    pub fn resume_sprint_inputs(&mut self, [strafe, forward]: [f32; 2]) {
        self.sprint_blocked = false;
        self.sprint_tap = 0;
        let slowed = if self.sneaking {
            sneak_impulse(self)
        } else {
            1.0
        };
        self.sprint_ready = unit([strafe, forward])[1] * slowed >= SPRINT_FORWARD;
    }

    /// `minecraft:movement` without the sprint ([`walk_speed`]).
    pub fn walk_speed(&self) -> f32 {
        walk_speed(self.soul, self.cold, self.speed, self.slowness)
    }

    /// `minecraft:movement` while sprinting.
    pub fn sprint_speed(&self) -> f32 {
        self.walk_speed() * SPRINT_MULTIPLIER
    }

    /// Take the speed anew from what it is made of (an effect started or ended,
    /// boots changed, the ground did), sprinting or not.
    pub fn follow_speed(&mut self) {
        self.movement_speed = if self.sprinting {
            self.sprint_speed()
        } else {
            self.walk_speed()
        };
    }

    pub fn pose(&self) -> Pose {
        if self.swimming || self.gliding || self.crawling {
            Pose::Low
        } else if self.sneaking || self.crouched {
            Pose::Sneaking
        } else {
            Pose::Standing
        }
    }

    /// The collision box: the one the last move left while the feet and
    /// pose are unchanged since, else rebuilt at the feet.
    pub fn aabb(&self) -> Aabb {
        match self.swept {
            Some((aabb, feet, pose)) if feet == self.feet && pose == self.pose() => aabb,
            _ => Aabb::from_feet(self.feet, WIDTH, self.pose().height()),
        }
    }

    /// Something moves the body by `by`, as far as the caller found room, which is no
    /// move of its own: its speed and its ground stay.
    pub fn moved_by(&mut self, by: [f32; 3]) {
        let bb = self.aabb().offset(by);
        self.feet = bb.feet();
        self.swept = Some((bb, self.feet, self.pose()));
    }

    /// The space the next move can reach: the box stretched by the velocity
    /// and grown by a block.
    pub fn reach(&self) -> Aabb {
        self.aabb()
            .expand(cut_short(self.velocity))
            .inflate([1.0; 3])
    }

    /// Whether BDS runs confirmed every block that can act on the next move
    /// ([`Block::confirmed`]): those in [`Body::reach`] and the layer under
    /// it. The server judges only such moves.
    pub fn surroundings_confirmed(&self, terrain: &impl Terrain) -> bool {
        let (mut min, max) = self.reach().block_range();
        min[1] -= 1;
        !blocks_in(terrain, (min, max), |block| !block.confirmed())
    }

    /// The box the body would have standing up where it is.
    fn standing_box(&self) -> Aabb {
        self.aabb().with_height(Pose::Standing.height())
    }

    /// Whether the box the last move left is still the body's: neither its
    /// feet nor its pose changed since.
    fn has_box(&self) -> bool {
        self.swept
            .is_some_and(|(_, feet, pose)| feet == self.feet && pose == self.pose())
    }

    /// Rebuilds the box at the feet, moved by `push`, and out of the blocks
    /// that puts it barely in, through the face it is least deep into. A body
    /// that was put somewhere (a client's position taken, a teleport) is in
    /// one by up to [`slack`]; and one that changes its pose has its box
    /// rebuilt from the rounded feet, as on BDS (`flat_sneak` and 46 others),
    /// where a box carried far from the origin is not [`WIDTH`] wide to the
    /// last digit any more. Collisions ignore a block the box is in
    /// ([`Aabb::is_in`]): the body would fall through that floor or walk
    /// through that wall. A body deeper in a block stays where it is.
    fn rebuild_box(&mut self, terrain: &impl Terrain, push: [f32; 3]) {
        let start = Aabb::from_feet(self.feet, WIDTH, self.pose().height()).offset(push);
        // How far the rebuilt sides are from those the body had here.
        let drift = match self.swept {
            Some((was, feet, _)) if feet == self.feet => [0, 2]
                .map(|axis| {
                    let low = (start.min[axis] - was.min[axis]).abs();
                    low.max((start.max[axis] - was.max[axis]).abs())
                })
                .into_iter()
                .fold(0.0, f32::max),
            _ => 0.0,
        };
        let mut bb = start;
        let mut blocks = collisions(terrain, &start);
        body_boxes(self, terrain, &start, &mut blocks);
        for block in blocks {
            if !bb.is_in(&block) {
                continue;
            }
            let (axis, by) = way_out(&bb, &block, [0, 1, 2]);
            // Twice what [`slack`] allows at most: from x 65,536 on one `f32`
            // step (0.0078) is more than that, and rounds into it.
            if by.abs() <= BARELY + drift {
                let mut out = [0.0; 3];
                out[axis] = by;
                bb = bb.offset(out);
            }
        }
        if bb != start || push != [0.0; 3] {
            self.feet = bb.feet();
        }
        self.swept = Some((bb, self.feet, self.pose()));
    }

    /// Settles the body where it is, moved by `push`: its box
    /// ([`Body::rebuild_box`]) if something changed since its last move, then
    /// whether it crawls. Every change of place or pose comes through here
    /// before the body moves.
    fn fit(&mut self, terrain: &impl Terrain, push: [f32; 3]) {
        // It stood right here, and only the blocks around it can be others.
        let stood = self.stood && self.swept.is_some_and(|(_, feet, _)| feet == self.feet);
        self.stood = false;
        if push != [0.0; 3] || !self.has_box() {
            self.rebuild_box(terrain, push);
        }
        let now = self.aabb();
        self.crawling = false;
        if self.pose() == Pose::Low {
            return;
        }
        // Low, as a swimmer, while the box is in a block a low one would clear:
        // in a gap a client was trusted into, or that the body swam or glided
        // into, or under a block just put there. Collisions would ignore that
        // block. Asked block by block, for another one can be in the gap; and a
        // low box barely in the roof still clears it.
        let bb = now.with_height(self.pose().height());
        let low = now
            .with_height(Pose::Low.height())
            .inflate([-2.0 * authority::TINY; 3]);
        let door = |b: &Aabb| terrain.block(cell(b)).kind == BlockKind::Door;
        let mut over = collisions(terrain, &bb);
        over.retain(|b| bb.is_in(b) && !low.is_in(b) && !door(b));
        // One that stood where a block came at its feet and one at its head stands on,
        // and is pushed out; one that was low stays low, pushed or not (BDS 1.26.51,
        // `two_blocks_*` of `corpus-blocks-on-a-player.json` and
        // `crawler_block_at_feet` of `corpus-closing.json`).
        let stands = stood && self.pushed_out(terrain).is_some();
        if !over.is_empty() && !stands {
            // Under a ceiling of 1.5 it ducks (`top_slab_at_head`, `crawl_under_slab`).
            let ducks = now.with_height(Pose::Sneaking.height());
            self.crawling = over.iter().any(|b| ducks.is_in(b));
            self.crouched |= !self.crawling && !self.sneaking;
        }
        self.stood = !self.crawling;
        if !self.has_box() {
            self.rebuild_box(terrain, [0.0; 3]);
        }
    }

    /// How fast the blocks at its feet push the body out on x and z, if its box is in
    /// one: put there by something else than its own move, which a block stops.
    ///
    /// Away from the mean of their middles, or on it the same way on both axes; a side
    /// with another block behind it is closed, and turns that part round, and an axis
    /// closed on both sides has none (BDS 1.26.51, `corpus-closing.json`). Doors, trapdoors and fence gates do not push. The head of
    /// a piston does not either, but it closes a side (`carry_stone_plain` of
    /// `corpus-moved.json`: only when the head is gone does the stone push).
    fn pushed_out(&self, terrain: &impl Terrain) -> Option<[f32; 2]> {
        let bb = self.aabb();
        let level = bb.min[1].floor() as i32;
        let mut area = bb.inflate([1.0, 0.0, 1.0]);
        area.max[1] = (level + 1) as f32;
        // Every block at its feet or beside it there, and whether the box is in it.
        let mut around: Vec<([i32; 2], bool)> = Vec::new();
        for block in collisions(terrain, &area) {
            let [x, y, z] = cell(&block);
            if y != level
                || matches!(
                    terrain.block([x, y, z]).kind,
                    BlockKind::Door | BlockKind::Gate
                )
            {
                continue;
            }
            // Until the boxes only touch; one that comes has to be in it by more than
            // the rounding of a wall it stands at.
            let inside = if self.squeezed {
                bb.intersects(&block)
            } else {
                bb.is_in(&block)
            };
            match around.iter_mut().find(|(at, _)| *at == [x, z]) {
                Some((_, any)) => *any |= inside,
                None => around.push(([x, z], inside)),
            }
        }
        let inside: Vec<[i32; 2]> = around
            .iter()
            .filter_map(|(at, inside)| inside.then_some(*at))
            .collect();
        if inside.is_empty() {
            return None;
        }
        let closed = |axis: usize, step: i32| {
            inside.iter().any(|at| {
                let mut beside = *at;
                beside[axis] += step;
                let block = terrain.block([beside[0], level, beside[1]]);
                around.contains(&(beside, false))
                    || matches!(block.kind, BlockKind::PistonHead { .. })
            })
        };
        let mut away = [0, 1].map(|axis| {
            let sum: i32 = inside.iter().map(|at| at[axis]).sum();
            // The box's own middle, which its moves round otherwise than the feet.
            let (low, high) = (bb.min[2 * axis], bb.max[2 * axis]);
            low + (high - low) * 0.5 - (sum as f32 / inside.len() as f32 + 0.5)
        });
        if away.iter().all(|part| part.abs() <= f32::EPSILON) {
            away = [1.0; 2];
        }
        let away = [0, 1].map(|axis| {
            let step = if away[axis] < 0.0 { -1 } else { 1 };
            match (closed(axis, step), closed(axis, -step)) {
                (false, _) => away[axis],
                (true, false) => -away[axis],
                (true, true) => 0.0,
            }
        });
        let far = (away[0] * away[0] + away[1] * away[1]).sqrt();
        if far <= f32::EPSILON {
            return Some([0.0; 2]);
        }
        Some(away.map(|part| part / far * PUSHED_OUT))
    }

    /// Pushes the body out of the blocks at its feet ([`Body::pushed_out`]): what they
    /// give is added to its speed, but does not bring it past that. Whether it is in any,
    /// which [`Body::squeezed`] says from then on.
    fn push_out(&mut self, terrain: &impl Terrain) {
        let push = self.pushed_out(terrain);
        self.squeezed = push.is_some();
        let Some(push) = push else {
            return;
        };
        for (axis, push) in [0, 2].into_iter().zip(push) {
            let speed = &mut self.velocity[axis];
            if push > 0.0 {
                *speed = speed.max((*speed + push).min(push));
            } else if push < 0.0 {
                *speed = speed.min((*speed + push).max(push));
            }
        }
    }

    /// Whether the position and velocity are numbers.
    pub fn is_finite(&self) -> bool {
        finite(self.feet) && finite(self.velocity)
    }

    /// Goes back to the position or velocity of `good`, the body before, where
    /// this one's is not finite. Returns whether it had to.
    fn keep_finite(&mut self, good: &Body) -> bool {
        if self.is_finite() && self.fall_distance.is_finite() {
            return false;
        }
        if !finite(self.feet) {
            self.feet = good.feet;
            self.swept = None;
        }
        if !finite(self.velocity) {
            // Not finite before either (a caller's): at rest.
            self.velocity = Some(good.velocity)
                .filter(|v| finite(*v))
                .unwrap_or_default();
        }
        if !self.fall_distance.is_finite() {
            self.fall_distance = Some(good.fall_distance)
                .filter(|v| v.is_finite())
                .unwrap_or_default();
        }
        true
    }

    /// The wire position.
    pub fn network_position(&self) -> [f32; 3] {
        [
            self.feet[0],
            self.feet[1] + self.pose().network_offset(),
            self.feet[2],
        ]
    }

    /// Feet from a wire position in the current pose.
    pub fn feet_from_network(&self, position: [f32; 3]) -> [f32; 3] {
        [
            position[0],
            position[1] - self.pose().network_offset(),
            position[2],
        ]
    }

    /// The box BDS checks for water: the body's box without its top 0.4 and
    /// bottom 0.4 (but at least a slice), shrunk by 0.001.
    fn water_box(&self) -> Aabb {
        let bb = self.aabb();
        let shrink_y = ((bb.max[1] - bb.min[1]) / 2.0 - 0.001).min(0.4);
        bb.inflate([-0.001, -shrink_y - 0.001, -0.001])
    }
}

/// The inputs after the one that opened an elytra from which on a press of the jump key
/// closes it (BDS 1.26.51, `close_after_*` of `corpus-elytra.json`: one 2 to 10 inputs
/// after it does nothing).
const CLOSES_AFTER: u8 = 11;

/// What soul speed `level` adds to the walking speed (BDS 1.26.51 sends 0.0615 for
/// level III).
pub fn soul_speed(level: u8) -> f32 {
    SOUL_SPEED + SOUL_SPEED_LEVEL * f32::from(level)
}

/// `minecraft:movement` without the sprint with soul speed level `soul` on soul
/// ground, under speed level `speed` and slowness level `slowness` (1-based, 0 for
/// none): BDS 1.26.51 sends 0.14 for speed II and 0.07 for slowness II, and 1.3
/// times that sprinting. Soul speed is added before any of them multiplies, and so
/// is taken off what the cold takes (`cold` from 0 to 1). The attribute is never less
/// than 0, which slowness VII is at.
pub fn walk_speed(soul: u8, cold: f32, speed: u8, slowness: u8) -> f32 {
    let mut walk = WALK_SPEED;
    if soul > 0 {
        walk += soul_speed(soul);
    }
    if cold > 0.0 {
        walk -= FREEZE_SLOWDOWN * cold;
    }
    let slowed = (1.0 - 0.15 * f32::from(slowness)).max(0.0);
    walk * (1.0 + 0.2 * f32::from(speed)) * slowed
}

/// What a tick changed that the input flags report.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Changes {
    pub started_sprinting: bool,
    pub stopped_sprinting: bool,
    pub started_sneaking: bool,
    pub stopped_sneaking: bool,
    pub started_swimming: bool,
    pub stopped_swimming: bool,
    pub started_gliding: bool,
    pub stopped_gliding: bool,
    pub jumped: bool,
    /// The chunks around the body are not loaded: it stayed put.
    pub frozen: bool,
    /// The rules worked out a position or velocity that is no finite number,
    /// a bug here: the body kept its last one ([`step`]).
    pub not_finite: bool,
    /// The body swims in a way this simulation does not know BDS's rule for,
    /// or does not follow it yet: where the rules in question can take it. The
    /// server follows its client inside that ([`authority::follow`]).
    pub unconfirmed: Option<Unconfirmed>,
}

/// Where a swimmer can end an input, each from the lowest to the highest
/// ([`unconfirmed_swim`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unconfirmed {
    /// The feet's height after the move.
    pub heights: [f32; 2],
    /// The vertical velocity carried into the next input.
    pub rises: [f32; 2],
}

impl Unconfirmed {
    /// The one outcome `body` has.
    fn at(body: &Body) -> Self {
        Self {
            heights: [body.feet[1]; 2],
            rises: [body.velocity[1]; 2],
        }
    }

    /// Both ranges stretched to `height` and `rise`.
    fn or(self, height: f32, rise: f32) -> Self {
        let reach = |[low, high]: [f32; 2], v: f32| [low.min(v), high.max(v)];
        Self {
            heights: reach(self.heights, height),
            rises: reach(self.rises, rise),
        }
    }
}

/// Apply this tick's controls to the body's movement state (sprint, sneak,
/// swim) like the client does before it moves. A sprint starts and stops
/// before this tick's move (BDS 1.26.51, `random_a146`: the forward key let
/// go for a strafe accelerates the strafe at walking speed), and the swim it
/// carries stops after the move. A swim starts only once the eyes are under
/// water (`submerged`), and goes on while the body is in water. A sneak ends
/// a sprint before the move (`sprint_sneak_toggle`: the sneak's first tick
/// accelerates 0.0294, a walk's sneak). A sneak let go stands the body up
/// before the move, but the move vector of that input is still slowed as a
/// sneak's, and no sprint starts with it (`random_a67` and the `sr_*`
/// scenarios: the release's move accelerates like a sneak's; `flat_sneak`:
/// the box is the standing one from that move on; `sprint_sneak_toggle`
/// tick 31: the sprint starts with the next input). A sneak let go where a
/// standing body has no room keeps the sneaking box and the sneak's slow
/// move until there is room; like a release, the input that stands it up is
/// still slowed (BDS 1.26.51, `ceil_release_*`: under a top slab 1.5 above
/// the floor the body walks at a sneak's 0.0648 a tick, also with the
/// sprint key, and jumps 0.01 into the slab; `ceil_exit_*`: it walks at
/// 0.098 from the second input after the move that took its box out).
pub fn update_state(
    body: &mut Body,
    controls: &Controls,
    surroundings: Surroundings,
    changes: &mut Changes,
) {
    let crouched =
        !controls.sneak && (body.sneaking || body.crouched) && !surroundings.room_to_stand;
    // One that crawls is slowed as a sneak is, also by the input that stands it up
    // (`crawl_*`).
    body.sneak_slowed = body.sneaking || controls.sneak || body.crouched || surroundings.crawled;
    body.crouched = crouched;
    count_sneak(body, body.sneak_slowed);
    if controls.sneak && !body.sneaking {
        body.sneaking = true;
        changes.started_sneaking = true;
    } else if !controls.sneak && body.sneaking {
        changes.stopped_sneaking = true;
        body.sneaking = false;
    }
    // The sprint key starts a sprint; it lasts while the player keeps moving
    // forward without sneaking (BDS answers a stop sent while still moving
    // forward with the unchanged sprint). Both need a move vector as far
    // forward as a diagonal's ([`SPRINT_FORWARD`]; BDS 1.26.51, `random_14`: a
    // sprint key held with half a forward vector walks; `random_a30`: a sprint
    // goes on as a walk once the forward vector drops to a half).
    // A wall the last move ran into ends a sprint, and none starts against it
    // (BDS 1.26.51, `sw_ground_20`: the sprint key held into a wall at yaw
    // -20 walks along it from the input after the first move it fully
    // stopped).
    let ready = sprints(body, controls);
    // The jump key held in water, head out, ends a sprint from its second input on:
    // hopping through shallow water sprints only out of it (BDS 1.26.51,
    // `ds_shallow_jump_*`).
    let wades = surroundings.afloat && !surroundings.submerged && !body.swimming;
    let hops = wades && body.jump_held && controls.jump;
    // A swimmer in a gap too low to stand in keeps its swim and its sprint without a key
    // (`tunnel_swim_*`). A wall ends no swimmer's sprint (`tunnel_swim_sprint_let_go`).
    let held = body.swimming && surroundings.deep && !surroundings.room_to_stand;
    let blocked = body.sprint_blocked && !body.swimming;
    let can_sprint = ready && !blocked && !hops;
    // Double tap: the move vector becoming ready to sprint on the ground
    // opens a window of SPRINT_TAP inputs; becoming ready again on the
    // ground inside it sprints (BDS 1.26.51, `sr_toggle`: sneaking on and
    // off every two inputs with forward held sprints on the second release,
    // and BDS sends 0.13; `sr_air`: not in the air).
    body.sprint_tap = body.sprint_tap.saturating_sub(1);
    let mut tapped = false;
    if can_sprint && !body.sprint_ready && !body.sprinting && body.on_ground {
        if body.sprint_tap == 0 && !controls.sprint {
            body.sprint_tap = SPRINT_TAP;
        } else {
            tapped = true;
        }
    }
    body.sprint_ready = ready;
    let want_sprint =
        (can_sprint && (body.sprinting || controls.sprint || tapped)) || (held && body.sprinting);
    if want_sprint && !body.sprinting {
        body.sprinting = true;
        body.movement_speed = body.sprint_speed();
        changes.started_sprinting = true;
    } else if !want_sprint && body.sprinting {
        changes.stopped_sprinting = true;
        body.sprinting = false;
        body.movement_speed = body.walk_speed();
    }
    // BDS 1.26.51 sprints at the surface without swimming (drag 0.9, the
    // sink, no pitch steering) until the eyes go under.
    // A swim goes on while its water is deep, or, at the surface, while the
    // swimmer is in the water and did not look too far up two inputs earlier. One that
    // ended there and fell back in starts again with the eyes under, or, after a look
    // up, deeper (BDS 1.26.51, `surface_*`).
    let want_swim = want_sprint
        && if body.swimming {
            surroundings.deep || (surroundings.afloat && !surfaces(body.looks[0]))
        } else if body.surfaced && body.looks[0] > LEVEL {
            surroundings.sunk
        } else {
            surroundings.submerged
        };
    if want_swim && !body.swimming {
        body.swimming = true;
        changes.started_swimming = true;
    } else if !want_swim && body.swimming {
        changes.stopped_swimming = true;
    }
}

/// What [`update_state`] needs from around the body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surroundings {
    /// The block at the eyes holds water ([`eyes_in_water`]).
    pub submerged: bool,
    /// So does the one [`SUNK`] over the feet.
    pub sunk: bool,
    /// The block [`SWIM_DEEP`] over the feet holds water: a swimmer there
    /// steers.
    pub deep: bool,
    /// The body's water box is in water where it is now (not where the
    /// last tick started).
    pub afloat: bool,
    /// A standing body's box fits where the body is, or within
    /// [`STAND_PUSH`] of it ([`Surroundings::stand_push`]).
    pub room_to_stand: bool,
    /// How far a body standing up is pushed out of the blocks its standing
    /// box overlaps by less than [`STAND_PUSH`] (zero for none).
    pub stand_push: [f32; 3],
    /// It crawled up to this input.
    pub crawled: bool,
}

impl Default for Surroundings {
    /// Dry, with room to stand and nothing to push out of.
    fn default() -> Self {
        Self {
            submerged: false,
            sunk: false,
            deep: false,
            afloat: false,
            room_to_stand: true,
            stand_push: [0.0; 3],
            crawled: false,
        }
    }
}

impl Surroundings {
    /// Around `body`: the room to stand is looked at only for one that swims, crawls,
    /// or sneaks or is held crouching and lets go of the key.
    pub fn of(body: &Body, controls: &Controls, terrain: &impl Terrain) -> Self {
        let standing_up =
            body.swimming || (!controls.sneak && (body.sneaking || body.crouched || body.crawling));
        let (room_to_stand, stand_push) = if standing_up {
            room_to_stand(body, terrain)
        } else {
            (true, [0.0; 3])
        };
        Self {
            submerged: eyes_in_water(body, terrain),
            sunk: block_over_feet(body, terrain, SUNK).water(),
            deep: block_over_feet(body, terrain, SWIM_DEEP).water(),
            afloat: water(terrain, &body.water_box()),
            room_to_stand,
            stand_push,
            crawled: body.crawling,
        }
    }
}

/// Whether a body standing up where it is fits, and how far it is pushed
/// out on x or z to fit: a standing box overlapping blocks by less than
/// [`STAND_PUSH`] on the side it is least deep into stands, moved out to the
/// blocks' faces (BDS 1.26.51, `ceil_push_*`: walking out from under a top
/// slab, a box 0.005, 0.0075 or 0.009 into it stands and is moved out, one
/// 0.0105 to 0.03 into it stays crouched).
fn room_to_stand(body: &Body, terrain: &impl Terrain) -> (bool, [f32; 3]) {
    let standing = body.standing_box();
    let blocking: Vec<Aabb> = collisions(terrain, &standing)
        .into_iter()
        .filter(|b| standing.is_in(b))
        .collect();
    if blocking.is_empty() {
        return (true, [0.0; 3]);
    }
    let narrow = standing.inflate([-STAND_PUSH, 0.0, -STAND_PUSH]);
    if blocking.iter().any(|b| narrow.is_in(b)) {
        return (false, [0.0; 3]);
    }
    let bb = Aabb::from_feet(body.feet, WIDTH, Pose::Standing.height());
    let mut push = [0.0f32; 3];
    for block in &blocking {
        let (axis, by) = way_out(&bb, block, [0, 2]);
        if by.abs() > push[axis].abs() {
            push[axis] = by;
        }
    }
    (true, push)
}

/// The way out of `block` for a box in it, through the face it is least deep
/// into: the axis, of `axes`, and how far.
fn way_out<const N: usize>(bb: &Aabb, block: &Aabb, axes: [usize; N]) -> (usize, f32) {
    axes.into_iter()
        .flat_map(|axis| {
            [
                (axis, block.max[axis] - bb.min[axis]),
                (axis, block.min[axis] - bb.max[axis]),
            ]
        })
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .expect("an axis")
}

/// How far into a block a position a client reports near coordinate `v` may be
/// and still count as beside it: what the wire's rounding can do (the feet
/// plus [`NETWORK_OFFSET`], in `f32`: 1.5e-5 at y 255), at least [`SLACK`] and
/// at most the difference the server ignores ([`authority::TINY`]).
pub fn slack(v: f32) -> f32 {
    let v = v.abs() + 2.0;
    (v.next_up() - v).clamp(SLACK, authority::TINY)
}

/// Whether every part of a position or velocity is a finite number.
fn finite(v: [f32; 3]) -> bool {
    v.iter().all(|v| v.is_finite())
}

/// Move the body one tick. Whatever the blocks and the numbers, the body ends
/// with a finite position and velocity: a rule that works out anything else is
/// a bug, and the body keeps the last ones it had ([`Changes::not_finite`]).
pub fn step(body: &mut Body, controls: &Controls, terrain: &impl Terrain) -> Changes {
    let good = *body;
    let mut changes = advance(body, controls, terrain);
    changes.not_finite = body.keep_finite(&good);
    if changes.not_finite {
        changes.unconfirmed = None;
    }
    changes
}

/// One tick by the rules ([`step`]).
fn advance(body: &mut Body, controls: &Controls, terrain: &impl Terrain) -> Changes {
    let mut changes = Changes::default();
    // Boots changed since the last input count for the ground it ended on.
    tread(body, terrain);
    if controls.jump && !body.jump_held {
        toggle_glide(body, terrain, &mut changes);
    }
    let crawled = body.crawling;
    body.fit(terrain, [0.0; 3]);
    if !body.squeezed && body.pushed_out(terrain).is_some() {
        // A block that came since the last input: the body is set beside one it is only
        // barely in, and pushed out of any other.
        let bb = body.aabb();
        let barely = |block: &Aabb| way_out(&bb, block, [0, 1, 2]).1.abs() <= BARELY;
        if collisions(terrain, &bb)
            .iter()
            .any(|b| bb.is_in(b) && barely(b))
        {
            body.rebuild_box(terrain, [0.0; 3]);
        }
        body.push_out(terrain);
    }
    let surroundings = Surroundings {
        crawled,
        ..Surroundings::of(body, controls, terrain)
    };
    update_state(body, controls, surroundings, &mut changes);
    if changes.stopped_swimming {
        // The swim's end rebuilds the box from the feet before the move,
        // still a swimmer's (BDS 1.26.51, `water_swim_deep` tick 46 and
        // `surface_swim_d2_p55_l20` tick 38: the box kept from the last move
        // is an ULP off on x and z); [`finish`] makes it a standing one.
        body.rebuild_box(terrain, [0.0; 3]);
    }
    let push = if body.swimming && !changes.stopped_swimming {
        [0.0; 3]
    } else {
        surroundings.stand_push
    };
    // Standing up out of a block moves the standing box (rebuilt at the feet)
    // out to its face, and stops the body on that axis after this move
    // (`ceil_push_*`: the move is the push and the sneak's, and the next input
    // walks from rest).
    body.fit(terrain, push);
    if crawled && !body.crawling {
        // The jump key held while it stands up waits as after a jump (`crawl_jump`).
        body.jump_delay = JUMP_DELAY;
    }
    if !terrain.loaded(&body.aabb().inflate([1.0, 1.0, 1.0])) {
        body.velocity = [0.0; 3];
        changes.frozen = true;
        // Its keys were pressed all the same: one held is still one press.
        remember(body, controls, body.feet);
        finish(body, &changes);
        return changes;
    }
    let liquid_box = body.water_box();
    body.in_water = water(terrain, &liquid_box);
    body.in_lava = !body.in_water && any_block(terrain, &liquid_box, Block::lava);
    body.surfaced = surfaced(body, surroundings, terrain);
    let swim_confirmed = swim_confirmed(body, controls, surroundings, changes.started_swimming);
    if body.gliding && (body.on_ground || body.in_water) {
        body.gliding = false;
        changes.stopped_gliding = true;
        body.fit(terrain, [0.0; 3]);
    }
    let from = body.feet;
    // Only a body in water is pushed (BDS 1.26.51, `current_diamond_jump`
    // tick 13: a jump that took the box out of the water is not).
    if body.in_water {
        push_by_current(body, terrain, LiquidKind::Water);
    } else if body.in_lava {
        push_by_current(body, terrain, LiquidKind::Lava);
    }
    if body.in_water {
        let swim = Swim {
            steering: body.swimming && !changes.stopped_swimming,
            holding: !surroundings.deep && look_up(controls) >= -LEVEL,
        };
        if !swim_confirmed {
            changes.unconfirmed = Some(unconfirmed_swim(body, controls, terrain, swim));
        }
        water_tick(body, controls, terrain, swim);
    } else if body.in_lava {
        lava_tick(body, controls, terrain);
    } else if body.gliding {
        glide_tick(body, controls, terrain);
    } else {
        land_tick(body, controls, terrain, &mut changes);
    }
    body.fall_distance = if body.on_ground || body.in_water || body.in_lava {
        0.0
    } else {
        body.fall_distance + (from[1] - body.feet[1]).max(0.0)
    };
    for (axis, by) in push.into_iter().enumerate() {
        if by != 0.0 {
            body.velocity[axis] = 0.0;
        }
    }
    if let Some(Unconfirmed { rises, .. }) = &mut changes.unconfirmed {
        // The columns push whatever the rules in question gave it.
        for rise in rises {
            let mut pushed = *body;
            pushed.velocity[1] = *rise;
            bubble_columns(&mut pushed, terrain);
            *rise = pushed.velocity[1];
        }
    }
    bubble_columns(body, terrain);
    if !controls.jump {
        body.jump_delay = 0;
    } else if body.jump_delay > 0 {
        body.jump_delay -= 1;
    }
    // After the friction and before the next input's keys, as long as it is in there.
    if body.squeezed {
        body.push_out(terrain);
    }
    remember(body, controls, from);
    tread(body, terrain);
    finish(body, &changes);
    changes
}

/// A press of the jump key in the air opens an elytra, and the next one closes it,
/// each for the input it comes with; holding the key is one press, and that of a jump
/// still held after the take-off opens nothing, and one sooner after the opening than
/// [`CLOSES_AFTER`] closes nothing. Nothing else opens or closes it: BDS
/// does not go by what a client says it starts or stops (1.26.51, `open_*`, `stop_*`
/// and `jump_open_*` of `corpus-glide.json`). That it does not open in water is
/// measured (`Items / elytra`); that it does not on a ladder or under levitation is
/// Java Edition's.
fn toggle_glide(body: &mut Body, terrain: &impl Terrain, changes: &mut Changes) {
    if body.gliding {
        if body.glided >= CLOSES_AFTER {
            body.gliding = false;
            changes.stopped_gliding = true;
        }
        return;
    }
    let free = !body.on_ground && !body.in_water && body.levitation == 0;
    if body.elytra && free && !climbable(body, terrain) {
        body.gliding = true;
        body.glided = 0;
        changes.started_gliding = true;
    }
}

/// The block a body stands on after an input that moved it sets the level of soul
/// speed of the next one; in the air, or at rest, it keeps what it has (BDS 1.26.51,
/// `ss_*`).
fn tread(body: &mut Body, terrain: &impl Terrain) {
    let worn = body.enchantments.soul_speed;
    body.soul_renewed = false;
    if !(body.on_ground && body.moved) || (worn == 0 && body.soul == 0) {
        return;
    }
    let soul = if worn > 0 && on_soul_ground(body, terrain) {
        worn
    } else {
        0
    };
    body.soul_renewed = soul > 0;
    if soul != body.soul {
        body.soul = soul;
        body.follow_speed();
    }
}

/// What the next input goes by of this one, which took the body away `from` there.
///
/// Leggings with swift sneak count from the input after the next, and as long as some
/// are worn those put on first do: others put in their place change nothing (BDS
/// 1.26.51, `sw_put_on_0`, `sw_swap_1`, `sw_swap_down_3`, `sw_swap_other_1`).
fn remember(body: &mut Body, controls: &Controls, from: [f32; 3]) {
    let moved = [0, 1, 2].map(|axis| (body.feet[axis] - from[axis]).powi(2));
    body.moved = moved.iter().sum::<f32>() > MOVED_SQ;
    body.jump_held = controls.jump;
    body.glided = body.glided.saturating_add(1);
    body.yaw = half_turned(controls.yaw);
    body.looks = [body.looks[1], look_up(controls)];
    body.swift_sneak = match (body.swift_sneak, body.enchantments.swift_sneak) {
        (_, 0) => 0,
        (0, worn) => worn,
        (first, _) => first,
    };
}

/// The input after a teleport: the body stays where it was put, at rest,
/// but what pushes it still does (BDS 1.26.51, `bubble_down_from_107_0`: a body put
/// in a downward column moves 0.06 down on the first input after the
/// resting one; `current_stand`: one in a current moves 0.028, two pushes).
pub fn rest(body: &mut Body, terrain: &impl Terrain) {
    body.velocity = [0.0; 3];
    push_by_current(body, terrain, LiquidKind::Water);
    push_by_current(body, terrain, LiquidKind::Lava);
    bubble_columns(body, terrain);
}

/// Whether a swimmer has come up to the surface and not left it: from the
/// first input its water is not deep, until it sprints no more, stands with
/// its eyes out of the water, or dives until there is water a block over its
/// eyes.
fn surfaced(body: &Body, surroundings: Surroundings, terrain: &impl Terrain) -> bool {
    let water_over = |height| block_over_feet(body, terrain, height).water();
    (body.surfaced || (body.swimming && !surroundings.deep))
        && body.sprinting
        && (!body.on_ground || water_over(EYE_HEIGHT))
        && !water_over(EYE_HEIGHT + 1.0)
}

/// Where the rules in question for a swimmer take `body`, in the water, in this
/// input (asked before its move): the look steers it or not, whether or not the
/// jump key lifts it, and at the surface it may hold its height, however fast
/// it came up: BDS goes by its look (`surface_edge_p60x9_p20x2` and
/// `surface_look_b40_p20_at2` hold after a rise of more than 0.11). Out of the
/// water there is nothing to ask: the BDS runs show the fall ([`land_tick`]).
fn unconfirmed_swim(
    body: &Body,
    controls: &Controls,
    terrain: &impl Terrain,
    swim: Swim,
) -> Unconfirmed {
    let adrift = Swim {
        steering: false,
        ..swim
    };
    let after = |rise: f32| {
        let mut body = *body;
        body.velocity[1] = rise;
        water_tick(&mut body, controls, terrain, adrift);
        body
    };
    let rise = body.velocity[1];
    let drifting = after(rise);
    let steered = after(steer(rise, controls));
    let mut out = Unconfirmed::at(&drifting).or(steered.feet[1], steered.velocity[1]);
    if body.surfaced {
        out = out.or(body.feet[1], 0.0);
    }
    // A swimmer that goes on swimming does not sink.
    out.rises[1] += WATER_SINK;
    out
}

/// The vertical velocity `rise` steered towards the look: by 8.5 % a tick
/// looking down (below -0.2), 6 % otherwise. The look vector's y (BDS 1.26.51
/// `water_swim_deep`: only it gives the first swimming tick's bits).
fn steer(rise: f32, controls: &Controls) -> f32 {
    let look_y = look_up(controls);
    let rate = if look_y < -LEVEL { 0.085 } else { 0.06 };
    rise + (look_y - rise) * rate
}

/// The look vector's y. The pitch is wrapped, not as sent like a glide's
/// (`pitch_m320_swim`).
fn look_up(controls: &Controls) -> f32 {
    look_vector(0.0, wrapped(controls.pitch))[1]
}

/// Whether a swimmer that looked so far `up`, a sine, two inputs earlier ends its swim at
/// the surface: at 32.77 degrees, not at 32.76 (BDS 1.26.51, `surface_look_s32*`). There
/// the square of the look's level part falls under what a sprint needs of the keys.
fn surfaces(up: f32) -> bool {
    up > 0.0 && 1.0 - up * up < SPRINT_FORWARD
}

/// Whether BDS's rules for this input's swim are known, asked before the move. They are
/// not for a swimmer at the surface that looks a little down, whether it dives (level it
/// does not, 30 down it does), and for one that fell back in and looked a little up two
/// inputs earlier, whether it swims again (level it does, 20 up only deeper).
/// `starts` is whether it does so with this input here.
fn swim_confirmed(
    body: &Body,
    controls: &Controls,
    surroundings: Surroundings,
    starts: bool,
) -> bool {
    let between = |look: f32, low: f32, high: f32| low < look && look < high;
    if !body.surfaced {
        true
    } else if body.swimming && !starts {
        surroundings.deep || !between(look_up(controls), -0.499, 0.0)
    } else {
        let asks = surroundings.submerged && !surroundings.sunk;
        !asks || !between(body.looks[0], 0.0, 0.341)
    }
}

/// The height of a liquid's surface in its block: a source's and a falling
/// liquid's 8/9, a flowing one's `(8 - depth) / 9`.
fn liquid_height(liquid: LiquidState) -> f64 {
    let amount = if liquid.depth >= 8 {
        8
    } else {
        8 - liquid.depth
    };
    f64::from(amount) / 9.0
}

/// The direction a liquid flows in at `pos`: towards the lower neighbours,
/// each weighted by how much lower it is, normalised. Worked out in `f64`
/// and rounded once normalised (BDS 1.26.51, `current_diamond_one`,
/// `current_diamond_walk` and `current_diamond_jump` match only this way; in
/// `f32` their velocities are an ULP off).
///
/// A neighbour without the liquid counts by what of it is under it, unless it stops a
/// body: a sign and an open fence gate do too (`current_drop_*`). A falling liquid with
/// anything of that sort beside it, or beside the block over it, flows down
/// (`falling_water_*`).
///
/// `unastar`'s item physics has the same rule (`liquid_flow`).
fn flow(terrain: &impl Terrain, pos: [i32; 3], own: LiquidState) -> [f32; 3] {
    let height = liquid_height(own);
    let (mut x, mut z) = (0.0f64, 0.0f64);
    let mut walled = false;
    for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
        let side = |dy| terrain.block([pos[0] + dx, pos[1] + dy, pos[2] + dz]);
        let same = |block: Block| block.liquid.filter(|liquid| liquid.kind == own.kind);
        let neighbour = side(0);
        let step = if let Some(liquid) = same(neighbour) {
            height - liquid_height(liquid)
        } else if neighbour.dams {
            0.0
        } else {
            same(side(-1)).map_or(0.0, |under| height - (liquid_height(under) - 8.0 / 9.0))
        };
        x += f64::from(dx) * step;
        z += f64::from(dz) * step;
        walled |= own.depth >= 8 && (neighbour.dams || side(1).dams);
    }
    let length = (x * x + z * z).sqrt();
    if length < 1.0e-4 {
        (x, z) = (0.0, 0.0);
    } else {
        (x, z) = (x / length, z / length);
    }
    if !walled {
        return [x as f32, 0.0, z as f32];
    }
    let length = (x * x + 36.0 + z * z).sqrt();
    [
        (x / length) as f32,
        (-6.0 / length) as f32,
        (z / length) as f32,
    ]
}

/// A current of `kind` pushes the velocity 0.014 (lava: 0.0035) along the sum of the
/// flows of its blocks the box is in, before the move, however low their liquid:
/// a box above the surface of a block it reaches into is still pushed by it
/// (BDS 1.26.51, `current_stand`, `current_walk_up`, `current_source_edge`:
/// 0.014 a tick along a channel, on its source too; `current_diamond_four`:
/// 0.014 diagonally across four blocks whose flows differ;
/// `current_diamond_jump` tick 11: a jumper over the water's surface;
/// `lava_current_stand`). The order the blocks are summed in shows in none of these.
fn push_by_current(body: &mut Body, terrain: &impl Terrain, kind: LiquidKind) {
    let (min, max) = body.water_box().block_range();
    let mut sum = [0.0f32; 3];
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let pos = [x, y, z];
                let liquid = terrain.block(pos).liquid;
                if let Some(liquid) = liquid.filter(|liquid| liquid.kind == kind) {
                    for (sum, flow) in sum.iter_mut().zip(flow(terrain, pos, liquid)) {
                        *sum += flow;
                    }
                }
            }
        }
    }
    let length = (sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2]).sqrt();
    if length < 1.0e-4 {
        return;
    }
    let push = match kind {
        LiquidKind::Water => CURRENT,
        LiquidKind::Lava => LAVA_CURRENT,
    };
    for (velocity, flow) in body.velocity.iter_mut().zip(sum) {
        *velocity += flow / length * push;
    }
}

/// Bubble columns push the velocity at the end of the tick, once for each
/// column block the box touches, from the lowest: an upward column's block
/// by 0.06 up to at most 0.7, its top block (air above) by 0.1 up to 1.8; a
/// downward column's block by 0.03 down to at most 0.3, its top block to
/// 0.9 (BDS 1.26.51, `bubble_up_from_*`, `bubble_down_from_*`: a body in three
/// blocks of an upward column gains 0.18 a tick after the water's drag and
/// sink, 0.22 with the top one; a sinking one falls 0.3 a tick, and lies on
/// the bottom at -0.065, the water's -0.005 and two blocks' 0.03). So do
/// columns 40 blocks tall with their limits, falls into one, columns side by
/// side and one under another block, whose highest block is no top one
/// (`column_*`, `columns_*`). The order of the blocks counts where a limit
/// binds: by x, then y, then z (`columns_four_*`).
fn bubble_columns(body: &mut Body, terrain: &impl Terrain) {
    // Blocks the box overlaps, not those it only touches
    // (`bubble_up_from_104_2`: a box ending on a block's bottom is not
    // pushed by it).
    let (min, max) = body.aabb().inner_block_range();
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let BlockKind::BubbleColumn { down } = terrain.block([x, y, z]).kind else {
                    continue;
                };
                let top = terrain.block([x, y + 1, z]).kind == BlockKind::Air;
                let v = &mut body.velocity[1];
                *v = match (down, top) {
                    (false, false) => (*v + BUBBLE_UP).min(BUBBLE_UP_MAX),
                    (false, true) => (*v + BUBBLE_UP_TOP).min(BUBBLE_UP_TOP_MAX),
                    (true, false) => (*v - BUBBLE_DOWN).max(-BUBBLE_DOWN_MAX),
                    (true, true) => (*v - BUBBLE_DOWN).max(-BUBBLE_DOWN_TOP_MAX),
                };
            }
        }
    }
}

/// After the move: end a stopping swim.
fn finish(body: &mut Body, changes: &Changes) {
    if changes.stopped_swimming {
        body.swimming = false;
        // The standing box grows from the swimmer's box, which keeps its x
        // and z (BDS 1.26.51, `surface_swim_d2_p55_l20`: rebuilt from the
        // feet again it is an ULP off on z the next input).
        if let Some((bb, feet, _)) = body.swept {
            let pose = body.pose();
            body.swept = Some((bb.with_height(pose.height()), feet, pose));
        }
    }
}

/// The move vector's acceleration at `speed`, turned by the yaw.
fn move_relative(body: &mut Body, controls: &Controls, speed: f32) {
    let [strafe, forward] = impulse(body, controls);
    let force = forward * forward + strafe * strafe;
    if force < 1.0e-4 {
        return;
    }
    let scale = speed / force.sqrt().max(1.0);
    // The input turns by the C runtime's sine and cosine of the yaw, not the
    // sine table (that is the sprint jump's and the look vector's): yaw 37.5
    // matches BDS only this way, and the walks of the `sinx_*` probes take its
    // one-ULP exceptions ([`crate::math`]).
    let yaw = controls.yaw.to_radians();
    let (sin, cos) = (sin(yaw), cos(yaw));
    let (strafe, forward) = (strafe * scale, forward * scale);
    body.velocity[0] += strafe * cos - forward * sin;
    body.velocity[2] += strafe * sin + forward * cos;
}

/// Whether the move vector of `controls` points forward enough to sprint, slowed
/// if the body sneaks: every diagonal does, pressed at 1 each way or at 0.7071 (BDS
/// 1.26.51, `diagonal_*`), and of the sneaks only one straight ahead in swift sneak
/// III (`sw_sneak_first_*`).
fn sprints(body: &Body, controls: &Controls) -> bool {
    slowed_keys(body, controls)[1] >= SPRINT_FORWARD
}

/// A move vector brought onto the unit circle when it is longer.
fn unit([strafe, forward]: [f32; 2]) -> [f32; 2] {
    let length_sq = forward * forward + strafe * strafe;
    if length_sq > 1.0 {
        let length = length_sq.sqrt();
        [strafe / length, forward / length]
    } else {
        [strafe, forward]
    }
}

/// The move vector as the move uses it, `[strafe, forward]`: the keys as
/// sent, brought onto the unit circle when longer, slowed by the sneak
/// (a factor, so a diagonal stays diagonal), then scaled by 0.98.
fn impulse(body: &Body, controls: &Controls) -> [f32; 2] {
    slowed_keys(body, controls).map(|v| v * IMPULSE_SCALE)
}

/// The keys as sent, `[strafe, forward]`, on the unit circle when longer and slowed
/// by the sneak.
fn slowed_keys(body: &Body, controls: &Controls) -> [f32; 2] {
    let keys = unit([controls.strafe, controls.forward]);
    if body.sneak_slowed && !body.in_water {
        let slowed = sneak_impulse(body);
        keys.map(|v| v * slowed)
    } else {
        keys
    }
}

/// One more input of a sneak, or none.
fn count_sneak(body: &mut Body, sneaks: bool) {
    body.sneaked = if sneaks {
        (body.sneaked + 1).min(SWIFT_SNEAK_DELAY + 1)
    } else {
        0
    };
}

/// What a sneak leaves of the move vector: more with each level of swift sneak,
/// but not in the first two inputs of the sneak (BDS 1.26.51, `sw_walk_*`).
fn sneak_impulse(body: &Body) -> f32 {
    if body.sneaked <= SWIFT_SNEAK_DELAY {
        return SNEAK_IMPULSE;
    }
    let level = f32::from(body.swift_sneak);
    (SNEAK_IMPULSE + SWIFT_SNEAK_LEVEL * level).min(1.0)
}

/// The input acceleration on ground of friction `friction` (with the air's
/// 0.91): the speed times the cube of `0.546 / friction`, the cube rounded
/// before the speed multiplies it (BDS 1.26.51 accelerates exactly `speed`
/// on stone, where a precomputed 0.16277136 / f³ is an ULP off, and a sprint
/// on ice matches only this way).
fn ground_acceleration(speed: f32, friction: f32) -> f32 {
    let ratio = BASE_GROUND_FRICTION / friction;
    speed * (ratio * ratio * ratio)
}

/// A horizontal velocity after friction: one no larger than `f32::EPSILON`
/// stops, keeping its sign (a slide ends at 1.06e-7, not 5.8e-8, on BDS,
/// and a backward one at -0).
fn damp(velocity: f32, friction: f32) -> f32 {
    if velocity.abs() <= f32::EPSILON {
        0.0f32.copysign(velocity)
    } else {
        velocity * friction
    }
}

/// Whether the jump starts from honey: the block the feet are in, or the one
/// below when the feet rest on its top.
fn on_honey(body: &Body, terrain: &impl Terrain) -> bool {
    let [x, y, z] = body.feet.map(|v| v.floor() as i32);
    let honey = |y| terrain.block([x, y, z]).kind == BlockKind::Honey;
    honey(y) || (body.feet[1] == body.feet[1].floor() && honey(y - 1))
}

/// Whether the block at the eyes ([`EYE_HEIGHT`] above the feet) holds
/// water: the whole block counts, whatever the water's level.
fn eyes_in_water(body: &Body, terrain: &impl Terrain) -> bool {
    block_over_feet(body, terrain, EYE_HEIGHT).water()
}

/// The block `height` over the feet.
fn block_over_feet(body: &Body, terrain: &impl Terrain, height: f32) -> Block {
    let [x, y, z] = body.feet;
    terrain.block([
        x.floor() as i32,
        (y + height).floor() as i32,
        z.floor() as i32,
    ])
}

/// Whether the block the feet are in is climbable (a ladder or vines).
fn climbable(body: &Body, terrain: &impl Terrain) -> bool {
    terrain.block(body.feet.map(|v| v.floor() as i32)).kind == BlockKind::Climbable
}

/// The block under the feet that sets friction (half a block down).
/// Air there (the feet over an edge) counts as ordinary ground, not air's own
/// friction.
fn friction_block(body: &Body, terrain: &impl Terrain) -> Block {
    let block = terrain.block([
        body.feet[0].floor() as i32,
        (body.feet[1] - 0.5).floor() as i32,
        body.feet[2].floor() as i32,
    ]);
    if block.kind == BlockKind::Air {
        Block::AIR
    } else {
        block
    }
}

/// The block the feet rest on after a move.
fn landing_block(body: &Body, terrain: &impl Terrain) -> Block {
    let x = body.feet[0].floor() as i32;
    let z = body.feet[2].floor() as i32;
    let ground = terrain.block([x, (body.feet[1] - 0.2).floor() as i32, z]);
    if ground.kind == BlockKind::Air {
        terrain.block([x, body.feet[1].floor() as i32 - 1, z])
    } else {
        ground
    }
}

/// Whether soul speed quickens a body that stands here: half a block under its feet
/// is soul sand or soul soil, in the column of the block that carries it (of several
/// the one nearest to its middle), or of its middle once nothing does. A body with
/// its middle over soul sand that still stands on the stone beside it, an eighth
/// higher, is not on it; the input that takes it off the stone's edge ends on it (BDS
/// 1.26.51, `ss_sand_onto_stone_*`; through a carpet, `ss_sand_carpet_3`).
fn on_soul_ground(body: &Body, terrain: &impl Terrain) -> bool {
    let [x, y, z] = body.feet;
    let bb = body.aabb();
    let under = bb.with_height(SLACK).offset([0.0, -SLACK / 2.0, 0.0]);
    let middle = |block: &Aabb| {
        let of = |axis: usize| (block.min[axis] + block.max[axis]) * 0.5;
        [of(0), of(2)]
    };
    let from_middle = |[a, b]: [f32; 2]| (a - x).powi(2) + (b - z).powi(2);
    let [x, z] = collisions(terrain, &under)
        .iter()
        .filter(|block| block.intersects(&under) && (block.max[1] - y).abs() <= SLACK)
        .map(middle)
        .min_by(|a, b| from_middle(*a).total_cmp(&from_middle(*b)))
        .unwrap_or([x, z]);
    let column = terrain.block([x, y - 0.5, z].map(|v| v.floor() as i32));
    matches!(column.kind, BlockKind::SoulSand | BlockKind::SoulSoil)
}

/// One tick on land or in the air.
fn land_tick(body: &mut Body, controls: &Controls, terrain: &impl Terrain, changes: &mut Changes) {
    let mut friction = AIR_FRICTION;
    // A swim ending out of the water accelerates as a walk, sprinting or not
    // (BDS 1.26.51, `surface_swim_d2_p45` tick 39: 0.0196 on z).
    let mut speed = if body.sprinting && !changes.stopped_swimming {
        AIR_SPEED_SPRINTING
    } else {
        AIR_SPEED
    };
    if body.on_ground {
        let ground = friction_block(body, terrain);
        friction *= ground.friction;
        let pull = if ground.kind == BlockKind::SoulSand && body.enchantments.soul_speed == 0 {
            ground.friction * SOUL_SAND_ACCELERATION * AIR_FRICTION
        } else {
            friction
        };
        speed = ground_acceleration(body.movement_speed, pull);
    }
    let climbing = climbable(body, terrain);
    let scaffolding = feet_block(body, terrain, 0).kind == BlockKind::Scaffolding;
    // The jump comes before the input's acceleration: a sprint jump's push
    // is added to the velocity first (a sprint jump on ice matches BDS only
    // this way).
    // In a crawl the first jump comes an input after the key (`crawl_jump`).
    let jumps = controls.jump && (body.jump_held || !body.crawling);
    if jumps && !climbing && !scaffolding && body.on_ground && body.jump_delay == 0 {
        let mut jump = JUMP_VELOCITY + JUMP_BOOST_STEP * f32::from(body.jump_boost);
        if on_honey(body, terrain) {
            jump *= HONEY_JUMP;
        }
        body.velocity[1] = body.velocity[1].max(jump);
        body.jump_delay = JUMP_DELAY;
        // A sprint stopping in this input stopped before the move: its jump
        // gets no push (BDS 1.26.51, `random_135`: the forward key let go
        // with the jump).
        if body.sprinting {
            let yaw = controls.yaw * 0.017_453_292;
            body.velocity[0] -= table_sin(yaw) * SPRINT_JUMP;
            body.velocity[2] += table_cos(yaw) * SPRINT_JUMP;
        }
        changes.jumped = true;
    }
    move_relative(body, controls, speed);
    if controls.jump && climbing {
        // The jump key climbs instead of jumping, also on the ground.
        body.velocity[1] = CLIMB_SPEED;
    }
    if climbing {
        // A climbable block holds the fall to 0.2 a tick, and a sneaking
        // climber in place.
        body.velocity[1] = body.velocity[1].max(-CLIMB_SPEED);
        if body.sneaking && body.velocity[1] < 0.0 {
            body.velocity[1] = 0.0;
        }
    }
    // In scaffolding the jump key climbs, and sneaking descends while the
    // block a block under the feet is scaffolding (also from standing on
    // top), 0.15 a tick either way; descending takes no gravity (BDS
    // 1.26.51, `scaffolding_climb`: 0.15 moved, then 0.0686 up after
    // gravity, -0.147 down after the drag alone; `scaffolding_sneak_down`).
    let mut descending = false;
    if scaffolding && controls.jump {
        body.velocity[1] = SCAFFOLDING_SPEED;
    } else if body.sneaking && feet_block(body, terrain, -1).kind == BlockKind::Scaffolding {
        body.velocity[1] = -SCAFFOLDING_SPEED;
        descending = true;
    }
    let meant = body.velocity;
    if body.sneaking && body.on_ground && body.velocity[1] <= 0.0 {
        avoid_edges(body, terrain);
    }
    let shortened = [0, 2].map(|axis| (axis, body.velocity[axis]));
    let before = body.velocity;
    let was_on_ground = body.on_ground;
    let stuck = stuck(terrain, &body.aabb(), body.weaving);
    if let Some(scale) = stuck {
        // A web or powder snow scales this move and stops the body after it.
        for (velocity, scale) in body.velocity.iter_mut().zip(scale) {
            *velocity *= scale;
        }
    }
    move_and_collide(body, terrain);
    for (axis, went) in shortened {
        // A move an edge cut short keeps its speed; one it stopped does not (BDS
        // 1.26.51, `sw_edge_3`: three steps of 0.012 at the edge from 0.162 each).
        if went != meant[axis] && body.velocity[axis] == went && went != 0.0 {
            body.velocity[axis] = meant[axis];
        }
    }
    if stuck.is_some() {
        body.velocity = [0.0; 3];
    }
    let ground = landing_block(body, terrain);
    // A bounce leaves gravity only the part of the tick after the impact.
    let mut gravity_left = GRAVITY;
    if body.vertical_collision {
        // A body that landed beside a block and stepped up onto it in the same
        // input ends higher than it started: it met the block at the start of
        // its fall (what BDS bounces such a step by is not measured).
        let fallen = (-body.velocity[1]).max(0.0);
        let lands = !was_on_ground && -before[1] >= MIN_BOUNCE && !controls.sneak;
        body.velocity[1] = match ground.kind.bounce().filter(|_| lands) {
            Some(keep) => {
                let bounce = Bounce::of(before[1], fallen, keep, GRAVITY);
                gravity_left = bounce.gravity_left;
                bounce.velocity
            }
            None => 0.0,
        };
    }
    if body.horizontal_collision && climbable(body, terrain) {
        // Pushing into a wall from a climbable block climbs, with no gravity
        // or drag this tick.
        body.velocity[1] = CLIMB_SPEED;
    } else if descending {
        body.velocity[1] *= VERTICAL_DRAG;
    } else if body.levitation > 0 {
        // Levitation replaces gravity: the vertical velocity moves a fifth of
        // the way to 0.05 a level each tick, rounded as 0.8 v + 0.01 a level
        // (the only form that gives BDS's bits on all eleven measured
        // ticks), then drags.
        let lift = LEVITATION_LIFT * f32::from(body.levitation);
        body.velocity[1] = (body.velocity[1] * 0.8 + lift) * VERTICAL_DRAG;
    } else {
        // Slow falling lightens gravity only while falling: a body at rest
        // in the air takes a full 0.08 first.
        let gravity = if body.slow_falling && body.velocity[1] < 0.0 {
            SLOW_FALLING_GRAVITY
        } else {
            gravity_left
        };
        body.velocity[1] = (body.velocity[1] - gravity) * VERTICAL_DRAG;
    }
    body.velocity[0] = damp(body.velocity[0], friction);
    body.velocity[2] = damp(body.velocity[2], friction);
    // Standing on slime or honey slows the horizontal velocity by the
    // vertical one after gravity (so 0.4 + 0.0784 x 0.2 on the ground).
    if body.on_ground
        && !body.sneaking
        && matches!(ground.kind, BlockKind::Slime | BlockKind::Honey)
    {
        let vertical = body.velocity[1].abs();
        if vertical < 0.1 {
            let slow = 0.4 + vertical * 0.2;
            body.velocity[0] *= slow;
            body.velocity[2] *= slow;
        }
    }
    honey_slide(body, terrain);
}

/// A bounce off slime or a bed. The fall started its tick at `velocity`
/// (negative) and moved `fallen` (at least 0) before the block stopped it, so it
/// hit the block at the time `t` of the tick where `fallen = |v| t + g t² / 2`
/// (gravity acting through the tick). The block sends the fall's speed back
/// up, kept by `keep`, and gravity acts only for the rest of the tick,
/// `g (1 - t)`, before the drag (BDS 1.26.51: every one of the 17 bed
/// landings of `bedfit_*`, `bed_drop_*` and `bed_bounce`, which keep 0.75 of
/// the speed, and the 13 slime landings of `slimefit_*` and `slimehold_*`,
/// which keep all of it; folding the remaining gravity into the bounce
/// (`k |v| + g t - g`) misses two of the 30, and every other `f32` order more).
/// It holds up to landings at 2.34 a tick, a fall of 60 blocks, under slow
/// falling, and across two blocks, where the one under the body's centre
/// decides (`fall_bed_*`, `fall_slime_*`, `slow_fall_*`, `mixed_*`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounce {
    /// The vertical velocity after the impact.
    velocity: f32,
    /// The gravity left for the rest of the tick.
    gravity_left: f32,
}

impl Bounce {
    /// Under `gravity`: [`GRAVITY`], or in water [`WATER_SINK`].
    fn of(velocity: f32, fallen: f32, keep: f32, gravity: f32) -> Self {
        let speed = -velocity;
        let impact = (velocity * velocity + 2.0 * gravity * fallen).sqrt();
        let t = (impact - speed) / gravity;
        Self {
            velocity: keep * speed,
            gravity_left: gravity * (1.0 - t),
        }
    }
}

/// The block `dy` blocks above the one the feet are in.
fn feet_block(body: &Body, terrain: &impl Terrain, dy: i32) -> Block {
    let [x, y, z] = body.feet.map(|v| v.floor() as i32);
    terrain.block([x, y + dy, z])
}

/// Beside a honey block's side the horizontal velocity is slowed to 0.4 of
/// itself after each move, and a fall slides down the side at most 0.12 a
/// tick (BDS 1.26.51: `honey_wall_slide`, -0.12 a tick from the first tick
/// the box reaches the block's cell, with the velocity after the tick -0.12
/// too; `random_a27`, walking into the side on blue ice, 0.36 of the move
/// kept a tick, the ice's 0.9 times 0.4; `random_a90`, sliding while moving
/// away, 0.4 and the air's 0.91). The body's box must reach the block's
/// cell, its centre be at least 0.4375 + half its width from the block's
/// centre on x or z, and its feet below the block's top less 1/16.
fn honey_slide(body: &mut Body, terrain: &impl Terrain) {
    let vy = body.velocity[1];
    let bb = body.aabb();
    let (min, max) = bb.block_range();
    let reach = 0.4375 + WIDTH / 2.0;
    // Every such block slows it, also two side by side (`random_344`).
    let mut beside = 0;
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                beside += i32::from(
                    terrain.block([x, y, z]).kind == BlockKind::Honey
                        && body.feet[1] <= y as f32 + 0.9375 - 1.0e-7
                        && ((x as f32 + 0.5 - body.feet[0]).abs() + 1.0e-7 > reach
                            || (z as f32 + 0.5 - body.feet[2]).abs() + 1.0e-7 > reach),
                );
            }
        }
    }
    if beside == 0 {
        return;
    }
    for _ in 0..beside {
        body.velocity[0] *= HONEY_BESIDE;
        body.velocity[2] *= HONEY_BESIDE;
    }
    if !body.on_ground && vy < -HONEY_SLIDE {
        body.velocity[1] = -HONEY_SLIDE;
    }
}

/// Collision boxes that depend on the body: a scaffolding top under a body
/// standing on it that does not sneak, and powder snow's 0.9 under a body
/// that has fallen more than 2.5 (BDS 1.26.51, `powder_snow_fall`: the
/// landing at the snow's 0.9, then sinking in).
fn body_boxes(body: &Body, terrain: &impl Terrain, area: &Aabb, out: &mut Vec<Aabb>) {
    let (min, max) = area.block_range();
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let top = match terrain.block([x, y, z]).kind {
                    BlockKind::Scaffolding if !body.sneaking => 1.0,
                    BlockKind::PowderSnow if body.fall_distance > POWDER_SNOW_LANDING => 0.9,
                    _ => continue,
                };
                let [fx, fy, fz] = [x, y, z].map(|v| v as f32);
                if body.feet[1] > fy + top - 2.0 * slack(fy + top) {
                    out.push(Aabb {
                        min: [fx, fy, fz],
                        max: [fx + 1.0, fy + top, fz + 1.0],
                    });
                }
            }
        }
    }
}

/// How a tick in water treats a sprinting swimmer.
#[derive(Debug, Clone, Copy)]
struct Swim {
    /// The pitch steers: swimming, and not in the tick the swim stops.
    steering: bool,
    /// A steering swimmer whose water is not deep holds at the surface, unless it
    /// looks down.
    holding: bool,
}

/// One tick in water: the swimmer's pitch, the jump's lift, 0.02
/// acceleration, drag 0.8 (0.9 for a sprinter, [`Swim`]) and a 0.005 sink
/// unless swimming.
fn water_tick(body: &mut Body, controls: &Controls, terrain: &impl Terrain, swim: Swim) {
    if swim.steering && !swim.holding && !controls.jump {
        // A swimmer heads where it looks ([`steer`]), wherever its water is
        // deep, also looking up out of it (BDS 1.26.51,
        // `surface_swim_d2_p15`: steered up to the surface until the water
        // 0.4 over the feet runs out).
        body.velocity[1] = steer(body.velocity[1], controls);
    }
    if controls.jump {
        body.velocity[1] += LIQUID_JUMP;
    }
    if swim.steering && swim.holding {
        // Held at the surface: no vertical move (BDS 1.26.51,
        // `surface_swim_d2_p30_l16`: the same height for nine inputs and a
        // corrected velocity of 0).
        body.velocity[1] = 0.0;
    }
    move_relative(body, controls, water_speed(body));
    let y = body.feet[1];
    let (fall, was_on_ground) = (body.velocity[1], body.on_ground);
    move_and_collide(body, terrain);
    let drag = water_drag(body);
    // A floor or ceiling the move hit stops it (BDS 1.26.51,
    // `water_climb_out` tick 20: a jumper landing on the bottom rises
    // 0.035 on its next jump, as from rest). Slime under water returns the fall, which
    // sinks only for the part of the tick after it (`fall_slime_under_water_2`,
    // `column_launch_*`).
    let mut sink = WATER_SINK;
    if body.vertical_collision {
        let fallen = (-body.velocity[1]).max(0.0);
        let lands = !was_on_ground && -fall >= MIN_BOUNCE && !controls.sneak;
        let bounce = landing_block(body, terrain).kind.bounce();
        body.velocity[1] = match bounce.filter(|_| lands) {
            Some(keep) => {
                let bounce = Bounce::of(fall, fallen, keep, WATER_SINK);
                sink = bounce.gravity_left;
                bounce.velocity
            }
            None => 0.0,
        };
    }
    body.velocity[0] *= drag;
    body.velocity[1] *= WATER_DRAG;
    body.velocity[2] *= drag;
    // A swimmer does not sink; a sprinter at the surface does, and so does a
    // swimmer in the tick its swim stops (BDS 1.26.51 `water_swim_deep`).
    if !swim.steering {
        body.velocity[1] -= sink;
    }
    climb_out_of_liquid(body, terrain, y);
}

/// The share of the way from water to land that depth strider takes `body` now: a
/// third a level, half of it off the ground.
fn strider(body: &Body) -> (f32, f32) {
    let level = body.enchantments.depth_strider.min(DEPTH_STRIDER_MAX);
    let footing = if body.on_ground { 1.0 } else { 0.5 };
    (f32::from(level), footing)
}

/// The acceleration of `body` in water, before its move: with depth strider nearer to
/// its walking speed (BDS 1.26.51, `ds_*`; of the orders to multiply in only this one
/// gives every first step's bits).
fn water_speed(body: &Body) -> f32 {
    let (level, footing) = strider(body);
    let more = (body.movement_speed - WATER_SPEED) * level / f32::from(DEPTH_STRIDER_MAX);
    WATER_SPEED + more * footing
}

/// The horizontal drag of `body` after its move in water. It is 0.9 while it swims
/// (also in the tick the swim stops, BDS 1.26.51 `water_swim_deep` tick 46) or sprints
/// at the surface (a sprint stops before the move: `water_surface_sprint` tick 36);
/// with depth strider nearer to the land's, by where the move left it
/// (`ds_into_water_*`: the landing on the floor already drags as there).
fn water_drag(body: &Body) -> f32 {
    let drag = if body.swimming || body.sprinting {
        WATER_DRAG_SPRINTING
    } else {
        WATER_DRAG
    };
    let (level, footing) = strider(body);
    drag + (BASE_GROUND_FRICTION - drag) * (level / f32::from(DEPTH_STRIDER_MAX) * footing)
}

/// One tick in lava: the jump key lifts 0.04 (on the ground too), the input
/// accelerates 0.02, then the velocity halves and a quarter of gravity
/// pulls (BDS 1.26.51, `lava_walk`: 0.0196 forward, 0.0098 after the drag,
/// -0.02 standing).
fn lava_tick(body: &mut Body, controls: &Controls, terrain: &impl Terrain) {
    if controls.jump {
        body.velocity[1] += LIQUID_JUMP;
    }
    move_relative(body, controls, LAVA_SPEED);
    let y = body.feet[1];
    move_and_collide(body, terrain);
    body.velocity = body.velocity.map(|v| v * LAVA_DRAG);
    body.velocity[1] -= GRAVITY / 4.0;
    climb_out_of_liquid(body, terrain, y);
}

/// Pushing into a wall from a liquid with room above lifts the body 0.3;
/// `y` is the feet's height before the move.
fn climb_out_of_liquid(body: &mut Body, terrain: &impl Terrain, y: f32) {
    if body.horizontal_collision {
        let probe = body.aabb().offset([
            body.velocity[0],
            body.velocity[1] + 0.6 - body.feet[1] + y,
            body.velocity[2],
        ]);
        if collisions(terrain, &probe).is_empty()
            && !any_block(terrain, &probe, |b| b.liquid.is_some())
        {
            body.velocity[1] = 0.3;
        }
    }
}

/// The yaw a look vector is taken at, for a body that last looked along `from`: the
/// way there from it, so past half a turn for the input that crosses it, and wrapped
/// from the next one on (BDS 1.26.51: a glide at 180.33 or 180.86 all along,
/// `glide_p4` and `glide_pm60`, moves as at -179.67 and -179.14 bit for bit; one that
/// turns from 180 to 225, `land_*`, as at 225, and then to 270 and 315 as at -90 and
/// -45). The walk and the sprint jump turn by the yaw as sent (`sprint_turn_jump`).
fn look_yaw(from: f32, yaw: f32) -> f32 {
    let yaw = half_turned(yaw);
    if yaw - from > 180.0 {
        yaw - 360.0
    } else if yaw - from < -180.0 {
        yaw + 360.0
    } else {
        yaw
    }
}

/// `degrees` wrapped, with half a turn left as 180.
fn half_turned(degrees: f32) -> f32 {
    match wrapped(degrees) {
        -180.0 => 180.0,
        degrees => degrees,
    }
}

/// Where the player looks at `yaw` ([`look_yaw`]) and `pitch`, from the sine table:
/// the yaw half a turn back and the pitch negated, in degrees times 0.017453292 (BDS
/// 1.26.51, `elytra_glide`: every corrected velocity bit for bit, the sideways
/// residue of table entry 32768 included).
fn look_vector(yaw: f32, pitch: f32) -> [f32; 3] {
    const DEGREES: f32 = 0.017_453_292;
    let heading = -yaw * DEGREES - std::f32::consts::PI;
    let (heading_cos, heading_sin) = (table_cos(heading), table_sin(heading));
    let pitch = -pitch * DEGREES;
    let (pitch_cos, pitch_sin) = (-table_cos(pitch), table_sin(pitch));
    [heading_sin * pitch_cos, pitch_sin, heading_cos * pitch_cos]
}

fn glide_tick(body: &mut Body, controls: &Controls, terrain: &impl Terrain) {
    let pitch = controls.pitch * (std::f32::consts::PI / 180.0);
    let pitch_cos = table_cos(pitch);
    let pitch_sin = table_sin(pitch);
    let look = look_vector(look_yaw(body.yaw, controls.yaw), controls.pitch);
    let v = &mut body.velocity;
    let horizontal_speed = (v[0] * v[0] + v[2] * v[2]).sqrt();
    let look_horizontal = (look[0] * look[0] + look[2] * look[2]).sqrt();
    let lift = pitch_cos * pitch_cos;
    // Gravity less the lift, rounded as `(0.75 c² - 1) × g` (fitted to BDS
    // 1.26.51 traces: of nine `f32` orderings only this one gives all 93
    // corrected velocities of the `glide_p*` and `elytra_glide*` scenarios,
    // and all 69 of the held-out `glide_h*` pitches; `-0.08 + 0.06 c²` misses
    // 14 of them by 1 to 5 ULP).
    v[1] -= (0.75 * lift - 1.0) * -GRAVITY;
    if v[1] < 0.0 && look_horizontal > 0.0 {
        let accel = v[1] * -0.1 * lift;
        v[1] += accel;
        v[0] += look[0] * accel / look_horizontal;
        v[2] += look[2] * accel / look_horizontal;
    }
    if pitch < 0.0 && look_horizontal > 0.0 {
        let accel = horizontal_speed * -pitch_sin * 0.04;
        v[1] += accel * 3.2;
        v[0] -= look[0] * accel / look_horizontal;
        v[2] -= look[2] * accel / look_horizontal;
    }
    if look_horizontal > 0.0 {
        v[0] += (look[0] / look_horizontal * horizontal_speed - v[0]) * 0.1;
        v[2] += (look[2] / look_horizontal * horizontal_speed - v[2]) * 0.1;
    }
    v[0] *= 0.99;
    v[1] *= 0.98;
    v[2] *= 0.99;
    move_and_collide(body, terrain);
    // The ground or a ceiling stops the glide's vertical velocity (BDS
    // 1.26.51, `glide_pm60`: 0 after the landing, not -0.55).
    if body.vertical_collision {
        body.velocity[1] = 0.0;
    }
}

/// Sneaking on the ground: shorten the move until the body would still
/// stand on something (0.025 in from its sides, 0.05 at a time).
fn avoid_edges(body: &mut Body, terrain: &impl Terrain) {
    const INSET: f32 = 0.025;
    const STEP: f32 = 0.05;
    let bb = body.aabb().inflate([-INSET, 0.0, -INSET]);
    let drop = -STEP_HEIGHT * 1.01;
    let unsupported = |dx: f32, dz: f32| -> bool {
        let probe = bb.offset([dx, drop, dz]);
        obstacles(terrain, bb.min[1], &probe).is_empty()
    };
    let shorten = |v: f32| {
        if v.abs() < STEP {
            0.0
        } else if v > 0.0 {
            v - STEP
        } else {
            v + STEP
        }
    };
    if !finite(body.velocity) {
        // Never short enough: [`step`] takes it back.
        return;
    }
    let [mut dx, _, mut dz] = cut_short(body.velocity);
    while dx != 0.0 && unsupported(dx, 0.0) {
        dx = shorten(dx);
    }
    while dz != 0.0 && unsupported(0.0, dz) {
        dz = shorten(dz);
    }
    while dx != 0.0 && dz != 0.0 && unsupported(dx, dz) {
        dx = shorten(dx);
        dz = shorten(dz);
    }
    body.velocity[0] = dx;
    body.velocity[2] = dz;
}

/// The farthest a body moves along an axis in one tick.
const FARTHEST: f32 = 32.0;
/// The most blocks one tick's move reads.
const MOST_SWEPT: f32 = 1024.0;
/// What a move that would read more is held to along each axis: ten blocks a side,
/// with the up to three the body is in or beside.
const FARTHEST_ASKEW: f32 = 7.0;

/// `velocity`, cut to a move that reads no more than [`MOST_SWEPT`] blocks: what is
/// in its way is looked for in the whole box around it, which grows with the cube
/// of the speed.
///
/// A limit of ours, and out of reach: the fastest BDS run moved 2.3 blocks a tick,
/// jump boost 255 leaps 26 up and speed 255 runs 15. Only the two at once are cut.
fn cut_short(velocity: [f32; 3]) -> [f32; 3] {
    let held = |to: f32| velocity.map(|v| v.clamp(-to, to));
    let straight = held(FARTHEST);
    if straight.iter().map(|v| v.abs() + 3.0).product::<f32>() <= MOST_SWEPT {
        straight
    } else {
        held(FARTHEST_ASKEW)
    }
}

/// Clip `velocity` against `boxes` on y, then x, then z from `bb`; returns
/// the moved box and the clipped velocity.
fn clip_all(bb: Aabb, velocity: [f32; 3], boxes: &[Aabb]) -> (Aabb, [f32; 3]) {
    let mut bb = bb;
    let mut out = [0.0f32; 3];
    for axis in [1, 0, 2] {
        let mut v = velocity[axis];
        for block in boxes {
            v = bb.clip(block, axis, v);
        }
        let mut d = [0.0; 3];
        d[axis] = v;
        bb = bb.offset(d);
        out[axis] = v;
    }
    (bb, out)
}

/// Move the body by its velocity, colliding with the world (and stepping up
/// to [`STEP_HEIGHT`] on the ground), and update its collision state.
fn move_and_collide(body: &mut Body, terrain: &impl Terrain) {
    let velocity = body.velocity;
    if !finite(velocity) {
        // [`step`] takes it back.
        return;
    }
    let velocity = cut_short(velocity);
    let start = body.aabb();
    let area = start.expand(velocity).inflate([1.0e-3; 3]);
    let feet = start.min[1];
    let mut boxes = obstacles(terrain, feet, &area);
    body_boxes(body, terrain, &area, &mut boxes);
    let (mut bb, mut moved) = clip_all(start, velocity, &boxes);
    let hit = |axis: usize, moved: &[f32; 3]| (velocity[axis] - moved[axis]).abs() >= 1.0e-5;
    let grounded = body.on_ground || (hit(1, &moved) && velocity[1] < 0.0);
    if grounded && (hit(0, &moved) || hit(2, &moved)) {
        let reach = start.expand([velocity[0], STEP_HEIGHT, velocity[2]]);
        let step_boxes: Vec<Aabb> = obstacles(terrain, feet, &reach.inflate([1.0e-3; 3]))
            .into_iter()
            .filter(|b| b.min[1] < start.max[1])
            .collect();
        let (up_bb, up) = clip_all(start, [0.0, STEP_HEIGHT, 0.0], &step_boxes);
        let (across_bb, across) = clip_all(up_bb, [velocity[0], 0.0, velocity[2]], &step_boxes);
        let (down_bb, down) = clip_all(across_bb, [0.0, -up[1], 0.0], &step_boxes);
        let stepped = [across[0], up[1] + down[1], across[2]];
        let blocked = obstacles(terrain, feet, &down_bb)
            .iter()
            .any(|b| b.intersects(&down_bb));
        if !blocked
            && moved[0] * moved[0] + moved[2] * moved[2]
                < stepped[0] * stepped[0] + stepped[2] * stepped[2]
        {
            bb = down_bb;
            moved = stepped;
        }
    }
    body.feet = bb.feet();
    body.swept = Some((bb, body.feet, body.pose()));
    let x_hit = hit(0, &moved);
    let y_hit = hit(1, &moved);
    let z_hit = hit(2, &moved);
    // A body that did not move vertically keeps its ground contact, except
    // under levitation (BDS 1.26.51 reports a levitating player off the
    // ground on its first input, before it has risen).
    body.on_ground = (y_hit && velocity[1] < 0.0)
        || (body.on_ground && !y_hit && velocity[1].abs() <= 1.0e-5 && body.levitation == 0);
    body.horizontal_collision = x_hit || z_hit;
    // Only a move the wall stopped entirely on the axes it hit (the box
    // already touched it): a move it only shortened keeps the sprint.
    let stopped = [x_hit, z_hit]
        .into_iter()
        .zip([moved[0], moved[2]])
        .all(|(hit, moved)| !hit || moved == 0.0);
    body.sprint_blocked =
        body.horizontal_collision && stopped && wall_stops_sprint(velocity, moved);
    body.vertical_collision = y_hit;
    body.velocity = moved;
    if x_hit {
        body.velocity[0] = 0.0;
    }
    if z_hit {
        body.velocity[2] = 0.0;
    }
}

/// Whether a move a wall stopped ends a sprint: the move it made turned more
/// than [`SPRINT_WALL_ANGLE`] away from the one it meant to make, on x and z
/// (BDS 1.26.51, `sw_ground_30`: sliding along a wall at yaw -30 turns the
/// move 38 degrees and keeps the sprint; `sw_ground_20`, 51 degrees, and
/// `sw_jump_30`, 45.5 degrees after a sprint jump into the wall, end it).
fn wall_stops_sprint(meant: [f32; 3], made: [f32; 3]) -> bool {
    let meant_sq = meant[0] * meant[0] + meant[2] * meant[2];
    let made_sq = made[0] * made[0] + made[2] * made[2];
    if meant_sq < 1.0e-7 {
        return false;
    }
    if made_sq < 1.0e-7 {
        return true;
    }
    let dot = meant[0] * made[0] + meant[2] * made[2];
    dot / (meant_sq * made_sq).sqrt() < cos(SPRINT_WALL_ANGLE)
}

/// Whether a body box at `bb` overlaps any block's collision box.
pub fn collides(terrain: &impl Terrain, bb: &Aabb) -> bool {
    collisions(terrain, bb).iter().any(|b| b.intersects(bb))
}
