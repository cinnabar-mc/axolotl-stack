//! What a dimension's world is like.

use std::ops::Range;

use bevy_ecs::prelude::{Resource, World};

use super::Dimension;
use crate::world::Chunk;

/// Blocks of the Overworld to a block of the Nether, on x and z (BDS 1.26.51:
/// portals and `/execute in`, `docs/research/dimensions-bds-1.26.51.md`, Q5 and
/// Q16).
pub const NETHER_SCALE: i32 = 8;

/// The rules of a world's dimension.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct DimensionRules {
    /// The heights blocks can be at.
    pub build: Range<i32>,
}

impl DimensionRules {
    /// The rules of `dimension`: 384 blocks from y -64 in the Overworld, 128
    /// from y 0 in the Nether and 256 from y 0 in the End, the sections BDS
    /// 1.26.51 saves (`tests/fixtures/bds_1_26_51_subchunks.json`).
    pub fn vanilla(dimension: Dimension) -> Self {
        let build = match dimension {
            Dimension::Overworld => -64..320,
            Dimension::Nether => 0..128,
            Dimension::TheEnd => 0..256,
        };
        Self { build }
    }

    /// The rules of the only dimension of a server. Such servers had the
    /// Overworld's height in every dimension, and their worlds have blocks
    /// there.
    pub fn alone() -> Self {
        Self {
            build: Chunk::STORAGE,
        }
    }
}

/// The heights blocks can be at in `world`.
pub fn build_range(world: &World) -> Range<i32> {
    world
        .get_resource::<DimensionRules>()
        .map_or(Chunk::STORAGE, |rules| rules.build.clone())
}
