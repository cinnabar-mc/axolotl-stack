//! The Bedrock-style Nether.
//!
//! Terrain and biomes are BDS's own, block for block ([`NetherNoise`]). From
//! there on BDS's packs decide: the surfaces, the carver and the feature rules.
//! The ores are counted in BDS chunks ([`nether_ores`]). What else generates in a
//! vanilla Nether but is not in the packs (glowstone, springs, fire, mushrooms,
//! fortresses, ...) follows Java, through [`JavaView`].
//!
//! Everything here is a pure function of the seed and the position: chunks
//! generate in any order.
//!
//! **unmeasured: to confirm by BDS fixture**: the random behind the caves, the
//! surface noises and the bedrock columns, and in which order BDS places what
//! the packs leave out.

use std::ops::Range;
use std::sync::LazyLock;

use unastar_noise::features::JavaState;
use unastar_noise::features::decorate::BiomeSet as JavaBiomeSet;
use unastar_noise::features::generated::{DimensionFeatures, NETHER_FEATURES};
use unastar_noise::java_blocks::BEDROCK_STATE_CLASSES;
use unastar_noise::nether_settings::{HEIGHT, MIN_Y, SEA_LEVEL};
use unastar_noise::profile::{self, Stage};

use super::adapter::RegionWorld;
use super::decorate::Decorator;
use super::generated::{self, props};
use super::generator::Column;
use super::java_view::{self, JavaView, java_nether_biome, nether_biome_of};
use super::nether_noise::NetherNoise;
use super::nether_ores;
use super::placement;
use super::rng::BedrockRandom;
use super::surface::{self, ColumnInput, SurfaceNoises};
use super::world::BlockPos;
use super::{BiomeSet, geology};
use crate::world::chunk::Chunk;
use crate::world::generator::proto::{DenseBlocks, QUARTS_Y};
use crate::world::generator::spawn::java_spawn;
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, NativeBiome, ProtoChunk, QuartBiomes, SpawnPoint,
    WorldGenRegion,
};
use crate::world::known_structures::KnownStructure;
use crate::world::{ChunkPos, WorldBounds};

/// Blocks of the Nether. Bedrock's ends at the roof; Java's is as high again.
pub(super) const BOUNDS: Range<i32> = MIN_Y..MIN_Y + HEIGHT;

/// Java's placed features that the packs have a rule for or that
/// [`nether_ores`] places. The others in Java's Nether biomes are placed as in
/// Java.
const NOT_AS_IN_JAVA: [&str; 24] = [
    // BDS has no such blobs in its basalt deltas.
    "minecraft:basalt_blobs",
    "minecraft:basalt_pillar",
    "minecraft:blackstone_blobs",
    "minecraft:crimson_forest_vegetation",
    "minecraft:crimson_fungi",
    "minecraft:delta",
    "minecraft:large_basalt_columns",
    "minecraft:nether_sprouts",
    "minecraft:ore_ancient_debris_large",
    "minecraft:ore_blackstone",
    "minecraft:ore_debris_small",
    "minecraft:ore_gold_deltas",
    "minecraft:ore_gold_nether",
    "minecraft:ore_gravel_nether",
    "minecraft:ore_magma",
    "minecraft:ore_quartz_deltas",
    "minecraft:ore_quartz_nether",
    "minecraft:ore_soul_sand",
    "minecraft:patch_crimson_roots",
    "minecraft:small_basalt_columns",
    "minecraft:twisting_vines",
    "minecraft:warped_forest_vegetation",
    "minecraft:warped_fungi",
    "minecraft:weeping_vines",
];

/// Java's Nether features without those of [`NOT_AS_IN_JAVA`].
static JAVAS_FEATURES: LazyLock<DimensionFeatures> =
    LazyLock::new(|| java_view::without(&NETHER_FEATURES, &NOT_AS_IN_JAVA));

/// BDS's Nether noise under the packs' surfaces, carver and features.
pub struct BedrockNether {
    seed: i64,
    noise: NetherNoise,
    structures: JavaStructures,
    surface_noises: SurfaceNoises,
    decorator: Decorator,
}

impl BedrockNether {
    pub fn new(seed: i64) -> Self {
        let decorator = Decorator::for_dimension(seed, JavaDimension::Nether);
        Self {
            seed,
            noise: NetherNoise::new(seed),
            structures: JavaStructures::new(JavaDimension::Nether).placed_by(placement::structure),
            surface_noises: SurfaceNoises::new(seed),
            decorator,
        }
    }

    pub(super) fn structures(&self) -> &JavaStructures {
        &self.structures
    }

    pub(super) fn block_biome(&self, x: i32, z: i32) -> u32 {
        u32::from(self.noise.block_biome(x, z))
    }

    /// The biomes of a chunk's quarts, for what does not look closer.
    fn quart_biomes(&self, pos: ChunkPos) -> QuartBiomes {
        let mut biomes = QuartBiomes::filled(0);
        for qz in 0..4 {
            for qx in 0..4 {
                let (x, z) = (pos.x * 4 + qx as i32, pos.z * 4 + qz as i32);
                let id = self.noise.quart_biome(x, z);
                for qy in 0..QUARTS_Y {
                    biomes.set(qx, qy, qz, id);
                }
            }
        }
        biomes
    }

