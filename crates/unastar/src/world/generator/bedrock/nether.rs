//! The Bedrock-style Nether.
//!
//! Terrain is the shared Java-exact noise, as in the Overworld (decision
//! 0053). From there on BDS's packs decide: the biomes by their
//! `minecraft:multinoise_generation_rules`, the surfaces, the carver and the
//! feature rules. What generates in a vanilla Nether but is not in the packs
//! (ores, glowstone, springs, fire, fortresses, ...) follows Java, through
//! [`JavaView`].
//!
//! Everything here is a pure function of the seed and the position: chunks
//! generate in any order.
//!
//! **unmeasured: to confirm by BDS fixture**: that the noise is the same, the
//! lookup of the nearest biome, the bedrock layers, and how much of what the
//! packs leave out BDS places, and when.

use std::ops::Range;
use std::sync::LazyLock;

use unastar_noise::features::decorate::{
    BiomeSet as JavaBiomeSet, NoStructures, StepHook, decorate_chunk,
};
use unastar_noise::features::generated::{DimensionFeatures, NETHER_FEATURES, PLACED_NAMES};
use unastar_noise::features::{FeatureRandom, FeatureWorld, JavaState};
use unastar_noise::nether_settings::{HEIGHT, MIN_Y, SEA_LEVEL};
use unastar_noise::profile::{self, Stage};
use unastar_noise::structures::template_data::TEMPLATES_EMBEDDED;

use super::adapter::RegionWorld;
use super::decorate::Decorator;
use super::generated::{self, NETHER_CLIMATE, props};
use super::generator::Column;
use super::java_view::{JavaView, java_nether_biome};
use super::rng::BedrockRandom;
use super::surface::{self, ColumnInput, SurfaceNoises};
use super::world::BlockWorld;
use super::{BiomeSet, geology};
use crate::world::chunk::Chunk;
use crate::world::generator::proto::{DenseBlocks, QUARTS_Y};
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, JavaGenerationOptions, JavaGenerator, NativeBiome,
    ProtoChunk, QuartBiomes, SpawnPoint, WorldGenRegion,
};
use crate::world::{ChunkPos, WorldBounds};

/// Blocks of the Nether. Bedrock's ends at the roof; Java's is as high again.
const BOUNDS: Range<i32> = MIN_Y..MIN_Y + HEIGHT;

/// Java's placed features that the packs have a rule for. The others in
/// Java's Nether biomes are placed as in Java.
const IN_THE_PACKS: [&str; 13] = [
    "minecraft:basalt_pillar",
    "minecraft:crimson_forest_vegetation",
    "minecraft:crimson_fungi",
    "minecraft:delta",
    "minecraft:large_basalt_columns",
    "minecraft:nether_sprouts",
    "minecraft:ore_soul_sand",
    "minecraft:patch_crimson_roots",
    "minecraft:small_basalt_columns",
    "minecraft:twisting_vines",
    "minecraft:warped_forest_vegetation",
    "minecraft:warped_fungi",
    "minecraft:weeping_vines",
];

/// Java's Nether features without those of [`IN_THE_PACKS`]. The others keep
/// their indices, and with them Java's random streams.
static UNLISTED_FEATURES: LazyLock<DimensionFeatures> = LazyLock::new(|| {
    let listed = |step: usize, index: u16| {
        let id = NETHER_FEATURES.steps[step][usize::from(index)];
        IN_THE_PACKS.contains(&PLACED_NAMES[usize::from(id)])
    };
    DimensionFeatures {
        steps: NETHER_FEATURES.steps,
        biome_steps: std::array::from_fn(|biome| {
            std::array::from_fn(|step| {
                let features = NETHER_FEATURES.biome_steps[biome][step].iter().copied();
                let unlisted: Vec<u16> = features.filter(|&index| !listed(step, index)).collect();
                &*unlisted.leak()
            })
        }),
    }
});

/// Java's structures that do not generate here. The packs place the fossils.
/// Bastions and ruined portals are built from Java's templates, which only
/// some builds have; the Nether's portals share their rolls with the
/// Overworld's.
fn excluded_structure(name: &str) -> bool {
    let from_templates =
        name == "minecraft:bastion_remnant" || name.starts_with("minecraft:ruined_portal");
    name == "minecraft:nether_fossil" || (from_templates && !TEMPLATES_EMBEDDED)
}

