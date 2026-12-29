//! What the blocks a living body is in, on or beside do to its motion.
//!
//! The rules are the player's, which BDS 1.26.51 confirmed bit for bit
//! (`unastar_rules::movement`): the same packs give players and mobs
//! `minecraft:can_climb` and `minecraft:block_climber`, and no capture has a
//! mob in one of these blocks. The tests move a mob's body and the player's
//! simulation side by side. Blocks are classified by the same table
//! (`unastar_data::motion`).
//!
//! - A cobweb, a sweet berry bush or powder snow at the feet scales the move
//!   and stops the body after it ([`BlockContact::hold`]), unless
//!   `minecraft:block_movement_slowdown_immunity` names the block.
//! - A climbing body falls at most [`CLIMB_SPEED`] in a ladder or vines and
//!   rises at that speed when its move is blocked horizontally there
//!   (`step_living`).
//! - Scaffolding carries a body standing on it, and powder snow one that
//!   stands on it by its traits or lands on it after a long fall
//!   ([`standing_boxes`]). So does lava a body that walks on it, with the feet
//!   a little below the surface ([`BlockTraits::lava_depth`]).
//! - Slime and honey underfoot and a honey block's side slow the horizontal
//!   motion ([`slow_by_sticky_blocks`]); soul sand gives less grip
//!   ([`acceleration_friction`]) and honey a lower jump ([`jump_scale`]).

use bevy_ecs::prelude::Component;
use glam::{DVec3, IVec3};
use unastar_rules::movement::BlockKind;

use super::{BlockSource, liquid_at, living_block_friction};
use crate::entity::components::{BlockTraits, PhysicsBody, SlowingBlocks};
use crate::entity::mob::constants::{
    COBWEB_HOLD, FRICTION_SAMPLE_DEPTH, HONEY_JUMP, HONEY_SIDE_KEEP, HONEY_SLIDE_SPEED,
    POWDER_SNOW_HOLD, POWDER_SNOW_LANDING_FALL, POWDER_SNOW_LANDING_TOP, SOUL_SAND_ACCELERATION,
    STICKY_GROUND_KEEP, STICKY_GROUND_MAX_VERTICAL, STICKY_GROUND_VERTICAL, SWEET_BERRY_HOLD,
    SWEET_BERRY_MIN_MOVE,
};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind, StateValue};
use crate::registry::collision::Aabb;

/// How far a body's feet may be below a top it still stands on.
const TOP_TOLERANCE: f64 = 1.0e-5;
/// A box overlapping a cell by no more than this only touches it.
const TOUCH: f64 = 1.0e-7;
/// The state property of a sweet berry bush's age; a new bush (0) has no
/// thorns.
const BUSH_GROWTH: &str = "growth";
/// The state property of a campfire that does not burn.
const PUT_OUT: &str = "extinguished";

/// The blocks a mob's body was in when its last move started. The physics
/// step writes it, for a rider the step onto its seat
/// (`entity::riding::seats`); `mob::environment` hurts and freezes by it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockContact {
    pub cobweb: bool,
    /// Powder snow anywhere in the box.
    pub powder_snow: bool,
    /// Powder snow is the block the feet are in.
    pub feet_in_powder_snow: bool,
    pub sweet_berry_bush: bool,
    /// One of the bushes has grown thorns.
    pub thorns: bool,
    /// The feet are in a ladder or vines.
    pub climbable: bool,
    /// The feet are in scaffolding.
    pub scaffolding: bool,
    /// The move took the body across a bush with thorns.
    pub pricked: bool,
    pub cactus: bool,
    pub wither_rose: bool,
    /// A campfire that burns.
    pub campfire: bool,
    pub soul_campfire: bool,
}

/// The movement family of the block at `pos` (`Air` when not loaded).
fn kind_at(blocks: &impl BlockSource, pos: IVec3) -> BlockKind {
    blocks.block_at(pos).map_or(BlockKind::Air, |state| {
        unastar_data::motion::block(state).kind
    })
}

/// Every cell from `min` to `max`, inclusive.
fn cells(min: IVec3, max: IVec3) -> impl Iterator<Item = IVec3> {
    (min.y..=max.y).flat_map(move |y| {
        (min.x..=max.x).flat_map(move |x| (min.z..=max.z).map(move |z| IVec3::new(x, y, z)))
    })
}

