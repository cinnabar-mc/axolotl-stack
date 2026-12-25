//! How boats move: they float on the liquids of their `minecraft:buoyant`,
//! slide on what they lie on, and fall.
//!
//! Measured (BDS 1.26.51, `mob/net/testdata/bds-1.26.51-replication.json`):
//! a boat moves, then its fall gains 0.04 and keeps 0.98 of it; four blocks
//! do not break it. How a player rows it is `unastar_rules::boat`, with the
//! share of its speed water and each block leave it; how deep it floats is
//! from `unastar-data/data/measured/technical/boats.json`. Provisional: how
//! an empty boat slows down, how fast water lifts one, and that flowing water
//! carries one no player is in as it carries a dropped item. Waves are
//! missing: BDS's boats bob by about 0.035, ours lie still.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_rules::boat::{Course, Keys};

use super::push::Nearby;
use super::steer::{self, Paddles, SteerReports};
use super::{GRAVITY, Vehicle, driver};
use crate::entity::components::{OnGround, PhysicsBody, Position, Rotation, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::BuoyantConfig;
use crate::entity::mob::components::vehicle::{OutOfControl, Stackable};
use crate::entity::riding::place::facing;
use crate::entity::systems::physics::{
    LayeredBlocks, cell_liquid, liquid_current, move_aabb_among,
};
use crate::registry::collision::Aabb;

/// Share of its vertical speed a boat keeps in the air (measured).
pub(crate) const AIR_DRAG: f64 = 0.98;
/// Shares of its speed a boat keeps on water (measured) and in the air
/// (provisional).
const WATER_GLIDE: f64 = 0.9;
const AIR_GLIDE: f64 = 0.9;
/// The upward push of the water on a boat wholly in it, and the share of its
/// vertical speed water leaves it. Provisional.
const LIFT: f64 = 0.04 / 0.65;
const WATER_DRAG: f64 = 0.75;
/// How far under the surface the lift ends, so that a boat rests with its
/// feet 0.42 under it, the middle of the 0.38 to 0.45 BDS's bob between.
const WATERLINE: f64 = 0.124_25;
/// How far the row animation advances a tick. Provisional.
const ROW_STEP: f32 = std::f32::consts::PI / 8.0;

/// The direction a boat with this yaw is steered in. Its seats are along its
/// own x axis, the driver's ahead of the passenger's, and turn their riders
/// by -90 degrees (its vanilla definition).
pub(crate) fn bow(yaw: f32) -> DVec3 {
    facing(yaw - 90.0)
}

/// What a boat is and what holds it up, apart from its motion.
pub(super) struct Hull<'a> {
    pub width: f64,
    pub height: f64,
    pub buoyant: Option<&'a BuoyantConfig>,
    /// Boats it rests on and stops at (`minecraft:is_stackable`).
    pub others: &'a [Aabb],
}

/// Where a boat is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Motion {
    pub feet: DVec3,
    pub velocity: DVec3,
    pub yaw: f32,
    pub on_ground: bool,
}

/// What a boat lies in or on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Medium {
    /// The height of the liquid it floats on.
    pub surface: Option<f64>,
    /// In any liquid, whether it floats there or not.
    pub wet: bool,
    /// The share of its horizontal speed it keeps.
    pub glide: f64,
}

