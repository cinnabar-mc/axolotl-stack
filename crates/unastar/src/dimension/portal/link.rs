//! Where a portal leads (Q5).
//!
//! The *ideal point* is the player's place, scaled: x and z divided by 8 into
//! the Nether and cut towards zero, times 8 out of it, the height as it is. The
//! nearest lit portal within [`RANGE`] blocks of it on x and on z is the other
//! side; without one, BDS builds one near it.
//!
//! BDS's own choice of the place to build was matched in 46 of 81 cases by the
//! rule here, and nearly in the others. Which of the two outer rows the frame
//! takes is not measured. Without any room it builds [`force`]d.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::records::{Portal, PortalRecords};
use super::{Axis, BLOCKS, Frame, fill, is_portal};
use crate::dimension::{Dimension, NETHER_SCALE};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::systems::BlockSource;
use crate::server::game::blocks::{replace_block, set_block};
use crate::server::game::types::ServerConfigResource;
use crate::world::WorldBounds;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};

/// How far from the ideal point a portal is looked for, on x and on z.
const RANGE: i32 = 128;
/// How far from the ideal point one is built.
const BUILD_RANGE: i32 = 16;
/// The columns beyond [`BUILD_RANGE`] a frame and the room for it may need.
const MARGIN: i32 = 2;
/// Of several portals the nearest wins, measured from this far above the feet:
/// 25 blocks above beats 20 below and 26 does not (3.0 to 3.5 fit).
const MEASURED_ABOVE_FEET: f64 = 2.0 * PLAYER_EYE_HEIGHT;
/// Farther out no portal is looked for or built.
const EDGE: i32 = 29_999_000;
/// Where there is no room for a portal, its lowest cells are this far above the
/// feet, held between the two heights below: 70 and, measured in the Nether,
/// 118, taken as 10 below the top of any dimension.
const FORCED_ABOVE_FEET: i32 = 3;
const LOWEST_FORCED: i32 = 70;
const BELOW_TOP: i32 = 10;

/// How a player went into a portal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Passage {
    pub feet: DVec3,
    pub axis: Axis,
    /// How much of the portal's width was west or north of it: 0 to 1.
    pub share: f64,
    pub yaw: f32,
    pub pitch: f32,
}

/// Where it comes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exit {
    pub feet: DVec3,
    pub yaw: f32,
    /// What `ChangeDimension` says instead: the middle of the portal's nearest
    /// cell, or the ideal point at eye height when the portal is new.
    pub announced: DVec3,
}

/// The ideal point of `feet` in the dimension `to`, inside of its bounds.
fn ideal(world: &World, to: Dimension, feet: DVec3) -> DVec3 {
    let scale = f64::from(NETHER_SCALE);
    let (x, z) = match to {
        Dimension::Nether => ((feet.x / scale).trunc(), (feet.z / scale).trunc()),
        _ => (feet.x * scale, feet.z * scale),
    };
    let bounds = world
        .get_resource::<ServerConfigResource>()
        .and_then(|config| config.0.world.beside(to))
        .map(|config| config.bounds);
    // Room for the search, in blocks; a smaller world gets its middle.
    let room = BUILD_RANGE + MARGIN;
    let within = |value: f64, min: i32, max: i32| {
        let min = min.saturating_mul(16).saturating_add(room);
        let max = max.saturating_mul(16).saturating_add(15 - room);
        if min > max {
            f64::from(min.midpoint(max))
        } else {
            value.clamp(f64::from(min), f64::from(max))
        }
    };
    let (x, z) = match bounds {
        Some(WorldBounds::Radius { radius_chunks }) => {
            let radius = i32::try_from(radius_chunks).unwrap_or(i32::MAX);
            (within(x, -radius, radius), within(z, -radius, radius))
        }
        Some(WorldBounds::Rect {
            min_x,
            max_x,
            min_z,
            max_z,
        }) => (within(x, min_x, max_x), within(z, min_z, max_z)),
        Some(WorldBounds::Infinite) | None => (x, z),
    };
    let edge = f64::from(EDGE);
    DVec3::new(x.clamp(-edge, edge), feet.y, z.clamp(-edge, edge))
}

/// The portal of `to` a player arrives at whose ideal point is `ideal`.
fn nearest(world: &World, to: Dimension, ideal: DVec3) -> Option<Portal> {
    let block = ideal.floor().as_ivec3();
    let from = block.as_dvec3().with_y(ideal.y + MEASURED_ABOVE_FEET - 0.5);
    let mut best: Option<(f64, Portal)> = None;
    for portal in world.get_resource::<PortalRecords>()?.iter() {
        let cell = portal.nearest_cell(block);
        let away = (cell - block).abs();
        if portal.dimension != to || away.x > RANGE || away.z > RANGE {
            continue;
        }
        let distance = cell.as_dvec3().distance_squared(from);
        // At the same distance the one lit first stays.
        if best.is_none_or(|(least, _)| distance < least) {
            best = Some((distance, *portal));
        }
    }
    best.map(|(_, portal)| portal)
}

