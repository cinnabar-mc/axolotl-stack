//! The Bedrock-style End.
//!
//! BDS 1.26.51 shapes its End as Java does, but draws the noises from its own
//! random: the main island and the outer ones lie elsewhere than in a Java
//! world of the same seed. Terrain, pillars and the one biome are BDS's block
//! for block (`tests/fixtures/bds_1_26_51_seed_12345_end.json`).
//!
//! The packs have no rule for the End. Chorus plants, small islands, the
//! gateways of the outer islands and the cities, built from the templates BDS
//! ships, are placed as in Java, on BDS's terrain, through [`JavaView`]. The end
//! crystals, the exit portal and the arrival platform belong to the game, not
//! to the terrain: BDS builds them when a player comes.
//!
//! **unmeasured: to confirm by BDS fixture**: the random behind the features
//! that follow Java.

use std::ops::Range;
use std::sync::LazyLock;

use unastar_noise::end_settings::{WORLD_HEIGHT, WORLD_MIN_Y};
use unastar_noise::features::JavaState;
use unastar_noise::features::config::EndSpike;
use unastar_noise::features::decorate::BiomeSet as JavaBiomeSet;
use unastar_noise::features::generated::{DimensionFeatures, END_FEATURES};
use unastar_noise::features::java_blocks::states;
use unastar_noise::features::kinds::end::{SPIKE_COUNT, place_pillar};
use unastar_noise::java_biomes::JavaBiome;
use unastar_noise::java_blocks::BEDROCK_STATE_CLASSES;
use unastar_noise::profile::{self, Stage};
use unastar_noise::structures::template_data::NETHER_AND_END_TEMPLATES;
use unastar_noise::{BlendedNoise, SimplexNoise, end_islands::EndIslands};

use super::adapter::RegionWorld;
use super::cells::Cells;
use super::generated::{bb, props};
use super::java_view::{self, JavaView};
use super::rng::BedrockRandom;
use crate::world::chunk::{BlockStateSpace, Chunk};
use crate::world::generator::biome_source::sample_end_biome;
use crate::world::generator::proto::DenseBlocks;
use crate::world::generator::spawn::java_spawn;
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};
use crate::world::generator::{
    DecorationRegion, Generator, JavaDimension, NativeBiome, ProtoChunk, QuartBiomes, SpawnPoint,
    WorldGenRegion,
};
use crate::world::{ChunkPos, WorldBounds};

const BOUNDS: Range<i32> = WORLD_MIN_Y..WORLD_MIN_Y + WORLD_HEIGHT;
const CELLS: Cells = Cells {
    width: 8,
    height: 4,
};
/// Samples of a column of cells: the terrain ends at y 128.
const LAYERS: usize = 33;

/// Java's End features without the pillars, which BDS deals out differently,
/// and the platform, which is built for a player who arrives.
static FEATURES: LazyLock<DimensionFeatures> = LazyLock::new(|| {
    java_view::without(
        &END_FEATURES,
        &["minecraft:end_spike", "minecraft:end_platform"],
    )
});

/// BDS's End.
pub struct BedrockEnd {
    seed: i64,
    terrain: BlendedNoise,
    islands: EndIslands,
    pillars: [EndSpike; SPIKE_COUNT],
    structures: JavaStructures,
}

impl BedrockEnd {
    pub fn new(seed: i64) -> Self {
        let mut rng = BedrockRandom::new(super::level_seed(seed));
        // One stream: the island noise comes right after the terrain's octaves.
        let terrain = BlendedNoise::new(&mut rng, 0.25, 0.25, 80.0, 160.0, 4.0);
        Self {
            seed,
            terrain,
            islands: EndIslands::from_noise(SimplexNoise::new(&mut rng)),
            pillars: pillars(seed),
            structures: JavaStructures::new(JavaDimension::End)
                .excluding(|_| !NETHER_AND_END_TEMPLATES),
        }
    }

    /// The samples above the block column (`x`, `z`), a corner of four cells.
    fn corner(&self, x: i32, z: i32) -> [f64; LAYERS] {
        let islands = self.islands.sample(x, z);
        std::array::from_fn(|layer| {
            let y = (layer * CELLS.height) as f64;
            let noise = self.terrain.sample_java(f64::from(x), y, f64::from(z));
            let top = 1.0 - ((y - 56.0) / 256.0).clamp(0.0, 1.0);
            let bottom = ((y - 4.0) / 28.0).clamp(0.0, 1.0);
            let open = -23.4375 + top * (23.4375 + (islands + noise));
            -0.234375 + bottom * (0.234375 + open)
        })
    }