impl BlockContact {
    /// The blocks a body with box `aabb` is in: those its box overlaps, not
    /// those it only touches.
    pub fn of(blocks: &impl BlockSource, aabb: Aabb) -> Self {
        let feet = kind_at(blocks, aabb.feet().floor().as_ivec3());
        let mut contact = Self {
            feet_in_powder_snow: feet == BlockKind::PowderSnow,
            climbable: feet == BlockKind::Climbable,
            scaffolding: feet == BlockKind::Scaffolding,
            ..Self::default()
        };
        let min = (aabb.min + DVec3::splat(TOUCH)).floor().as_ivec3();
        let max = (aabb.max - DVec3::splat(TOUCH)).floor().as_ivec3();
        for pos in cells(min, max) {
            let Some(state) = blocks.block_at(pos) else {
                continue;
            };
            match unastar_data::motion::block(state).kind {
                BlockKind::Cobweb => contact.cobweb = true,
                BlockKind::PowderSnow => contact.powder_snow = true,
                BlockKind::SweetBerryBush => {
                    contact.sweet_berry_bush = true;
                    contact.thorns |= blocks
                        .registry()
                        .get_by_runtime_id(state)
                        .and_then(|entry| entry.state_value(state, BUSH_GROWTH))
                        .is_some_and(|growth| growth != StateValue::Int(0));
                }
                BlockKind::Air => {}
                _ => contact.touch(blocks.registry(), state),
            }
        }
        contact
    }

    /// The body is in a block of state `state` that does nothing to its move.
    fn touch(&mut self, registry: &BlockRegistry, state: u32) {
        let burns = || {
            registry
                .get_by_runtime_id(state)
                .and_then(|entry| entry.state_value(state, PUT_OUT))
                != Some(StateValue::Byte(1))
        };
        match registry.block_id(state) {
            Some(BlockId::CACTUS) => self.cactus = true,
            Some(BlockId::WITHER_ROSE) => self.wither_rose = true,
            Some(BlockId::CAMPFIRE) => self.campfire |= burns(),
            Some(BlockId::SOUL_CAMPFIRE) => self.soul_campfire |= burns(),
            _ => {}
        }
    }

    /// The share of its velocity a body keeps in the block that holds it.
    pub fn hold(&self, immunity: SlowingBlocks) -> Option<DVec3> {
        [
            (
                self.feet_in_powder_snow,
                BlockKind::PowderSnow,
                POWDER_SNOW_HOLD,
            ),
            (self.cobweb, BlockKind::Cobweb, COBWEB_HOLD),
            (
                self.sweet_berry_bush,
                BlockKind::SweetBerryBush,
                SWEET_BERRY_HOLD,
            ),
        ]
        .into_iter()
        .find(|&(inside, kind, _)| inside && !immunity.contains(kind))
        .map(|(_, _, hold)| DVec3::from_array(hold))
    }

    /// Whether a body that moves by `moved` in these blocks is hurt by thorns.
    pub fn pricks(&self, moved: DVec3) -> bool {
        self.thorns && moved.x.abs().max(moved.z.abs()) >= SWEET_BERRY_MIN_MOVE
    }

    /// Whether these blocks break a fall: those that hold the body, and the
    /// ones it climbs. Measured for a player in powder snow (BDS 1.26.51);
    /// provisional for the others (Minecraft Wiki "Damage").
    pub fn breaks_fall(&self, traits: &BlockTraits) -> bool {
        self.hold(traits.slowdown_immunity).is_some()
            || self.scaffolding
            || (self.climbable && traits.climbs)
    }
}

/// Whether the feet are in a ladder or vines.
pub(super) fn feet_in_climbable(blocks: &impl BlockSource, feet: DVec3) -> bool {
    kind_at(blocks, feet.floor().as_ivec3()) == BlockKind::Climbable
}

/// Cells looked at above one of a liquid's for its surface: a limit on work.
const LIQUID_COLUMN: i32 = 16;

/// The open surface of a liquid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Surface {
    pub kind: LiquidKind,
    /// The topmost cell of the liquid.
    pub cell: IVec3,
    /// From the floor of that cell up to the surface.
    pub height: f64,
}

impl Surface {
    /// Where the feet of a body `depth` below the surface are; `None` when
    /// the liquid is too shallow for that.
    pub fn feet(&self, depth: f64) -> Option<f64> {
        (self.height > depth).then(|| f64::from(self.cell.y) + self.height - depth)
    }
}