    /// Noise blocks between two layers of bedrock, under the surfaces of `biomes`
    /// (by `z * 16 + x`).
    fn surface_blocks(&self, pos: ChunkPos, biomes: &[u16; 256]) -> DenseBlocks {
        let mut blocks = {
            let _noise = profile::scope(Stage::Noise);
            self.noise.blocks(pos)
        };
        let _surface = profile::scope(Stage::Surface);
        let population_seed = self.decorator.chunk_seed(pos.x, pos.z);
        // Before the surfaces: the rock right under the roof is their first ground,
        // and has 40 % of all nylium in BDS's forests.
        geology::nether(
            &mut blocks,
            BOUNDS,
            &mut BedrockRandom::new(population_seed ^ geology::SALT),
        );
        let mut rng = BedrockRandom::new(population_seed);
        for z in 0..16u8 {
            for x in 0..16u8 {
                let biome = biomes[usize::from(z) * 16 + usize::from(x)];
                let input = ColumnInput {
                    x: pos.x * 16 + i32::from(x),
                    z: pos.z * 16 + i32::from(z),
                    biome: generated::biome(biome).expect("the climate table names shipped biomes"),
                    sea_level: SEA_LEVEL,
                    // Only mountains look at their neighbours.
                    neighbour_heights: [0; 4],
                    // Its sands lie on no sandstone.
                    floor: BOUNDS.end,
                };
                let mut column = Column::new(&mut blocks, x, z, BOUNDS);
                surface::build_column(&mut column, &input, &self.surface_noises, &mut rng);
            }
        }
        blocks
    }
}

impl NativeStructureSource for BedrockNether {
    fn noise_biome(&self, quart_x: i32, _quart_y: i32, quart_z: i32) -> u8 {
        java_nether_biome(self.noise.quart_biome(quart_x, quart_z))
            .expect("Java has the Nether's biomes")
    }

    fn base_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        self.noise.java_column(x, z, out);
    }
}

impl Generator for BedrockNether {
    fn seed(&self) -> i64 {
        self.seed
    }

    fn world_bounds(&self) -> Range<i32> {
        BOUNDS
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let columns = {
            let _biomes = profile::scope(Stage::Biomes);
            self.noise.biomes(pos)
        };
        let mut chunk = self.surface_blocks(pos, &columns).to_chunk(pos);
        chunk.set_block_bounds(BOUNDS);
        let mut present = BiomeSet::default();
        for id in columns {
            present.insert(id);
        }
        let mut proto = ProtoChunk {
            pos,
            chunk,
            biomes: self.quart_biomes(pos),
        };
        self.decorator.carve(&mut proto, pos.x, pos.z, &present);
        proto
    }

    fn decorates(&self) -> bool {
        true
    }

    fn finder(&self) -> Option<&dyn crate::world::generator::Finder> {
        Some(self)
    }

    fn structures_in(&self, pos: ChunkPos) -> Vec<KnownStructure> {
        self.structures.known_in(self.seed, self, pos)
    }

    fn decorate(&self, region: &mut DecorationRegion<'_>) {
        let origin = region.origin();
        let columns = self.noise.biomes(origin);
        let mut own = BiomeSet::default();
        for id in columns {
            own.insert(id);
        }
        // Java's features also ask for the biomes of the eight chunks around.
        let mut around = JavaBiomeSet::default();
        for qz in -4..8 {
            for qx in -4..8 {
                let id = region.biome_at(origin.x * 4 + qx, MIN_Y >> 2, origin.z * 4 + qz);
                around.insert(java_nether_biome(id).expect("Java has the Nether's biomes"));
            }
        }
        let mut world = RegionWorld::new(region).with_column_biomes(columns);
        let corner = BlockPos::new(origin.x * 16, MIN_Y, origin.z * 16);
        let population_seed = self.decorator.chunk_seed(origin.x, origin.z);
        nether_ores::place(&mut world, self.seed, corner, population_seed);
        nether_ores::place_debris(&mut world, corner, population_seed);
        let mut view = JavaView::new(
            &mut world,
            JavaDimension::Nether,
            self.seed,
            origin,
            &nether_biome_of,
        );
        java_view::place_structures(&mut view, &self.structures, self, origin, 0);
        java_view::decorate(&mut view, &JAVAS_FEATURES, origin, around);
        self.decorator
            .decorate(&mut world, origin.x, origin.z, &own);
    }

    fn block_classes(&self) -> &'static [u8] {
        &props::STATE_CLASSES
    }

    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    fn column_biomes(&self, pos: ChunkPos) -> Option<[u32; 256]> {
        Some(self.noise.biomes(pos).map(u32::from))
    }

    /// Nobody spawns in the Nether first; the search is only bounded.
    fn find_spawn(&self, chunk_at: &dyn Fn(ChunkPos) -> Chunk, bounds: WorldBounds) -> SpawnPoint {
        java_spawn((0, 0), bounds, chunk_at, &BEDROCK_STATE_CLASSES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unastar_noise::features::generated::PLACED_NAMES;

    /// Every feature that does not follow Java exists in Java's Nether, and
    /// leaving them out leaves the others in.
    #[test]
    fn only_what_is_placed_otherwise_is_left_out_of_javas_features() {
        let names = |features: &DimensionFeatures| {
            let mut names = std::collections::BTreeSet::new();
            for steps in &features.biome_steps {
                for (step, indices) in steps.iter().enumerate() {
                    for &index in *indices {
                        let id = features.steps[step][usize::from(index)];
                        names.insert(PLACED_NAMES[usize::from(id)]);
                    }
                }
            }
            names
        };
        let mut java = names(&NETHER_FEATURES);
        for name in NOT_AS_IN_JAVA {
            assert!(java.remove(name), "{name} is not in Java's Nether");
        }
        assert_eq!(names(&JAVAS_FEATURES), java);
        assert!(java.contains("minecraft:glowstone"));
    }
}