    /// The Java biome of a quart column, which decides what grows there.
    fn java_biome(&self, quart_x: i32, quart_z: i32) -> u8 {
        sample_end_biome(quart_x, quart_z, |x, z| self.islands.sample(x, z)) as u8
    }
}

/// The obsidian pillars around the exit portal. Which one is how high is a
/// shuffle by BDS's random, measured with four seeds (`docs/research/
/// dimensions-bds-1.26.51.md`, Q22).
fn pillars(seed: i64) -> [EndSpike; SPIKE_COUNT] {
    // Only the seed's low half counts here.
    let mut rng = BedrockRandom::new(seed as u32);
    let mut sizes: [i32; SPIKE_COUNT] = std::array::from_fn(|i| i as i32);
    for i in 1..SPIKE_COUNT {
        sizes.swap(i, rng.next_int(i as i32 + 1) as usize);
    }
    std::array::from_fn(|i| {
        let angle = (i as f64 * 36.0).to_radians();
        let size = sizes[i];
        EndSpike {
            // Cut towards zero.
            center_x: (42.0 * angle.cos()) as i32,
            center_z: (42.0 * angle.sin()) as i32,
            radius: 2 + size / 3,
            height: 76 + size * 3,
            guarded: size == 1 || size == 2,
        }
    })
}

impl NativeStructureSource for BedrockEnd {
    fn noise_biome(&self, quart_x: i32, _quart_y: i32, quart_z: i32) -> u8 {
        self.java_biome(quart_x, quart_z)
    }

    fn base_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        out.fill(states::AIR);
        let column = CELLS.column(x, z, |x, z| self.corner(x, z));
        for (state, density) in out.iter_mut().zip(column) {
            if density > 0.0 {
                *state = states::END_STONE;
            }
        }
    }
}

impl Generator for BedrockEnd {
    fn seed(&self) -> i64 {
        self.seed
    }

    fn world_bounds(&self) -> Range<i32> {
        BOUNDS
    }

    fn generate_proto(&self, pos: ChunkPos) -> ProtoChunk {
        let _noise = profile::scope(Stage::Noise);
        let mut blocks = DenseBlocks::filled_with_bounds(bb::AIR, BlockStateSpace::Bedrock, BOUNDS);
        CELLS.chunk(
            pos,
            |x, z| self.corner(x, z),
            |x, y, z, density| {
                if density > 0.0 {
                    blocks.set_block(x, y, z, bb::END_STONE);
                }
            },
        );
        let biome = JavaBiome::TheEnd.data().bedrock_id;
        ProtoChunk {
            pos,
            chunk: blocks.to_chunk(pos),
            biomes: QuartBiomes::filled(biome.try_into().expect("Bedrock biome ids fit 16 bits")),
        }
    }

    fn decorates(&self) -> bool {
        true
    }

    fn decorate(&self, region: &mut DecorationRegion<'_>) {
        let origin = region.origin();
        let mut around = JavaBiomeSet::default();
        for dz in -1..=1 {
            for dx in -1..=1 {
                around.insert(self.java_biome((origin.x + dx) * 4, (origin.z + dz) * 4));
            }
        }
        let mut world = RegionWorld::new(region);
        let biome = |_: u16, x: i32, z: i32| self.java_biome(x >> 2, z >> 2);
        let mut world = JavaView::new(&mut world, JavaDimension::End, self.seed, origin, &biome);
        for pillar in &self.pillars {
            if (pillar.center_x >> 4, pillar.center_z >> 4) == (origin.x, origin.z) {
                place_pillar(&mut world, pillar);
            }
        }
        java_view::decorate(
            &mut world,
            &self.structures,
            self,
            &FEATURES,
            origin,
            around,
        );
    }

    fn block_classes(&self) -> &'static [u8] {
        &props::STATE_CLASSES
    }

    fn bedrock_biome(&self, biome: NativeBiome) -> u32 {
        u32::from(biome)
    }

    /// Nobody spawns in the End first; the search is only bounded.
    fn find_spawn(&self, chunk_at: &dyn Fn(ChunkPos) -> Chunk, bounds: WorldBounds) -> SpawnPoint {
        java_spawn((0, 0), bounds, chunk_at, &BEDROCK_STATE_CLASSES)
    }
}
