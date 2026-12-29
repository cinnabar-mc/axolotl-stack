//! Per-entity-type physics parameters.

use bevy_ecs::prelude::*;
use unastar_rules::movement::BlockKind;

use super::{Age, ProjectileData};

/// When gravity is applied relative to the collision move and drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GravityStage {
    /// `v.y -= g; move(v); v *= drag` (items, falling blocks).
    BeforeMove,
    /// `move(v); v.y = (v.y - g) * drag` (living entities).
    AfterMove,
    /// `move(v); v *= drag; v.y -= g` (projectiles).
    AfterDrag,
}

/// Built-in motion rules that are not interchangeable box/gravity parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicsModel {
    Generic,
    /// Liquid motion and the measured low-speed four-tick cadence.
    Item,
    /// Experience orbs: water carries them as it does items; they lack the
    /// cadence.
    Orb,
    /// Falling blocks stop all motion on the landing tick.
    FallingBlock,
    /// Living mobs: liquid drag/gravity and support friction sampled just
    /// below the feet.
    Living,
}

/// Extra horizontal friction while standing on the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroundFriction {
    /// No extra friction on the ground.
    None,
    /// Multiply by the native `friction` of the supporting block
    /// (0.6 for most blocks, 0.98 for ice, 0.8 for slime).
    Block,
}

/// A set of the block families that slow a body moving in or on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlowingBlocks(u8);

impl SlowingBlocks {
    const fn bit(kind: BlockKind) -> u8 {
        match kind {
            BlockKind::Cobweb => 1,
            BlockKind::PowderSnow => 1 << 1,
            BlockKind::SweetBerryBush => 1 << 2,
            BlockKind::Honey => 1 << 3,
            BlockKind::Slime => 1 << 4,
            BlockKind::SoulSand => 1 << 5,
            _ => 0,
        }
    }

    /// Add `kind`; a family that slows nothing changes nothing.
    pub fn insert(&mut self, kind: BlockKind) {
        self.0 |= Self::bit(kind);
    }

    pub fn contains(self, kind: BlockKind) -> bool {
        self.0 & Self::bit(kind) != 0
    }
}

/// How a living body meets the blocks that carry, hold or slow it
/// (`entity::systems::physics::contact`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BlockTraits {
    /// `minecraft:can_climb`: it climbs ladders and vines.
    pub climbs: bool,
    /// `minecraft:block_climber`: a jump inside scaffolding climbs it.
    pub climbs_scaffolding: bool,
    /// `minecraft:can_stand_on_powder_snow`, or leather boots: powder snow
    /// carries it.
    pub stands_on_powder_snow: bool,
    /// `minecraft:block_movement_slowdown_immunity`.
    pub slowdown_immunity: SlowingBlocks,
    /// Lava carries it with its feet this far below the surface: a mob whose
    /// navigation walks in lava and whose `behavior.rise_to_liquid_level`
    /// keeps it there (the strider).
    pub lava_depth: Option<f64>,
    /// Water pulls it down though nothing does in the air: the vex (BDS 1.26.71:
    /// `v = 0.8 v - 0.02`, before `behavior.float`'s 0.04 up).
    pub sinks: bool,
}

impl BlockTraits {
    pub const NONE: Self = Self {
        climbs: false,
        climbs_scaffolding: false,
        stands_on_powder_snow: false,
        slowdown_immunity: SlowingBlocks(0),
        lava_depth: None,
        sinks: false,
    };
}

/// How a living body keeps its speed besides its drags (the sulfur cube's
/// `bounciness`, `friction_modifier` and `air_drag_modifier`).
///
/// Each modifier multiplies the share of its speed the body loses a tick, and
/// a body comes off a block it hits with `bounciness` of its speed: the twelve
/// filled sulfur cubes of BDS 1.26.71 to four digits, on grass, on ice and in
/// the air (`mob::tests::cubes_measured`).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MotionModifiers {
    pub friction: f64,
    pub air_drag: f64,
    pub bounciness: f64,
}

impl MotionModifiers {
    pub const NONE: Self = Self {
        friction: 1.0,
        air_drag: 1.0,
        bounciness: 0.0,
    };

    /// The share of its speed the body keeps where air leaves others `kept`.
    pub fn through_air(&self, kept: f64) -> f64 {
        scaled_loss(kept, self.air_drag)
    }

    /// The share of its speed the body keeps where ground leaves others
    /// `kept`.
    pub fn on_ground(&self, kept: f64) -> f64 {
        scaled_loss(kept, self.friction)
    }

    /// The speed after a block stopped a body that moved at `speed`: any
    /// share of it, however slow (BDS 1.26.71, into walls at 0.15 a tick).
    pub fn rebound(&self, speed: f64) -> f64 {
        if self.bounciness == 0.0 {
            0.0
        } else {
            -speed * self.bounciness
        }
    }

