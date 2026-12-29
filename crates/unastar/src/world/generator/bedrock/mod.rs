//! Bedrock-style world generation from runtime BDS packs or baked 1.26.51 data.
//!
//! [`RuntimeBedrock`] shares the block adapter, random streams, scatter
//! samplers and template and ore placement with the optional generated path.
//! `bedrock-worldgen` includes the emitted modules for all three dimensions.
//!
//! # Measurement boundary
//!
//! **unmeasured: to confirm by BDS fixture** applies to per-chunk/feature RNG
//! seeding and draw order, coordinate/distribution semantics, built-in feature
//! geometry and selectors, JSON feature placement details, surface noise and
//! builder formulas, carver paths, jigsaw placement and processors. The data
//! schemas and emitted numeric identities are checked against local install
//! inputs; that does not establish runtime BDS parity. The codegen README lists
//! the measurement categories and the reference controls needed for each.

pub mod adapter;
#[cfg(feature = "bedrock-worldgen")]
mod biome_zoom;
pub mod runtime;
pub use runtime::{BdsSource, RuntimeBedrock};
#[cfg(not(feature = "bedrock-worldgen"))]
pub mod features {
    pub mod ore;
    pub mod structure_template;
}
#[cfg(feature = "bedrock-worldgen")]
pub mod builtin;
#[cfg(feature = "bedrock-worldgen")]
mod cells;
#[cfg(feature = "bedrock-worldgen")]
pub mod decorate;
#[cfg(feature = "bedrock-worldgen")]
mod end;
#[cfg(feature = "bedrock-worldgen")]
pub mod features;
#[cfg(feature = "bedrock-worldgen")]
mod generator;
#[cfg(feature = "bedrock-worldgen")]
mod geology;
#[cfg(feature = "bedrock-worldgen")]
mod java_view;
#[cfg(feature = "bedrock-worldgen")]
mod legacy_noise;
#[cfg(feature = "bedrock-worldgen")]
mod locate;
pub mod molang_noise;
#[cfg(feature = "bedrock-worldgen")]
mod nether;
#[cfg(feature = "bedrock-worldgen")]
mod nether_noise;
#[cfg(feature = "bedrock-worldgen")]
mod nether_ores;
#[cfg(feature = "bedrock-worldgen")]
mod overworld_carvers;
#[cfg(feature = "bedrock-worldgen")]
mod placement;
pub use crate::world::bedrock_random as rng;
pub mod scatter;
mod simplex;
#[cfg(feature = "bedrock-worldgen")]
pub mod structures;
#[cfg(feature = "bedrock-worldgen")]
pub mod surface;
pub mod world;

#[cfg(feature = "bedrock-worldgen")]
pub use end::BedrockEnd;
#[cfg(feature = "bedrock-worldgen")]
pub use generator::BedrockGenerator;
#[cfg(feature = "bedrock-worldgen")]
pub use nether::BedrockNether;

#[cfg(feature = "bedrock-worldgen")]
use std::sync::Arc;

#[cfg(feature = "bedrock-worldgen")]
use super::Generator;
use super::JavaDimension;

/// The Bedrock-style generator of `dimension`.
#[cfg(feature = "bedrock-worldgen")]
pub fn for_dimension(seed: i64, dimension: JavaDimension) -> Arc<dyn Generator> {
    match dimension {
        JavaDimension::Overworld => Arc::new(BedrockGenerator::new(seed)),
        JavaDimension::Nether => Arc::new(BedrockNether::new(seed)),
        JavaDimension::End => Arc::new(BedrockEnd::new(seed)),
    }
}

/// The world seed as BDS's random takes it: its low half. With it the End of the
/// seeds -7 and 8589934597 is BDS's but for 5 of 1.4 million blocks.
fn level_seed(seed: i64) -> u32 {
    seed as u32
}

/// What [`level_seed`] was in version 1 of the Bedrock-style Overworld, both halves
/// mixed. Worlds that began with it go on with it (decision 0154).
fn mixed_level_seed(seed: i64) -> u32 {
    seed as u32 ^ (seed >> 32) as u32
}

/// Output of `unastar_bedrock_codegen` for the local BDS install.
#[cfg(feature = "bedrock-worldgen")]
#[allow(
    clippy::all,
    clippy::pedantic,
    unused_parens,
    unused_braces,
    unreachable_code,
    non_upper_case_globals
)]
pub mod generated {
    include!(concat!(env!("OUT_DIR"), "/bedrock_worldgen.rs"));
}

/// BDS placement passes, in execution order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pass {
    Pregeneration,
    First,
    BeforeUnderground,
    Underground,
    AfterUnderground,
    BeforeSurface,
    Surface,
    AfterSurface,
    Final,
}

impl Pass {
    /// Every pass in execution order.
    pub const ALL: [Pass; 9] = [
        Pass::Pregeneration,
        Pass::First,
        Pass::BeforeUnderground,
        Pass::Underground,
        Pass::AfterUnderground,
        Pass::BeforeSurface,
        Pass::Surface,
        Pass::AfterSurface,
        Pass::Final,
    ];
}

/// A compiled feature rule (`generated::RULES`).
#[derive(Debug, Clone, Copy)]
pub struct RuleInfo {
    pub identifier: &'static str,
    /// Feature the rule places.
    pub places: &'static str,
    /// The one dimension whose biomes it runs in.
    pub dimension: JavaDimension,
    pub pass: Pass,
    /// Numeric ids of the biomes it runs in, as a bit mask (see [`BiomeSet`]).
    pub biomes: [u64; 4],
}

/// Where a biome lies in the climate noises (`generated::NETHER_CLIMATE`).
#[derive(Debug, Clone, Copy)]
pub struct ClimatePoint {
    /// Numeric biome id.
    pub biome: u16,
    pub temperature: f32,
    pub humidity: f32,
    /// Added to the biome's distance: the more, the rarer it is.
    pub weight: f32,
}

/// No compiled feature or rule has the requested identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownIdentifier;

impl std::fmt::Display for UnknownIdentifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no compiled feature or feature rule has this identifier")
    }
}

impl std::error::Error for UnknownIdentifier {}

/// Set of numeric biome ids (`< 256`) present in a chunk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BiomeSet([u64; 4]);

impl BiomeSet {
    #[inline]
    pub fn insert(&mut self, id: u16) {
        let id = id as usize;
        debug_assert!(id < 256, "biome id {id} outside the set");
        self.0[(id / 64) & 3] |= 1 << (id % 64);
    }

    #[inline]
    pub fn contains(&self, id: u16) -> bool {
        let id = id as usize;
        id < 256 && self.0[id / 64] >> (id % 64) & 1 == 1
    }

    /// `true` when any id is in both sets (compiled rule masks use this).
    #[inline]
    pub fn intersects(&self, mask: &[u64; 4]) -> bool {
        (self.0[0] & mask[0])
            | (self.0[1] & mask[1])
            | (self.0[2] & mask[2])
            | (self.0[3] & mask[3])
            != 0
    }

    pub fn is_empty(&self) -> bool {
        self.0 == [0; 4]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biome_set_masks() {
        let mut set = BiomeSet::default();
        assert!(set.is_empty());
        set.insert(1);
        set.insert(192);
        assert!(set.contains(192) && !set.contains(2));
        assert!(set.intersects(&[0b10, 0, 0, 0]));
        assert!(set.intersects(&[0, 0, 0, 1]));
        assert!(!set.intersects(&[0b100, 0, 0, 0]));
    }
}
