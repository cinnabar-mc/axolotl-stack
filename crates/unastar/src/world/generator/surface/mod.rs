//! Java-style surface stage: the compiled overworld surface rule
//! (`unastar_noise::overworld_surface`) applied column by column, plus the eroded-badlands
//! pillar and frozen-ocean iceberg extensions.

#[cfg(test)]
mod leaf_tests;
mod system;

pub use system::SurfaceSystem;