    /// The upward speed, before this tick's `gravity`, of a body that fell at
    /// `speed` onto ground `gap` below it. Only the rest of the tick after the
    /// impact slows it; too slow for that, it stays down, and so does one that
    /// falls no faster than one tick's `gravity`. BDS 1.26.71: 65 bounces of
    /// filled sulfur cubes to 0.0001; none came back from 0.050 a tick or less,
    /// all from 0.081 or more.
    pub fn bounce(&self, speed: f64, gap: f64, gravity: f64) -> f64 {
        if self.bounciness == 0.0 || speed <= gravity {
            return 0.0;
        }
        let spent = if gravity > 0.0 {
            // The time to fall `gap`, already at `speed` and still gaining.
            ((speed * speed + 2.0 * gravity * gap).sqrt() - speed) / gravity
        } else {
            gap / speed
        };
        let back = speed * self.bounciness;
        if back > gravity * (1.0 - spent) {
            back + gravity * spent
        } else {
            0.0
        }
    }
}

fn scaled_loss(kept: f64, modifier: f64) -> f64 {
    if modifier == 1.0 {
        kept
    } else {
        (1.0 - (1.0 - kept) * modifier).clamp(0.0, 1.0)
    }
}

/// See [`PhysicsBody::wing_flap_drag`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WingFlap {
    pub drag: f64,
    /// Only a body that already fell as the tick began is slowed: a chicken let
    /// go in the air falls its first tick like others, a blaze does not (BDS
    /// 1.26.51, `mobs/census.json`).
    pub once_falling: bool,
}

/// Physics body: collision box, gravity, drag and step-up for an entity.
///
/// Entities with `Position`, `Velocity`, `OnGround` and a `PhysicsBody` are
/// moved by [`crate::entity::systems::tick_physics`] against block collision
/// shapes. A body requires `Age` for per-actor item tick cadence. Players are
/// client-authoritative and do not carry a body.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(Age)]
pub struct PhysicsBody {
    pub model: PhysicsModel,
    /// Box width (x and z) in blocks.
    pub width: f64,
    /// Box height in blocks.
    pub height: f64,
    /// Vertical offset between the feet position and the position the
    /// Bedrock client expects on the wire for this entity type.
    pub network_y_offset: f64,
    /// Gravity subtracted from `v.y` every tick.
    pub gravity: f64,
    /// Ordering of gravity, move and drag.
    pub gravity_stage: GravityStage,
    /// Per-tick multiplier applied to `v.y`.
    pub vertical_drag: f64,
    /// Per-tick multiplier applied to `v.x`/`v.z`.
    pub horizontal_drag: f64,
    /// Extra horizontal friction on the ground.
    pub ground_friction: GroundFriction,
    /// Maximum height the entity steps up when walking into a block.
    pub step_height: f64,
    /// Native wing-flap vertical drag of a living body: while it travels
    /// through air (not water or lava) and its vertical velocity is negative
    /// after gravity and drag, that velocity is multiplied by `1 - drag`.
    pub wing_flap_drag: Option<WingFlap>,
    /// A living body that climbs the walls it walks into
    /// (`minecraft:navigation.climb`; see [`WallClimbing`]).
    pub wall_climber: bool,
    /// `minecraft:water_movement`'s `drag_factor`: the horizontal drag of a
    /// living body in water, in place of the native 0.8 (BDS 1.26.51: a
    /// polar bear knocked across water keeps 0.98 of its horizontal motion
    /// a tick while its vertical motion keeps 0.8).
    pub water_drag: Option<f64>,
    /// Whether the body collides with blocks. A living body without
    /// collision (`minecraft:physics` `has_collision: false`, the vex) moves
    /// its whole velocity through blocks and is never on the ground (BDS
    /// 1.26.51: a vex flew out of a closed glass room through its walls and
    /// ceiling, `sweep.py vex`).
    pub collides: bool,
    /// How a living body meets the blocks that carry, hold or slow it.
    pub blocks: BlockTraits,
    /// How it keeps its speed besides the drags above.
    pub motion: MotionModifiers,
}

impl PhysicsBody {
    /// Dropped item: measured 0.25 box and 0.125 wire offset, 0.04 pre-move
    /// gravity and 0.98 post-move drag. Native block friction also applies
    /// on the ground. Liquid response and low-speed cadence are recorded in
    /// `systems/testdata/bds-1.26.51-contact.json`.
    pub const ITEM: Self = Self {
        model: PhysicsModel::Item,
        width: 0.25,
        height: 0.25,
        network_y_offset: 0.125,
        gravity: 0.04,
        gravity_stage: GravityStage::BeforeMove,
        vertical_drag: 0.98,
        horizontal_drag: 0.98,
        ground_friction: GroundFriction::Block,
        step_height: 0.0,
        wing_flap_drag: None,
        wall_climber: false,
        water_drag: None,
        collides: true,
        blocks: BlockTraits::NONE,
        motion: MotionModifiers::NONE,
    };