/// The biome nearest to a climate; of equally near ones the first by name.
fn nearest_biome(climate: &[i64; 7]) -> u16 {
    NETHER_CLIMATE
        .iter()
        .min_by_key(|point| {
            let axes = point.parameters.iter().zip(climate);
            axes.map(|(at, wanted)| (at - wanted).pow(2)).sum::<i64>()
        })
        .expect("the packs have Nether biomes")
        .biome
}

/// BDS-data-driven biomes, surfaces, carver and features over the shared
/// Nether noise.
pub struct BedrockNether {
    core: JavaGenerator,
    structures: JavaStructures,
    surface_noises: SurfaceNoises,
    decorator: Decorator,
}

impl BedrockNether {
    pub fn new(seed: i64) -> Self {
        Self {
            core: JavaGenerator::with_options(
                seed,
                JavaGenerationOptions {
                    dimension: JavaDimension::Nether,
                    generate_structures: false,
                    biome_features: false,
                },
            ),
            structures: JavaStructures::new(JavaDimension::Nether).excluding(excluded_structure),
            surface_noises: SurfaceNoises::new(seed),
            decorator: Decorator::for_dimension(seed, JavaDimension::Nether),
        }
    }

    /// Bedrock id of the biome of a quart column: the Nether's biomes are the
    /// same at every height.
    fn biome(&self, quart_x: i32, quart_z: i32) -> u16 {
        nearest_biome(&self.core.nether_climate(quart_x, quart_z))
    }

    fn biomes(&self, pos: ChunkPos) -> QuartBiomes {
        let _biomes = profile::scope(Stage::Biomes);
        let mut biomes = QuartBiomes::filled(0);
        for qz in 0..4 {
            for qx in 0..4 {
                let id = self.biome(pos.x * 4 + qx as i32, pos.z * 4 + qz as i32);
                for qy in 0..QUARTS_Y {
                    biomes.set(qx, qy, qz, id);
                }
            }
        }
        biomes
    }

    /// Noise blocks under their biomes' surfaces, between two layers of
    /// bedrock.
    fn surface_blocks(&self, pos: ChunkPos, biomes: &QuartBiomes) -> DenseBlocks {
        let mut blocks = self.core.nether_noise_blocks(pos);
        blocks.convert_to_bedrock();
        let _surface = profile::scope(Stage::Surface);
        let population_seed = self.decorator.chunk_seed(pos.x, pos.z);
        let mut rng = BedrockRandom::new(population_seed);
        for z in 0..16u8 {
            for x in 0..16u8 {
                let input = ColumnInput {
                    x: pos.x * 16 + i32::from(x),
                    z: pos.z * 16 + i32::from(z),
                    biome: generated::biome(biomes.at_block(x, MIN_Y, z))
                        .expect("the climate table names shipped biomes"),
                    sea_level: SEA_LEVEL,
                    // Only mountains look at their neighbours.
                    neighbour_heights: [0; 4],
                };
                let mut column = Column::new(&mut blocks, x, z, BOUNDS);
                surface::build_column(&mut column, &input, &self.surface_noises, &mut rng);
            }
        }
        geology::nether(
            &mut blocks,
            BOUNDS,
            &mut BedrockRandom::new(population_seed ^ geology::SALT),
        );
        blocks
    }

    /// Structures and features of the chunk `origin` that the packs do not
    /// list. Java goes step by step, structures first; in the Nether every
    /// structure belongs to a step no later than the first of these features.
    fn decorate_unlisted<W: BlockWorld>(
        &self,
        world: &mut W,
        origin: ChunkPos,
        biomes: JavaBiomeSet,
    ) {
        let seed = self.core.seed;
        let mut world = JavaView::new(world, seed, origin.x, origin.z);
        let context = self.structures.context(seed, self);
        let mut structures = self
            .structures
            .manager
            .decoration_hook(&context, origin.x, origin.z);
        let mut rng = FeatureRandom::new(0);
        let decoration_seed = rng.set_decoration_seed(seed, origin.x * 16, origin.z * 16);
        for step in 0..UNLISTED_FEATURES.steps.len() {
            structures.place_structures(&mut world, &mut rng, decoration_seed, step);
        }
        // As an object, so that Java's features are not compiled once more.
        let world: &mut dyn FeatureWorld = &mut world;
        decorate_chunk(
            world,
            &UNLISTED_FEATURES,
            origin.x,
            origin.z,
            biomes,
            &mut NoStructures,
        );
    }
}