/// Whether going through as `passage` says would build a portal in `to`.
pub fn builds(world: &World, to: Dimension, passage: &Passage) -> bool {
    nearest(world, to, ideal(world, to, passage.feet)).is_none()
}

/// A block of each column of `to` the arrival depends on: at most 16.
pub fn columns(world: &World, to: Dimension, passage: &Passage) -> Vec<IVec3> {
    let ideal = ideal(world, to, passage.feet);
    let (low, high) = match nearest(world, to, ideal) {
        Some(portal) => {
            let last = portal.corner + portal.axis.along() * (portal.width - 1);
            (portal.corner, last)
        }
        None => {
            let reach = IVec3::new(BUILD_RANGE + MARGIN, 0, BUILD_RANGE + MARGIN);
            let block = ideal.floor().as_ivec3();
            (block - reach, block + reach)
        }
    };
    let columns = (low.x >> 4..=high.x >> 4)
        .flat_map(|x| (low.z >> 4..=high.z >> 4).map(move |z| IVec3::new(x << 4, 0, z << 4)));
    columns.collect()
}

/// Whether the current dimension is ready for the arrival, with the
/// [`columns`] in memory. A portal that is gone although its record is there
/// loses it, and the next tick asks for another place.
pub fn ready(world: &mut World, passage: &Passage) -> bool {
    let to = Dimension::of(world);
    let Some(portal) = nearest(world, to, ideal(world, to, passage.feet)) else {
        return true;
    };
    if world.block_at(portal.corner).is_some_and(is_portal) {
        return true;
    }
    tracing::warn!(
        ?portal,
        "A recorded portal is not there; dropping its record"
    );
    world
        .resource_mut::<PortalRecords>()
        .remove(|known| *known == portal);
    false
}

/// Where the player comes out in the current dimension, whose portal is built
/// if there is none.
pub fn come_out(world: &mut World, passage: &Passage) -> Exit {
    let to = Dimension::of(world);
    let ideal = ideal(world, to, passage.feet);
    let (portal, announced) = match nearest(world, to, ideal) {
        Some(portal) => {
            let cell = portal.nearest_cell(ideal.floor().as_ivec3());
            (portal, cell.as_dvec3() + DVec3::splat(0.5))
        }
        None => (build(world, ideal), ideal + DVec3::Y * PLAYER_EYE_HEIGHT),
    };
    let along = portal.axis.along().as_dvec3();
    let across = portal.axis.across().as_dvec3();
    let turn = if portal.axis == passage.axis {
        0.0
    } else {
        90.0
    };
    Exit {
        feet: portal.corner.as_dvec3()
            + along * (passage.share * f64::from(portal.width))
            + across * 0.5,
        yaw: wrapped(passage.yaw + turn),
        announced,
    }
}

/// `yaw` in -180 to 180 degrees.
fn wrapped(yaw: f32) -> f32 {
    let turned = (yaw + 180.0).rem_euclid(360.0) - 180.0;
    if turned == -180.0 && yaw > 0.0 {
        180.0
    } else {
        turned
    }
}

/// Builds a portal of 2 by 3 near `ideal`, all 14 blocks of its frame.
fn build(world: &mut World, ideal: DVec3) -> Portal {
    let block = ideal.floor().as_ivec3();
    let (corner, axis) = Room::read(world, block).spot(block).unwrap_or_else(|| {
        let corner = force(world, block);
        (corner, Axis::Z)
    });
    let frame = Frame {
        axis,
        corner,
        width: 2,
        height: 3,
        portals: 0,
    };
    for along in -1..=frame.width {
        for up in -1..=frame.height {
            let edge = along < 0 || along == frame.width || up < 0 || up == frame.height;
            if edge {
                let cell = corner + axis.along() * along + IVec3::Y * up;
                replace_block(world, cell, BLOCKS.obsidian);
            }
        }
    }
    fill(world, &frame);
    Portal {
        dimension: Dimension::of(world),
        corner,
        axis,
        width: frame.width,
    }
}

/// Makes room for a portal along z at `ideal` itself, as BDS does where it
/// finds none, and gives its corner: its 6 cells empty, beside its two lowest
/// inner blocks a block of obsidian on either side with 3 of air above it, and
/// netherrack around that row where nothing is.
fn force(world: &mut World, ideal: IVec3) -> IVec3 {
    let range = world.build_range();
    let lowest = LOWEST_FORCED.max(range.start + 1);
    let highest = lowest.max(range.end - BELOW_TOP);
    let y = ideal.y.saturating_add(FORCED_ABOVE_FEET);
    let corner = ideal.with_y(y.clamp(lowest, highest));
    let floor = corner - IVec3::Y;
    for (side, along) in [-1, 0, 1]
        .into_iter()
        .flat_map(|side| [(side, 0), (side, 1)])
    {
        let step = floor + IVec3::new(side, 0, along);
        replace_block(world, step, BLOCKS.obsidian);
        for up in 1..=3 {
            replace_block(world, step + IVec3::Y * up, *AIR);
        }
    }
    for side in [-1, 1] {
        for (x, z) in [(side, -1), (side, 2), (2 * side, 0), (2 * side, 1)] {
            let edge = floor + IVec3::new(x, 0, z);
            if world.block_at(edge) == Some(*AIR) {
                set_block(world, edge, BLOCKS.netherrack, false);
            }
        }
    }
    corner
}