impl Hull<'_> {
    pub fn aabb(&self, feet: DVec3) -> Aabb {
        Aabb::from_feet(feet, self.width, self.height)
    }

    /// What a boat at `feet` lies in or on.
    pub fn medium(&self, blocks: &impl LayeredBlocks, feet: DVec3, on_ground: bool) -> Medium {
        let aabb = self.aabb(feet);
        let (min, max) = (aabb.min.floor().as_ivec3(), aabb.max.floor().as_ivec3());
        let mut surface: Option<f64> = None;
        let mut wet = false;
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let Some(liquid) = cell_liquid(blocks, IVec3::new(x, y, z)) else {
                        continue;
                    };
                    let falling = liquid.depth >= 8;
                    let level = if falling {
                        1.0
                    } else {
                        1.0 - f64::from(liquid.depth) / 9.0
                    };
                    let top = f64::from(y) + level;
                    if top <= feet.y {
                        continue;
                    }
                    wet = true;
                    // Every block of a waterfall has a surface; floating on
                    // them would carry a boat up it.
                    if !falling && self.buoyant.is_some_and(|it| it.floats_on(liquid.kind)) {
                        surface = Some(surface.map_or(top, |other| other.max(top)));
                    }
                }
            }
        }
        let glide = if surface.is_some() || wet {
            WATER_GLIDE
        } else if on_ground {
            slipperiest(blocks, &aabb)
        } else {
            AIR_GLIDE
        };
        Medium {
            surface,
            wet,
            glide,
        }
    }

    /// The vertical speed after a tick that ended at `feet` with `speed`.
    pub fn sink(&self, blocks: &impl LayeredBlocks, feet: DVec3, speed: f64) -> f64 {
        let medium = self.medium(blocks, feet, false);
        match (medium.surface, self.buoyant) {
            (Some(surface), Some(buoyant)) => {
                let under = ((surface - WATERLINE - feet.y) / self.height).clamp(0.0, 1.0);
                let gravity = if buoyant.gravity { GRAVITY } else { 0.0 };
                (speed - gravity + under * LIFT * buoyant.base_buoyancy) * WATER_DRAG
            }
            _ if medium.wet => (speed - GRAVITY) * WATER_DRAG,
            _ => (speed - GRAVITY) * AIR_DRAG,
        }
    }

    /// Move by `by`, stopping at blocks and other boats: the motion after it,
    /// with `velocity` still the one it moved at, and the way it went.
    pub fn slide(&self, blocks: &impl LayeredBlocks, from: Motion, by: DVec3) -> (Motion, DVec3) {
        let moved = move_aabb_among(blocks, self.aabb(from.feet), by, self.others);
        let mut to = Motion {
            feet: moved.aabb.feet(),
            velocity: by,
            on_ground: moved.on_ground,
            ..from
        };
        for axis in 0..3 {
            if moved.moved[axis] != by[axis] {
                to.velocity[axis] = 0.0;
            }
        }
        (to, moved.moved)
    }

    /// One input of a rowed boat that turns by `turning` degrees: its motion
    /// and its turning after it.
    pub fn row(
        &self,
        blocks: &impl LayeredBlocks,
        from: Motion,
        turning: f64,
        keys: Keys,
        stroke: bool,
    ) -> (Motion, f64) {
        let drag = self.medium(blocks, from.feet, from.on_ground).glide;
        let mut course = Course {
            velocity: [from.velocity.x, from.velocity.z],
            yaw: f64::from(from.yaw),
            turning,
        };
        course.row(drag, keys, stroke);
        let [x, z] = course.velocity;
        let mut across = DVec3::new(x, 0.0, z);
        if keys == Keys::NONE && across.length_squared() < STILL * STILL {
            across = DVec3::ZERO;
        }
        let mut from = from;
        if course.turning.abs() < STILL {
            course.turning = 0.0;
        } else {
            from.yaw = course.yaw.rem_euclid(360.0) as f32;
        }
        let to = self.go(blocks, from, across);
        (to, course.turning)
    }

    /// One tick of a boat nobody rows.
    pub fn drift(&self, blocks: &impl LayeredBlocks, from: Motion) -> Motion {
        let glide = self.medium(blocks, from.feet, from.on_ground).glide;
        let across = DVec3::new(
            settle(from.velocity.x * glide),
            0.0,
            settle(from.velocity.z * glide),
        );
        self.go(blocks, from, across)
    }

    /// Go `across` while it falls or floats as it did.
    fn go(&self, blocks: &impl LayeredBlocks, from: Motion, across: DVec3) -> Motion {
        let (mut to, _) = self.slide(blocks, from, across.with_y(from.velocity.y));
        to.velocity.y = self.sink(blocks, to.feet, to.velocity.y);
        to
    }
}

/// Blocks or degrees an input under which a boat is at rest.
const STILL: f64 = 1.0e-5;

/// A crawl too slow to see is none.
fn settle(speed: f64) -> f64 {
    if speed.abs() < 1.0e-4 { 0.0 } else { speed }
}

/// The friction of the most slippery block under `aabb`.
fn slipperiest(blocks: &impl LayeredBlocks, aabb: &Aabb) -> f64 {
    let (min, max) = (aabb.min.floor().as_ivec3(), aabb.max.floor().as_ivec3());
    let below = (aabb.min.y - 0.1).floor() as i32;
    let mut most: Option<f64> = None;
    for x in min.x..=max.x {
        for z in min.z..=max.z {
            let friction = blocks
                .block_at(IVec3::new(x, below, z))
                .filter(|state| *state != *crate::world::chunk::blocks::AIR)
                .and_then(|state| blocks.registry().get_by_runtime_id(state))
                .map(|block| f64::from(block.data.friction));
            most = most.into_iter().chain(friction).reduce(f64::max);
        }
    }
    most.unwrap_or(crate::entity::mob::constants::DEFAULT_BLOCK_FRICTION)
}