impl NativeStructureSource for BedrockNether {
    fn noise_biome(&self, quart_x: i32, _quart_y: i32, quart_z: i32) -> u8 {
        java_nether_biome(self.biome(quart_x, quart_z)).expect("Java has the Nether's biomes")
    }

    fn base_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        self.core.base_column(x, z, out);
    }
}

impl Generator for BedrockNether {
    fn seed(&self) -> i64 {
        self.core.seed
    }

    fn world_bounds(&self) -> Range<i32> {
        BOUNDS
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let biomes = self.biomes(pos);
        let mut chunk = self.surface_blocks(pos, &biomes).to_chunk(pos);
        chunk.set_block_bounds(BOUNDS);
        let mut present = BiomeSet::default();
        for &id in biomes.as_slice() {
            present.insert(id);
        }
        let mut proto = ProtoChunk { pos, chunk, biomes };
        self.decorator.carve(&mut proto, pos.x, pos.z, &present);
        proto
    }

    fn decorates(&self) -> bool {
        true
    }

    fn decorate(&self, region: &mut DecorationRegion<'_>) {
        let origin = region.origin();
        // The packs' rules ask for the chunk's biomes, Java's features also
        // for those of the eight chunks around it.
        let mut own = BiomeSet::default();
        let mut around = JavaBiomeSet::default();
        for qz in -4..8 {
            for qx in -4..8 {
                let id = region.biome_at(origin.x * 4 + qx, MIN_Y >> 2, origin.z * 4 + qz);
                around.insert(java_nether_biome(id).expect("Java has the Nether's biomes"));
                if (0..4).contains(&qx) && (0..4).contains(&qz) {
                    own.insert(id);
                }
            }
        }
        let mut world = RegionWorld::new(region);
        self.decorate_unlisted(&mut world, origin, around);
        self.decorator
            .decorate(&mut world, origin.x, origin.z, &own);
    }

    fn block_classes(&self) -> &'static [u8] {
        &props::STATE_CLASSES
    }

    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    fn find_spawn(&self, chunk_at: &dyn Fn(ChunkPos) -> Chunk, bounds: WorldBounds) -> SpawnPoint {
        self.core.find_spawn(chunk_at, bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packs' climate points are Java's, so the two lookups agree except
    /// where two biomes are equally near.
    #[test]
    fn biomes_are_where_java_has_them() {
        let nether = BedrockNether::new(12345);
        let mut seen = BiomeSet::default();
        let mut ties = 0;
        for i in 0..4_096 {
            let (qx, qz) = ((i % 64) * 23 - 700, (i / 64) * 29 - 900);
            let climate = nether.core.nether_climate(qx, qz);
            let ours = nearest_biome(&climate);
            seen.insert(ours);
            let java = unastar_noise::nether_biome_source::Search::new().find(&climate);
            if u32::from(ours) != java.data().bedrock_id {
                ties += 1;
            }
        }
        assert!(ties <= 4, "{ties} of 4096 biomes differ from Java's");
        for point in &NETHER_CLIMATE {
            assert!(seen.contains(point.biome), "no biome {}", point.biome);
        }
    }

    /// Every feature we take over from the packs exists in Java's Nether, and
    /// leaving them out leaves the others in.
    #[test]
    fn only_what_the_packs_list_is_left_out_of_javas_features() {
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
        for name in IN_THE_PACKS {
            assert!(java.remove(name), "{name} is not in Java's Nether");
        }
        assert_eq!(names(&UNLISTED_FEATURES), java);
        assert!(java.contains("minecraft:glowstone"));
    }
}
