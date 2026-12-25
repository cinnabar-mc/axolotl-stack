//! Block light and brightness, for gameplay. Clients light their own world;
//! nothing here is sent to them.
//!
//! [`brightness`] is the light at a position: the brighter of the sky light
//! after the time of day darkened it ([`super::clock`]) and the block light.
//! [`sky_light`] is the sky light before that, also what comes in from the side
//! (`sky.rs`), and [`block_light`] the block light alone.
//!
//! Block light is worked out when somebody asks. The first read near a
//! sub-chunk lights it, and the light is stored; each loaded chunk logs the
//! cells whose emission or dampening changed (`writes.rs`), and the next read
//! within reach of such a cell follows the change first (`field.rs`). So a
//! read always answers for the blocks as they are, a write only logs itself,
//! and chunks nobody reads the light of cost nothing. Decision 0076 says why.
//!
//! What a block does to light is measured for every block state
//! ([`unastar_data::light`]). How light spreads is not measured on BDS 1.26.51
//! yet; these rules are ours (`world.lighting` in `docs/parity` lists them as
//! provisional):
//!
//! - light entering a cell loses the cell's dampening, at least 1;
//! - a cell with a block and a liquid emits and dampens by the larger of the
//!   two values;
//! - an emitter that lets no light in (glowstone, lava) is as bright as it
//!   emits inside;
//! - chunks that are not loaded give no light, and take the light they gave
//!   with them when they unload.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use parking_lot::Mutex;

use super::chunk::Chunk;
use super::clock::{SKY_LIGHT_MAX, sky_brightness_with_darken, sky_darken};
use super::ecs::{ChunkData, ChunkManager};
use crate::ecs::resources::TickCounter;

mod field;
pub(crate) mod sky;
mod writes;

pub use field::LightField;
pub(crate) use writes::LightLog;

/// The brightest light.
pub const MAX_LIGHT: u8 = SKY_LIGHT_MAX;

/// Ticks between two runs of [`forget_unloaded_columns`].
const FORGET_INTERVAL_TICKS: u64 = 20;

/// The loaded chunks a [`LightField`] reads, by chunk coordinates.
pub trait LoadedChunks {
    fn chunk(&self, column: (i32, i32)) -> Option<&Chunk>;
}

impl LoadedChunks for World {
    fn chunk(&self, (x, z): (i32, i32)) -> Option<&Chunk> {
        let entity = self.get_resource::<ChunkManager>()?.get_by_coords(x, z)?;
        Some(&self.get::<ChunkData>(entity)?.inner)
    }
}

impl LoadedChunks for HashMap<(i32, i32), ChunkData> {
    fn chunk(&self, column: (i32, i32)) -> Option<&Chunk> {
        Some(&self.get(&column)?.inner)
    }
}

/// The light of the world. Reading it settles pending changes, so it is behind
/// locks: readers only have the world to read from.
#[derive(Resource, Default)]
pub struct WorldLight {
    blocks: Mutex<LightField>,
    sky: Mutex<sky::SkyLight>,
}

impl WorldLight {
    /// [`LightField::cells_visited`], and the cells searched for sky light.
    pub fn cells_visited(&self) -> u64 {
        self.blocks.lock().cells_visited() + self.sky.lock().visited
    }
}

/// Block light at `pos`: 0 above and below the world and in chunks that are
/// not loaded.
pub fn block_light(world: &World, pos: IVec3) -> u8 {
    let light = world.resource::<WorldLight>();
    light.blocks.lock().level(world, pos)
}

/// Sky light at `pos` in the open day, from above and from the side: 0 below the
/// world, in chunks that are not loaded and in a dimension without a sky.
pub fn sky_light(world: &World, pos: IVec3) -> u8 {
    if !crate::dimension::rules(world).sky {
        return 0;
    }
    let light = world.resource::<WorldLight>();
    light.sky.lock().level(world, pos)
}

/// The light at `pos` (0..=15) at the current time of day.
pub fn brightness(world: &World, pos: IVec3) -> u8 {
    brightness_with_darken(world, pos, sky_darken(world))
}

/// [`brightness`] with an explicit darkening of the sky instead of the time of
/// day's.
pub fn brightness_with_darken(world: &World, pos: IVec3, darken: u8) -> u8 {
    let sky = sky_brightness_with_darken(world, pos, darken);
    if sky >= MAX_LIGHT {
        return sky;
    }
    let sideways = sky_light(world, pos).saturating_sub(darken);
    sky.max(sideways).max(block_light(world, pos))
}

/// System: free the light of unloaded chunks now and then. Reads do not
/// depend on it.
pub fn forget_unloaded_columns(world: &World) {
    if world
        .resource::<TickCounter>()
        .current
        .is_multiple_of(FORGET_INTERVAL_TICKS)
    {
        let light = world.resource::<WorldLight>();
        light.blocks.lock().forget_unloaded(world);
        light.sky.lock().forget_unloaded(world);
    }
}

#[cfg(test)]
mod sky_tests;
#[cfg(test)]
mod tests;