/// What the search for a place to build needs to know of a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Air,
    Solid,
    Other,
}

/// The blocks around an ideal point, read once.
struct Room {
    min: IVec3,
    /// Their number on x (and z), and on y.
    side: i32,
    height: i32,
    kinds: Vec<Kind>,
}

impl Room {
    fn read(world: &World, middle: IVec3) -> Self {
        let reach = BUILD_RANGE + MARGIN;
        let range = world.build_range();
        let min = IVec3::new(middle.x - reach, range.start, middle.z - reach);
        let (side, height) = (2 * reach + 1, range.end - range.start);
        let manager = world.resource::<ChunkManager>();
        let registry = world.registry();
        let mut kinds = Vec::with_capacity((side * side * height) as usize);
        for x in min.x..min.x + side {
            for z in min.z..min.z + side {
                let (cx, cz) = world_to_chunk_coords(x, z);
                let chunk = manager
                    .get_by_coords(cx, cz)
                    .and_then(|chunk| world.get::<ChunkData>(chunk));
                let mut last = (*AIR, Kind::Air);
                for y in range.clone() {
                    let Some(chunk) = chunk else {
                        kinds.push(Kind::Other);
                        continue;
                    };
                    let state = chunk
                        .inner
                        .get_block((x & 15) as u8, y as i16, (z & 15) as u8);
                    if state != last.0 {
                        let entry = registry.get_by_runtime_id(state);
                        let solid = entry.is_some_and(|entry| entry.data.blocks_motion);
                        last = (state, if solid { Kind::Solid } else { Kind::Other });
                        if state == *AIR {
                            last.1 = Kind::Air;
                        }
                    }
                    kinds.push(last.1);
                }
            }
        }
        Self {
            min,
            side,
            height,
            kinds,
        }
    }

    fn is(&self, pos: IVec3, kind: Kind) -> bool {
        let at = pos - self.min;
        let sideways = 0..self.side;
        sideways.contains(&at.x)
            && sideways.contains(&at.z)
            && (0..self.height).contains(&at.y)
            && self.kinds[((at.x * self.side + at.z) * self.height + at.y) as usize] == kind
    }

    /// The corner and axis of the portal nearest to `ideal` that has a floor
    /// and 4 blocks of air, 4 wide and 3 deep; else 4 wide and 1 deep.
    fn spot(&self, ideal: IVec3) -> Option<(IVec3, Axis)> {
        self.spot_with(ideal, &[-1, 0, 1])
            .or_else(|| self.spot_with(ideal, &[0]))
    }

    /// The distance is that of the middle row; the frame stands on the first of
    /// `rows`.
    fn spot_with(&self, ideal: IVec3, rows: &[i32]) -> Option<(IVec3, Axis)> {
        let mut best: Option<(i32, IVec3, Axis)> = None;
        for x in -BUILD_RANGE..=BUILD_RANGE {
            for z in -BUILD_RANGE..=BUILD_RANGE {
                for y in (self.min.y + 1..self.min.y + self.height).rev() {
                    let at = IVec3::new(ideal.x + x, y, ideal.z + z);
                    let distance = (at - ideal).length_squared();
                    if best.is_some_and(|(least, ..)| distance >= least)
                        || !self.is(at, Kind::Air)
                        || !self.is(at - IVec3::Y, Kind::Solid)
                    {
                        continue;
                    }
                    // Along each axis both ways, as the portal lies to one
                    // side of the middle.
                    let ways = [(Axis::X, 1), (Axis::Z, 1), (Axis::X, -1), (Axis::Z, -1)];
                    let fits = ways.into_iter().find(|&(axis, way)| {
                        rows.iter().all(|row| {
                            (-1..=2).all(|along| {
                                let foot =
                                    at + axis.along() * (along * way) + axis.across() * (row * way);
                                self.is(foot - IVec3::Y, Kind::Solid)
                                    && (0..4).all(|up| self.is(foot + IVec3::Y * up, Kind::Air))
                            })
                        })
                    });
                    if let Some((axis, way)) = fits {
                        let foot = at + axis.across() * (rows[0] * way);
                        let corner = foot + axis.along() * way.min(0);
                        best = Some((distance, corner, axis));
                    }
                }
            }
        }
        best.map(|(_, corner, axis)| (corner, axis))
    }
}
