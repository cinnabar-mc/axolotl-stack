//! Java-style decoration: data model, evaluators and feature implementations
//! the generated placed-feature code calls.
//!
//! Layout:
//! - [`java_blocks`] (generated): the pinned Java 1.21.11 block registry, block
//!   tags as bitsets, per-state solid/sturdy flags;
//! - [`blocks`], [`values`], [`random`], [`noise`]: Java value types;
//! - [`eval`]: the [`FeatureWorld`] trait the generator runtime implements
//!   over its 3x3 decoration region, plus predicate/provider evaluators;
//! - [`config`]: static feature configurations;
//! - [`kinds`]: one module per Java feature type, generic over `FeatureWorld`;
//! - [`survival`]: `BlockState.canSurvive` for the blocks features place.

pub mod entities;
mod position;
pub use position::{BlockPos, Direction};

#[cfg(feature = "java-data")]
pub mod blocks;
#[cfg(feature = "java-data")]
pub mod climate;
#[cfg(feature = "java-data")]
pub mod config;
#[cfg(feature = "java-data")]
pub mod decorate;
#[cfg(feature = "java-data")]
pub mod eval;
#[cfg(feature = "java-data")]
pub mod kinds;
#[cfg(feature = "java-data")]
pub mod noise;
#[cfg(feature = "java-data")]
pub mod placement;
#[cfg(feature = "java-data")]
pub mod random;
#[cfg(feature = "java-data")]
pub mod shape;
#[cfg(feature = "java-data")]
pub mod survival;
#[cfg(test)]
#[cfg(feature = "java-data")]
pub mod test_world;
#[cfg(feature = "java-data")]
pub mod values;

/// Generated Java block registry (`java_data` blocks, collisions, block tags).
#[allow(clippy::all, missing_docs)]
#[cfg(feature = "java-data")]
pub mod java_blocks {
    include!(concat!(env!("OUT_DIR"), "/java_registry.rs"));
}

#[cfg(feature = "java-data")]
pub use blocks::{BlockSet, Fluid, Heightmap, JavaBlock, JavaState};
/// Generated decoration data and placed-feature code (`features.rs`).
#[allow(clippy::all, missing_docs, unused_parens)]
#[cfg(feature = "java-data")]
pub mod generated {
    include!(concat!(env!("OUT_DIR"), "/features.rs"));
    include!(concat!(env!("OUT_DIR"), "/features_code.rs"));
}

#[cfg(feature = "java-data")]
pub use eval::FeatureWorld;
#[cfg(feature = "java-data")]
pub use random::{FeatureRandom, LegacyRandom, WorldgenRandom};
