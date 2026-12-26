//! Flat and void generators.

use super::pipeline::{Generator, SpawnPoint};
use super::proto::{NativeBiome, ProtoChunk};
use super::region::DecorationRegion;
use crate::world::chunk::{Chunk, DEFAULT_BIOME_ID, MIN_Y, blocks};
use crate::world::{ChunkPos, WorldBounds};

/// The flat world of BDS 1.26.51: one layer of bedrock, two of dirt and one of
/// grass, plains everywhere, nothing built.
#[derive(Debug, Clone, Copy)]
pub struct FlatGenerator {
    /// The height of the bedrock.
    bottom: i32,
}

impl FlatGenerator {
    /// How many blocks its layers are high.
    const LAYERS: i32 = 4;
    /// Where BDS puts it: bedrock at y -64, and one stands at -60.
    pub const BDS: Self = Self { bottom: MIN_Y };
    /// Where it was before unastar did as BDS: bedrock at y 0, and one stands
    /// at 4. Worlds made then go on so, and the Nether and the End, which have
    /// no blocks below 0, have it there.
    pub const RAISED: Self = Self { bottom: 0 };

    /// The first air above the grass, in every column.
    pub const fn surface_y(&self) -> i32 {
        self.bottom + Self::LAYERS
    }
}

impl Generator for FlatGenerator {
    fn seed(&self) -> i64 {
        0
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let mut proto = ProtoChunk::empty(pos, DEFAULT_BIOME_ID as NativeBiome);
        let chunk = &mut proto.chunk;
        let y = self.bottom;
        chunk.fill_layers(y..y + 1, *blocks::BEDROCK);
        chunk.fill_layers(y + 1..y + 3, *blocks::DIRT);
        chunk.fill_layers(y + 3..y + Self::LAYERS, *blocks::GRASS_BLOCK);
        proto
    }

    fn decorates(&self) -> bool {
        false
    }

    fn decorate(&self, _region: &mut DecorationRegion<'_>) {}

    fn block_classes(&self) -> &'static [u8] {
        &unastar_noise::java_blocks::BEDROCK_STATE_CLASSES
    }

    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        biome as u32
    }

    fn find_spawn(
        &self,
        _chunk_at: &dyn Fn(ChunkPos) -> Chunk,
        _bounds: WorldBounds,
    ) -> SpawnPoint {
        SpawnPoint {
            x: 0,
            y: self.surface_y(),
            z: 0,
        }
    }

    fn finder(&self) -> Option<&dyn super::Finder> {
        Some(self)
    }
}

/// A stone platform (sub-chunk y=0..16) within `platform_radius_chunks` of the origin
/// chunk; air elsewhere.
#[derive(Debug, Clone, Copy)]
pub struct VoidGenerator {
    /// Platform radius in chunks (Chebyshev distance from chunk 0,0).
    pub platform_radius_chunks: u32,
}

impl VoidGenerator {
    /// The first air above the platform.
    pub const SURFACE_Y: i32 = 16;

    /// [`Self::SURFACE_Y`], in every column.
    pub const fn surface_y(&self) -> i32 {
        Self::SURFACE_Y
    }
}

impl Generator for VoidGenerator {
    fn seed(&self) -> i64 {
        0
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let mut proto = ProtoChunk::empty(pos, DEFAULT_BIOME_ID as NativeBiome);
        if pos.x.unsigned_abs() <= self.platform_radius_chunks
            && pos.z.unsigned_abs() <= self.platform_radius_chunks
        {
            proto.chunk.fill_subchunk_solid(4, *blocks::STONE);
        }
        proto
    }

    fn decorates(&self) -> bool {
        false
    }

    fn decorate(&self, _region: &mut DecorationRegion<'_>) {}

    fn block_classes(&self) -> &'static [u8] {
        &unastar_noise::java_blocks::BEDROCK_STATE_CLASSES
    }

    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        biome as u32
    }

    fn find_spawn(
        &self,
        _chunk_at: &dyn Fn(ChunkPos) -> Chunk,
        _bounds: WorldBounds,
    ) -> SpawnPoint {
        SpawnPoint {
            x: 0,
            y: Self::SURFACE_Y,
            z: 0,
        }
    }

    fn finder(&self) -> Option<&dyn super::Finder> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::probe::captured_player;
    use crate::world::WorldGenerator;

    /// `/locate structure village` finds none on BDS.
    #[test]
    fn a_flat_world_has_no_structures() {
        let answer = captured_player("/locate structure village");
        assert_eq!(
            answer[0].key,
            "commands.locate.structure.fail.nostructurefound"
        );
        assert!(!FlatGenerator::BDS.decorates());
        let finder = FlatGenerator::BDS.finder().expect("a finder");
        assert!(!finder.makes("village"));
    }

    /// The Nether and the End have no blocks below 0: there the floor is at 0.
    #[test]
    fn a_flat_nether_begins_at_its_own_bottom() {
        use crate::dimension::Dimension;
        for dimension in [Dimension::Nether, Dimension::TheEnd] {
            let generator = WorldGenerator::SuperFlat.build_in(dimension);
            let chunk = generator.generate_proto(ChunkPos::new(0, 0)).chunk;
            assert_eq!(chunk.get_block(0, 0, 0), *blocks::BEDROCK);
            assert_eq!(chunk.get_block(0, 3, 0), *blocks::GRASS_BLOCK);
        }
    }
}