/// The surface of the liquid in `cell` when nothing of it is in the cell
/// above.
fn open_surface(blocks: &impl BlockSource, cell: IVec3) -> Option<Surface> {
    let liquid = liquid_at(blocks, cell)?;
    let above = liquid_at(blocks, cell + IVec3::Y);
    if above.is_some_and(|above| above.kind == liquid.kind) {
        return None;
    }
    Some(Surface {
        kind: liquid.kind,
        cell,
        height: if liquid.depth >= 8 {
            1.0
        } else {
            1.0 - f64::from(liquid.depth) / 9.0
        },
    })
}

/// The surface above `cell`, a cell of that liquid.
pub(crate) fn surface_above(blocks: &impl BlockSource, cell: IVec3) -> Option<Surface> {
    let kind = liquid_at(blocks, cell)?.kind;
    (0..=LIQUID_COLUMN)
        .find_map(|up| open_surface(blocks, cell + IVec3::Y * up))
        .filter(|surface| surface.kind == kind)
}

/// Where lava carries the feet of `body` in the column of `cell`, a cell of
/// that lava.
pub(crate) fn lava_feet(blocks: &impl BlockSource, body: &PhysicsBody, cell: IVec3) -> Option<f64> {
    let depth = body.blocks.lava_depth?;
    surface_above(blocks, cell)
        .filter(|surface| surface.kind == LiquidKind::Lava)?
        .feet(depth)
}

/// The height in its cell `pos` at which block state `state` carries `body`
/// although it has no collision shape: scaffolding every body, powder snow
/// one that stands on it, lava one that walks on it.
pub(crate) fn standing_top(
    blocks: &impl BlockSource,
    pos: IVec3,
    state: u32,
    body: &PhysicsBody,
) -> Option<f64> {
    match unastar_data::motion::block(state).kind {
        BlockKind::Scaffolding => Some(1.0),
        BlockKind::PowderSnow if body.blocks.stands_on_powder_snow => Some(1.0),
        _ => {
            let depth = body.blocks.lava_depth?;
            open_surface(blocks, pos)
                .filter(|surface| surface.kind == LiquidKind::Lava)?
                .feet(depth)
                .map(|feet| feet - f64::from(pos.y))
        }
    }
}

/// Whether lava carries `body` at `feet`: it breaks the body's fall.
/// Provisional: that a strider dropped on lava is unhurt.
pub(super) fn lands_on_lava(blocks: &impl BlockSource, body: &PhysicsBody, feet: DVec3) -> bool {
    body.blocks.lava_depth.is_some()
        && liquid_at(blocks, feet.floor().as_ivec3())
            .is_some_and(|liquid| liquid.kind == LiquidKind::Lava)
}

/// The boxes that carry a body whose feet are above their top at `feet_y`,
/// having `fallen` so far.
pub(super) fn standing_boxes(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    feet_y: f64,
    fallen: f64,
    area: Aabb,
    out: &mut Vec<Aabb>,
) {
    let min = area.min.floor().as_ivec3();
    let max = area.max.floor().as_ivec3();
    for pos in cells(min, max.with_y(max.y.min(feet_y.floor() as i32))) {
        let Some(state) = blocks.block_at(pos) else {
            continue;
        };
        let landing = || {
            (fallen > POWDER_SNOW_LANDING_FALL
                && unastar_data::motion::block(state).kind == BlockKind::PowderSnow)
                .then_some(POWDER_SNOW_LANDING_TOP)
        };
        let Some(top) = standing_top(blocks, pos, state, body).or_else(landing) else {
            continue;
        };
        let origin = pos.as_dvec3();
        if feet_y > origin.y + top - TOP_TOLERANCE {
            out.push(Aabb::new(origin, origin + DVec3::new(1.0, top, 1.0)));
        }
    }
}

/// The share of its velocity an item in a cobweb keeps.
pub(super) fn cobweb_hold(blocks: &impl BlockSource, aabb: Aabb) -> Option<DVec3> {
    let min = (aabb.min + DVec3::splat(TOUCH)).floor().as_ivec3();
    let max = (aabb.max - DVec3::splat(TOUCH)).floor().as_ivec3();
    cells(min, max)
        .any(|pos| kind_at(blocks, pos) == BlockKind::Cobweb)
        .then(|| DVec3::from_array(COBWEB_HOLD))
}

/// The block that a body standing with its feet at `feet` stands on.
fn ground(blocks: &impl BlockSource, feet: DVec3) -> BlockKind {
    kind_at(blocks, (feet - DVec3::Y * 0.2).floor().as_ivec3())
}

