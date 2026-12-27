//! World generation.
//!
//! Every generator implements [`Generator`] and runs through the shared [`ChunkPipeline`]:
//! per-chunk terrain stages produce a [`ProtoChunk`], a 3x3 [`DecorationRegion`] stage
//! places features and structures, and the pipeline assembles finished chunks (see
//! [`pipeline`] for the dataflow and native query-history constraints).
//!
//! | `kind` | Generator | Truth source |
//! |---|---|---|
//! | `java` | `JavaGenerator` | Java Edition 1.21.11 reference worlds |
//! | `bedrock` | `bedrock::BedrockGenerator` (`bedrock-worldgen` feature) | BDS 1.26.51 reference worlds; parity incomplete |
//! | `runtime_overworld` | [`RuntimeOverworld`] | local Java terrain tables, without decoration |
//! | `super_flat` | [`FlatGenerator`] | classic superflat layers |
//! | `void_spawn_platform` | [`VoidGenerator`] | stone platform around the origin |

use crate::dimension::Dimension;

#[cfg(feature = "java-data")]
pub mod aquifer;
#[cfg(feature = "bedrock-worldgen")]
pub mod bedrock;
#[cfg(feature = "java-data")]
pub mod biome_source;
#[cfg(feature = "java-data")]
pub mod carver;
#[cfg(feature = "java-data")]
pub mod density;
#[cfg(feature = "java-data")]
pub mod features;
pub mod flat;
pub mod locate;
#[cfg(feature = "java-data")]
pub mod noise;
#[cfg(feature = "java-data")]
pub mod ore_veinifier;
#[cfg(feature = "java-data")]
pub mod parity;
pub mod pipeline;
pub mod proto;
pub mod region;
mod runtime;
pub mod spawn;
#[cfg(feature = "java-data")]
pub mod structures;
#[cfg(feature = "java-data")]
pub mod surface;
#[cfg(feature = "java-data")]
mod terrain;
#[cfg(feature = "java-data")]
pub mod xoroshiro;

pub use flat::{FlatGenerator, VoidGenerator};
pub use locate::Finder;
pub use pipeline::{ChunkPipeline, Generator, SpawnPoint};
pub use proto::{NativeBiome, ProtoChunk, QuartBiomes};
pub use region::{DecorationRegion, HeightmapKind, WorldGenRegion};
pub use runtime::RuntimeOverworld;
#[cfg(feature = "java-data")]
pub use terrain::{JavaGenerationOptions, JavaGenerator, JavaTerrainStage};

/// The three pinned vanilla Java dimension presets. Storage height and noise
/// height remain distinct (Nether/End store 256 blocks but fill 128 noise blocks).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum JavaDimension {
    #[default]
    Overworld,
    Nether,
    End,
}

impl From<Dimension> for JavaDimension {
    fn from(dimension: Dimension) -> Self {
        match dimension {
            Dimension::Overworld => Self::Overworld,
            Dimension::Nether => Self::Nether,
            Dimension::TheEnd => Self::End,
        }
    }
}

impl JavaDimension {
    /// Legal build/storage blocks from the pinned vanilla dimension type. This
    /// intentionally includes Nether/End storage above their 128-block noise fill.
    pub const fn block_bounds(self) -> std::ops::Range<i32> {
        use unastar_noise::{end_settings, nether_settings, overworld_settings};
        let (min_y, height) = match self {
            Self::Overworld => (
                overworld_settings::WORLD_MIN_Y,
                overworld_settings::WORLD_HEIGHT,
            ),
            Self::Nether => (nether_settings::WORLD_MIN_Y, nether_settings::WORLD_HEIGHT),
            Self::End => (end_settings::WORLD_MIN_Y, end_settings::WORLD_HEIGHT),
        };
        min_y..min_y + height
    }
}

#[test]
fn dimension_storage_bounds_do_not_require_terrain_data() {
    assert_eq!(
        JavaDimension::Overworld.block_bounds(),
        crate::world::Chunk::STORAGE
    );
    assert_eq!(unastar_noise::nether_settings::HEIGHT, 128);
    assert_eq!(unastar_noise::end_settings::HEIGHT, 128);
    assert_eq!(JavaDimension::Nether.block_bounds(), 0..256);
    assert_eq!(JavaDimension::End.block_bounds(), 0..256);
}
