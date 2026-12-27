//! Worldgen noise and density function library.
//!
//! This crate provides generated density functions and noise parameters
//! for Minecraft worldgen. Code is generated at build time from JSON files.
//!
//! The `java-data` feature adds the generated biome, noise and decoration registries.
//!
//! # Biome Feature Lookup
//!
//! Features are organized by biome and generation step. Use `BiomeFeatures` to query
//! which placed features should be generated for a given biome:
//!
//! ```
//! # #[cfg(feature = "java-data")] {
//! use unastar_noise::{BiomeFeatures, GenerationStep};
//!
//! // Get ore features for Plains biome
//! let plains = BiomeFeatures::Plains;
//! let ores = plains.get_features(GenerationStep::UndergroundOres);
//! assert!(ores.contains(&"ore_coal_upper"));
//! assert!(ores.contains(&"ore_diamond"));
//!
//! // Look up biome by name
//! let biome = BiomeFeatures::from_name("dark_forest").unwrap();
//! let vegetation = biome.get_features(GenerationStep::VegetalDecoration);
//! assert!(vegetation.contains(&"dark_forest_vegetation"));
//! # }
//! ```

#![cfg_attr(feature = "java-data", feature(portable_simd))]

// Core types module
#[cfg(feature = "java-data")]
mod types;
#[cfg(feature = "java-data")]
pub use types::*;

// Noise generation modules
#[cfg(feature = "java-data")]
pub mod end_islands;
#[cfg(feature = "java-data")]
pub mod native_density;
#[cfg(feature = "java-data")]
pub mod noise;
#[cfg(feature = "java-data")]
pub mod xoroshiro;

#[cfg(feature = "java-data")]
pub use noise::{
    BlendedNoise, DoublePerlinNoise, NativeDoublePerlinNoise, NativeOctaveNoise, OctaveNoise,
    PerlinNoise, SimplexNoise,
};
#[cfg(feature = "java-data")]
pub use xoroshiro::{JavaRandom, PositionalRandomFactory, Xoroshiro128, get_seed};

// Biome temperature (surface rules, snow/ice, icebergs)
#[cfg(feature = "java-data")]
pub mod biome_climate;

// Block-class flags (heightmaps, block predicates)
pub mod block_class;

// Java-style decoration (features)
pub mod features;

// Java-style structures
pub mod structures;

// Optional benchmark instrumentation (zero-sized scopes in production builds).
pub mod profile;

// Opt-in registry coverage of compared generation (no-ops in ordinary builds).
pub mod coverage;

// Runtime types of the compiled carvers (`carvers`)
#[cfg(feature = "java-data")]
pub mod carver;

// Runtime side of the compiled surface rules (`overworld_surface`)
#[cfg(feature = "java-data")]
pub mod surface;

/// Storage and fill bounds for builds without the terrain registries.
#[cfg(not(feature = "java-data"))]
pub mod overworld_settings {
    pub const WORLD_MIN_Y: i32 = -64;
    pub const WORLD_HEIGHT: i32 = 384;
    pub const MIN_Y: i32 = WORLD_MIN_Y;
    pub const HEIGHT: i32 = WORLD_HEIGHT;
}

/// Nether and End noise fills only the lower half of their storage.
#[cfg(not(feature = "java-data"))]
pub mod nether_settings {
    pub const WORLD_MIN_Y: i32 = 0;
    pub const WORLD_HEIGHT: i32 = 256;
    pub const MIN_Y: i32 = WORLD_MIN_Y;
    pub const HEIGHT: i32 = 128;
}

#[cfg(not(feature = "java-data"))]
pub use nether_settings as end_settings;

// Include generated code from OUT_DIR
#[cfg(feature = "java-data")]
include!(concat!(env!("OUT_DIR"), "/mod.rs"));