    /// Falling block: measured 0.98 box, 0.49 wire offset, 0.04 pre-move
    /// gravity and 0.98 drag. A native post-impulse trace confirms that all
    /// velocity is zeroed on landing, not multiplied by an assumed friction.
    pub const FALLING_BLOCK: Self = Self {
        model: PhysicsModel::FallingBlock,
        width: 0.98,
        height: 0.98,
        network_y_offset: 0.49,
        gravity: 0.04,
        gravity_stage: GravityStage::BeforeMove,
        vertical_drag: 0.98,
        horizontal_drag: 0.98,
        ground_friction: GroundFriction::None,
        step_height: 0.0,
        wing_flap_drag: None,
        wall_climber: false,
        water_drag: None,
        collides: true,
        blocks: BlockTraits::NONE,
        motion: MotionModifiers::NONE,
    };

    /// Living mob: gravity 0.08 after the move, 0.98 vertical drag, 0.91
    /// horizontal air friction, block friction on the ground, the 0.5625
    /// block auto-step and the liquid rules of [`PhysicsModel::Living`].
    pub fn living(width: f64, height: f64) -> Self {
        use crate::entity::mob::constants::{
            LIVING_FRICTION_FACTOR, LIVING_GRAVITY, LIVING_VERTICAL_DRAG, MOB_STEP_HEIGHT,
        };
        Self {
            model: PhysicsModel::Living,
            width,
            height,
            network_y_offset: 0.0,
            gravity: LIVING_GRAVITY,
            gravity_stage: GravityStage::AfterMove,
            vertical_drag: LIVING_VERTICAL_DRAG,
            horizontal_drag: LIVING_FRICTION_FACTOR,
            ground_friction: GroundFriction::Block,
            step_height: MOB_STEP_HEIGHT,
            wing_flap_drag: None,
            wall_climber: false,
            water_drag: None,
            collides: true,
            blocks: BlockTraits::NONE,
            motion: MotionModifiers::NONE,
        }
    }

    /// Projectile using its configured gravity and drag.
    pub fn projectile(width: f64, height: f64, data: &ProjectileData) -> Self {
        Self {
            model: PhysicsModel::Generic,
            width,
            height,
            network_y_offset: 0.0,
            gravity: data.gravity,
            gravity_stage: GravityStage::AfterDrag,
            vertical_drag: 1.0 - data.drag,
            horizontal_drag: 1.0 - data.drag,
            ground_friction: GroundFriction::None,
            step_height: 0.0,
            wing_flap_drag: None,
            wall_climber: false,
            water_drag: None,
            collides: true,
            blocks: BlockTraits::NONE,
            motion: MotionModifiers::NONE,
        }
    }
}

/// A block in free fall (`minecraft:falling_block`).
///
/// Lands as `state` where it stops, or drops as an item when it cannot.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FallingBlock {
    /// Runtime ID of the falling block state.
    pub state: u32,
}

/// Whether a wall-climbing body ([`PhysicsBody::wall_climber`]) climbs: its
/// last move was blocked horizontally. The physics step writes it after each
/// move; a climbing body whose next move is blocked horizontally again leaves
/// that move rising at `CLIMB_SPEED` instead of falling. Mobs show it as the
/// `WALLCLIMBING` actor flag (BDS 1.26.51 spider captures).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WallClimbing(pub bool);

/// How far a living body has fallen, maintained by the physics step.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct FallDistance {
    /// Blocks fallen since the body last stopped descending.
    pub distance: f64,
    /// The distance fallen, on the tick the body touched the ground after a
    /// fall; `None` on every other tick.
    pub landed: Option<f64>,
}

impl FallDistance {
    /// The state after a move of `dy` blocks that ended `on_ground`, having
    /// travelled in `liquid`. Native rule: on the ground a positive distance
    /// lands and resets; in water it resets; airborne, a downward move adds
    /// to it and any other move resets it.
    pub fn after_move(
        self,
        dy: f64,
        on_ground: bool,
        liquid: Option<crate::registry::block::LiquidKind>,
    ) -> Self {
        if on_ground {
            return Self {
                distance: 0.0,
                landed: (self.distance > 0.0).then_some(self.distance),
            };
        }
        let distance = if liquid == Some(crate::registry::block::LiquidKind::Water) || dy >= 0.0 {
            0.0
        } else {
            self.distance - dy
        };
        Self {
            distance,
            landed: None,
        }
    }
}
