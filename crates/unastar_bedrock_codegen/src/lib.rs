//! Runtime loader ([`runtime`]) and build-time toolchain for unastar's Bedrock-style world generator.
//!
//! The runtime loader resolves local packs into the same model as the optional
//! build-time generator. Only the latter emits Rust.
//!
//! 1. **Ingestion** (`unastar_packs`): read `.brarchive` containers and loose
//!    JSON, resolve the version stack of the vanilla packs.
//! 2. **IR** ([`ir`], [`blocks`]): decode documents into typed structs, resolve
//!    pre-flattening block names and block states to canonical runtime ids.
//! 3. **Analysis**: compile the Molang subset ([`molang`]), resolve biome
//!    filters per biome, resolve every feature reference.
//! 4. **Emission** ([`emit`]): `quote` + `prettyplease` Rust modules that the
//!    `unastar` build script writes to `OUT_DIR`.

pub mod blocks;
pub mod builtin;
pub mod builtin_blocks;
pub mod emit;
pub mod error;
pub mod ir;
pub mod model;
pub mod molang;
pub mod runtime;
pub mod structures;

pub use error::{Error, Result};
