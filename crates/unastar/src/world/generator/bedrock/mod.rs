//! Bedrock-style world generation targeting BDS 1.26.51.
//!
//! The vanilla data (feature rules, features, biome surface parameters) is
//! read from a local BDS install at build time and compiled to Rust by
//! `unastar_bedrock_codegen` (see `crates/unastar/build.rs`); `generated`
//! includes that output. This module holds the runtime the compiled code calls:
//!
//! - [`world`]: block access ([`world::BlockWorld`]) and the decoration
//!   context ([`world::Ctx`]);
//! - [`rng`]: Bedrock's MT19937 random;
//! - [`scatter`]: coordinate distributions of rules and scatter features;
//! - [`features`]: algorithms of the JSON feature types (ore, tree, ...);
//! - [`builtin`]: BDS built-in features (no JSON definition), registered under
//!   their identifiers;
//! - [`surface`]: Bedrock surface builders parameterised by biome data;
//! - [`structures`]: data-driven jigsaw structures (assembly, placement,
//!   terrain adaptation, processors) and the template tables shared with the
//!   template-based features;
//! - [`adapter`]: Bedrock block queries over the shared 3x3 decoration region;
//! - `java_view`: Java's features and structures on Bedrock blocks, for what
//!   the packs leave to the engine in the Nether;
//! - [`decorate`]: per-chunk seeding and the pass driver.
//!
//! [`for_dimension`] picks the generator: [`BedrockGenerator`] for the
//! Overworld, [`BedrockNether`], and for the End the Java-style generator. The
//! packs have one End biome without a rule, all of Java's End biomes map to it,
//! and Java's surface and features are what there is.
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
pub mod builtin;
pub mod decorate;
pub mod features;
mod generator;
mod geology;
mod java_view;
mod legacy_noise;
pub mod molang_noise;
mod nether;
pub use crate::world::bedrock_random as rng;
pub mod scatter;
mod simplex;
pub mod structures;
pub mod surface;
pub mod world;

pub use generator::BedrockGenerator;
pub use nether::BedrockNether;

use std::sync::Arc;

use unastar_noise::structures::template_data::TEMPLATES_EMBEDDED;

use super::{Generator, JavaDimension, JavaGenerationOptions, JavaGenerator};

/// The Bedrock-style generator of `dimension`.
pub fn for_dimension(seed: i64, dimension: JavaDimension) -> Arc<dyn Generator> {
    match dimension {
        JavaDimension::Overworld => Arc::new(BedrockGenerator::new(seed)),
        JavaDimension::Nether => Arc::new(BedrockNether::new(seed)),
        JavaDimension::End => Arc::new(JavaGenerator::with_options(
            seed,
            JavaGenerationOptions {
                dimension,
                // End cities are built from Java's templates.
                generate_structures: TEMPLATES_EMBEDDED,
                biome_features: true,
            },
        )),
    }
}

/// Output of `unastar_bedrock_codegen` for the local BDS install.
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
    /// Temperature, humidity, continents, erosion, depth, weirdness and the
    /// biome's own distance, in ten-thousandths, as the shared noise core
    /// orders a climate.
    pub parameters: [i64; 7],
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
