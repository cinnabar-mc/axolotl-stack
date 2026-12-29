//! Density function system for 3D terrain generation.
//!
//! This module provides AOT-compiled density functions generated from Minecraft's
//! worldgen JSON files. The system evaluates 3D density values where positive
//! values indicate solid blocks and non-positive values indicate air/fluid.

mod types;

// Re-export core types (static, hand-written code)
pub use types::{JavaNoiseSource, NativeNoiseRegistry, NoiseRegistry};

// Re-export types from unastar_noise
pub use unastar_noise::{FunctionContext, FunctionContext4, NoiseSource, RarityType};

// Re-export generated types (from unastar_noise)
pub use unastar_noise::{NOISE_PARAMS, NoiseParamsData, NoiseRef};

// Re-export AOT compiled cache types from unastar_noise
pub use unastar_noise::{ColumnContext, ColumnContextGrid, FlatCacheGrid};