/// One tick of `boat`: by what the player at its paddles reports, else by
/// itself.
pub(super) fn tick(world: &mut World, boat: Entity, reports: &mut SteerReports, nearby: &Nearby) {
    let (Some(feet), Some(velocity), Some(yaw), Some(on_ground), Some(body), Some(state)) = (
        world.get::<Position>(boat).map(|position| position.0),
        world.get::<Velocity>(boat).map(|velocity| velocity.0),
        world.get::<Rotation>(boat).map(|rotation| rotation.yaw),
        world.get::<OnGround>(boat).map(|ground| ground.0),
        world.get::<PhysicsBody>(boat).copied(),
        world.get::<Vehicle>(boat),
    ) else {
        return;
    };
    let mut helm = state.helm;
    let drag_down = state.drag_down;
    let mut from = Motion {
        feet,
        velocity,
        yaw,
        on_ground,
    };
    let buoyant = world.get::<BuoyantConfig>(boat).cloned();
    if buoyant.is_none() {
        // Once: it is noted again only with a new component.
        from.velocity.y -= drag_down;
    }
    let others = if world.get::<Stackable>(boat).is_some() {
        nearby.stackable(world, boat, &Aabb::from_feet(feet, body.width, body.height))
    } else {
        Vec::new()
    };
    let hull = Hull {
        width: body.width,
        height: body.height,
        buoyant: buoyant.as_ref(),
        others: &others,
    };
    let driver = driver(world, boat);
    let reports = driver
        .and_then(|player| reports.0.remove(&player))
        .unwrap_or_default();
    let steered = steer::Steered {
        id: crate::entity::mob::ai::wire_actor_id(world, boat),
        offset: body.network_y_offset,
        has_driver: driver.is_some(),
        adrift: world.get::<OutOfControl>(boat).is_some(),
    };
    // The formula of a rowed boat is BDS's on still water; what a current adds
    // to it is not measured, so its driver's client is not contradicted.
    if driver.is_none() && hull.medium(&*world, feet, on_ground).surface.is_some() {
        from.velocity += liquid_current(&*world, hull.aabb(feet)).with_y(0.0);
    }
    let turn = steer::take(&*world, &hull, from, &mut helm, &reports, &steered);
    if let Some(player) = driver {
        steer::send_corrections(world, player, &turn.corrections);
    }
    let to = turn.motion;
    let mut boat = world.entity_mut(boat);
    if let Some(mut position) = boat.get_mut::<Position>()
        && position.0 != to.feet
    {
        position.0 = to.feet;
    }
    if let Some(mut current) = boat.get_mut::<Velocity>()
        && current.0 != to.velocity
    {
        current.0 = to.velocity;
    }
    if let Some(mut rotation) = boat.get_mut::<Rotation>()
        && rotation.yaw != to.yaw
    {
        rotation.yaw = to.yaw;
    }
    if let Some(mut ground) = boat.get_mut::<OnGround>()
        && ground.0 != to.on_ground
    {
        ground.0 = to.on_ground;
    }
    if let Some(mut data) = boat.get_mut::<EntityMetadata>() {
        row(&mut data, &mut helm.row, turn.paddles);
    }
    if let Some(mut state) = boat.get_mut::<Vehicle>() {
        state.helm = helm;
        state.drag_down = buoyant.as_ref().map_or(0.0, |buoyant| buoyant.drag_down);
        state.pilot = driver.filter(|_| turn.predicted);
    }
}

/// The paddles' row time, which viewers see them move by; 0 at rest.
fn row(data: &mut EntityMetadata, time: &mut [f32; 2], paddles: Paddles) {
    for (time, moving) in time.iter_mut().zip([paddles.left, paddles.right]) {
        *time = if moving { *time + ROW_STEP } else { 0.0 };
    }
    data.set_float(ids::ROW_TIME_LEFT, time[0]);
    data.set_float(ids::ROW_TIME_RIGHT, time[1]);
}