/// The slowest fall onto slime that bounces, a player's (BDS 1.26.51,
/// `unastar_rules::movement`).
const MIN_BOUNCE: f64 = 0.080_000_12;

/// Whether slime sends a living body that fell onto it at `velocity` back up,
/// as fast as it came: measured on players, taken to hold for mobs.
pub(super) fn bounces(blocks: &impl BlockSource, feet: DVec3, velocity: f64) -> bool {
    velocity < -MIN_BOUNCE && ground(blocks, feet) == BlockKind::Slime
}

/// The share of its speed an item on honey keeps a tick (public reference).
pub(super) const HONEY_ITEM_KEEP: f64 = 0.4;

pub(super) fn on_honey(blocks: &impl BlockSource, feet: DVec3) -> bool {
    ground(blocks, feet) == BlockKind::Honey
}

/// Slow a body that ended its move at `feet` by the slime or honey it stands
/// on, and by the side of a honey block it is beside.
pub(super) fn slow_by_sticky_blocks(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    feet: DVec3,
    on_ground: bool,
    velocity: &mut DVec3,
) {
    let immunity = body.blocks.slowdown_immunity;
    if on_ground {
        let below = |y: f64| kind_at(blocks, DVec3::new(feet.x, y, feet.z).floor().as_ivec3());
        let ground = match below(feet.y - 0.2) {
            BlockKind::Air => below(feet.y.floor() - 1.0),
            kind => kind,
        };
        let vertical = velocity.y.abs();
        if matches!(ground, BlockKind::Slime | BlockKind::Honey)
            && !immunity.contains(ground)
            && vertical < STICKY_GROUND_MAX_VERTICAL
        {
            let keep = STICKY_GROUND_KEEP + vertical * STICKY_GROUND_VERTICAL;
            velocity.x *= keep;
            velocity.z *= keep;
        }
    }
    if immunity.contains(BlockKind::Honey) {
        return;
    }
    let beside = beside_honey(blocks, body, feet);
    if beside == 0 {
        return;
    }
    // Each block slows it once more, as measured for a player (provisional for mobs).
    for _ in 0..beside {
        velocity.x *= HONEY_SIDE_KEEP;
        velocity.z *= HONEY_SIDE_KEEP;
    }
    if !on_ground {
        velocity.y = velocity.y.max(-HONEY_SLIDE_SPEED);
    }
}

/// Whether the body touches the side of a honey block: its box reaches the
/// block's cell, its centre is off the block's by at least the block's half
/// width (0.4375) and its own on x or z, and its feet are below the block's
/// top less 1/16.
fn beside_honey(blocks: &impl BlockSource, body: &PhysicsBody, feet: DVec3) -> usize {
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    let reach = 0.4375 + body.width / 2.0;
    let (min, max) = (aabb.min.floor().as_ivec3(), aabb.max.floor().as_ivec3());
    let beside = |pos: &IVec3| {
        let centre = pos.as_dvec3() + DVec3::splat(0.5);
        kind_at(blocks, *pos) == BlockKind::Honey
            && feet.y <= f64::from(pos.y) + 0.9375 - TOUCH
            && ((centre.x - feet.x).abs() + TOUCH > reach
                || (centre.z - feet.z).abs() + TOUCH > reach)
    };
    cells(min, max).filter(beside).count()
}

/// The block friction a mob at `feet` accelerates by: the support block's
/// ([`living_block_friction`]), higher on soul sand.
pub fn acceleration_friction(blocks: &impl BlockSource, body: &PhysicsBody, feet: DVec3) -> f64 {
    let support = DVec3::new(feet.x, feet.y - FRICTION_SAMPLE_DEPTH, feet.z);
    let friction = living_block_friction(blocks, feet);
    if kind_at(blocks, support.floor().as_ivec3()) == BlockKind::SoulSand
        && !body.blocks.slowdown_immunity.contains(BlockKind::SoulSand)
    {
        friction * SOUL_SAND_ACCELERATION
    } else {
        friction
    }
}

/// The share of its jump a mob at `feet` gets: less from honey, the block
/// the feet are in or rest on.
pub fn jump_scale(blocks: &impl BlockSource, feet: DVec3) -> f64 {
    let cell = feet.floor().as_ivec3();
    let honey = kind_at(blocks, cell) == BlockKind::Honey
        || (feet.y == feet.y.floor() && kind_at(blocks, cell - IVec3::Y) == BlockKind::Honey);
    if honey { HONEY_JUMP } else { 1.0 }
}

#[cfg(test)]
mod tests;
