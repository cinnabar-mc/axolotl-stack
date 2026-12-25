//! Terrain and biomes of BDS's Nether, block for block.
//!
//! BDS 1.26.51 still generates the Nether as it did before the two editions
//! got the same Overworld noise: the height shape Java dropped in 1.16, on
//! streams of its own random. Measured on the seed-12345 world
//! (`tests/fixtures/bds_1_26_51_seed_12345_nether.json`), where Java's Nether of
//! the same seed agrees no better than chance.
//!
//! - **Terrain**: Java's blended noise (scales 0.25 and 0.375, factors 80 and
//!   60, smear 8) with its 40 octaves drawn one after the other from the world
//!   seed's random, sampled every 4 x 8 x 4 blocks. A cosine over the height
//!   gives the three storeys, both ends are closed, and where it is not rock it
//!   is lava below y 32 and air above.
//! - **Climate**: two noises of octaves -6 and -7, temperature from the seed and
//!   humidity from the seed plus one. BDS draws no unused octaves, and scales the
//!   sum by 1.25 where Java has 1.11.
//! - **Biomes**: the nearest climate point of a quart (4 x 4 blocks), then the
//!   Voronoi zoom of old Java worlds from quarts to blocks. That is what makes
//!   the borders ragged.
//!
//! **unmeasured**: how seeds beyond 32 bits fold into the random's seed.

use std::simd::f64x4;

use unastar_noise::features::JavaState;
use unastar_noise::features::java_blocks::states;
use unastar_noise::noise::{NoiseRandom, PerlinNoise};
use unastar_noise::{BlendedNoise, nether_settings::SEA_LEVEL};

use super::cells::Cells;
use super::generated::{NETHER_CLIMATE, bb};
use super::nether::BOUNDS;
use super::rng::BedrockRandom;
use crate::world::ChunkPos;
use crate::world::chunk::BlockStateSpace;
use crate::world::generator::proto::DenseBlocks;

const CELLS: Cells = Cells {
    width: 4,
    height: 8,
};
/// Samples of a column of cells.
const LAYERS: usize = 17;

/// The second stack of a climate noise is sampled this much further out.
const SECOND_STACK_SCALE: f64 = 337.0 / 331.0;

impl NoiseRandom for BedrockRandom {
    fn noise_next_double(&mut self) -> f64 {
        self.next_double()
    }

    fn noise_next_int(&mut self, bound: u32) -> u32 {
        self.next_u32() % bound
    }
}

/// The Nether's noises for one world.
pub(super) struct NetherNoise {
    terrain: BlendedNoise,
    /// What the terrain noise has to exceed in each layer.
    shape: [f64; LAYERS],
    temperature: ClimateNoise,
    humidity: ClimateNoise,
    zoom: BiomeZoom,
}

impl NetherNoise {
    pub(super) fn new(seed: i64) -> Self {
        let level_seed = super::level_seed(seed);
        Self {
            terrain: BlendedNoise::new(
                &mut BedrockRandom::new(level_seed),
                0.25,
                0.375,
                80.0,
                60.0,
                8.0,
            ),
            shape: std::array::from_fn(shape),
            temperature: ClimateNoise::new(level_seed),
            humidity: ClimateNoise::new(level_seed.wrapping_add(1)),
            zoom: BiomeZoom::new(seed),
        }
    }

    /// The samples above the block column (`x`, `z`), a corner of four cells.
    fn corner(&self, x: i32, z: i32) -> [f64; LAYERS] {
        let (x, z) = (f64::from(x), f64::from(z));
        let height = |layer: usize| (layer * CELLS.height) as f64;
        let mut samples = [0.0; LAYERS];
        for (batch, out) in samples[..LAYERS - 1].chunks_exact_mut(4).enumerate() {
            let y = f64x4::from_array(std::array::from_fn(|lane| height(batch * 4 + lane)));
            out.copy_from_slice(&self.terrain.sample_java_4(x, y, z).to_array());
        }
        samples[LAYERS - 1] = self.terrain.sample_java(x, height(LAYERS - 1), z);
        std::array::from_fn(|layer| {
            let density = samples[layer] * 128.0 - self.shape[layer];
            // The top four layers are pulled down to -10.
            let pull = (layer as f64 - 13.0).max(0.0) / 3.0;
            density * (1.0 - pull) - 10.0 * pull
        })
    }

    /// Netherrack, lava sea and air of a chunk.
    pub(super) fn blocks(&self, pos: ChunkPos) -> DenseBlocks {
        let mut blocks = DenseBlocks::filled_with_bounds(bb::AIR, BlockStateSpace::Bedrock, BOUNDS);
        CELLS.chunk(
            pos,
            |x, z| self.corner(x, z),
            |x, y, z, density| {
                if density > 0.0 {
                    blocks.set_block(x, y, z, bb::NETHERRACK);
                } else if i32::from(y) < SEA_LEVEL {
                    blocks.set_block(x, y, z, bb::LAVA);
                }
            },
        );
        blocks
    }

    /// The column (`x`, `z`) in Java's states, from y 0, for Java's structures.
    pub(super) fn java_column(&self, x: i32, z: i32, out: &mut [JavaState]) {
        out.fill(states::AIR);
        let column = CELLS.column(x, z, |x, z| self.corner(x, z));
        for ((state, density), y) in out.iter_mut().zip(column).zip(0..) {
            if density > 0.0 {
                *state = states::NETHERRACK;
            } else if y < SEA_LEVEL {
                *state = states::LAVA;
            }
        }
    }

    /// Biome id of a quart column, before the zoom to blocks.
    pub(super) fn quart_biome(&self, quart_x: i32, quart_z: i32) -> u16 {
        let temperature = self.temperature.sample(quart_x, quart_z);
        let humidity = self.humidity.sample(quart_x, quart_z);
        let distance = |point: &super::ClimatePoint| {
            (temperature - f64::from(point.temperature)).powi(2)
                + (humidity - f64::from(point.humidity)).powi(2)
                + f64::from(point.weight).powi(2)
        };
        NETHER_CLIMATE
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .expect("the packs have Nether biomes")
            .biome
    }

    /// Biome id of one block column.
    pub(super) fn block_biome(&self, x: i32, z: i32) -> u16 {
        let (quart_x, quart_z) = self.zoom.quart(x, z);
        self.quart_biome(quart_x, quart_z)
    }

    /// Biome id of every block column of a chunk, by `z * 16 + x`. They are the
    /// same at every height.
    pub(super) fn biomes(&self, pos: ChunkPos) -> [u16; 256] {
        // The zoom looks one quart beyond the chunk on every side.
        let (qx0, qz0) = (pos.x * 4 - 1, pos.z * 4 - 1);
        let quarts: [[u16; 6]; 6] = std::array::from_fn(|k| {
            std::array::from_fn(|i| self.quart_biome(qx0 + i as i32, qz0 + k as i32))
        });
        std::array::from_fn(|column| {
            let (x, z) = ((column % 16) as i32, (column / 16) as i32);
            let (qx, qz) = self.zoom.quart(pos.x * 16 + x, pos.z * 16 + z);
            quarts[(qz - qz0) as usize][(qx - qx0) as usize]
        })
    }
}

/// The classic Nether's height shape: three waves over the 17 layers, and rock
/// at both ends.
fn shape(layer: usize) -> f64 {
    let wave = (layer as f64 * std::f64::consts::PI * 6.0 / LAYERS as f64).cos() * 2.0;
    let from_end = layer.min(LAYERS - 1 - layer);
    let closed = 4_usize.saturating_sub(from_end) as f64;
    wave - closed.powi(3) * 10.0
}

/// One climate noise: two stacks of two octaves, the higher one drawn first.
struct ClimateNoise([[PerlinNoise; 2]; 2]);

impl ClimateNoise {
    /// Java scales its two stacks by 1.11 for two octaves; BDS by what Java has
    /// for three.
    const AMPLITUDE: f64 = 1.25;

    fn new(seed: u32) -> Self {
        let mut rng = BedrockRandom::new(seed);
        Self(std::array::from_fn(|_| {
            std::array::from_fn(|_| PerlinNoise::new(&mut rng))
        }))
    }

    fn sample(&self, quart_x: i32, quart_z: i32) -> f64 {
        let (x, z) = (f64::from(quart_x) / 128.0, f64::from(quart_z) / 128.0);
        let stack = |[higher, lower]: &[PerlinNoise; 2], x: f64, z: f64| {
            lower.sample_java(x, 0.0, z) * 2.0 / 3.0
                + higher.sample_java(x * 2.0, 0.0, z * 2.0) / 3.0
        };
        let scale = SECOND_STACK_SCALE;
        (stack(&self.0[0], x, z) + stack(&self.0[1], x * scale, z * scale)) * Self::AMPLITUDE
    }
}

/// The Voronoi zoom that ended Java's biome layers up to 1.14: each quart has a
/// point near its corner, and a block belongs to the nearest one.
struct BiomeZoom {
    seed: i64,
}

impl BiomeZoom {
    /// Number of this layer, which its random is seeded with.
    const LAYER: i64 = 10;

    fn new(world_seed: i64) -> Self {
        let layer = (0..3).fold(Self::LAYER, |seed, _| Self::mix(seed, Self::LAYER));
        Self {
            seed: (0..3).fold(world_seed, |seed, _| Self::mix(seed, layer)),
        }
    }

    /// One step of the layers' random, with `salt` added.
    fn mix(seed: i64, salt: i64) -> i64 {
        seed.wrapping_mul(
            seed.wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407),
        )
        .wrapping_add(salt)
    }

    /// Where the point of a quart lies, in quarts from its corner.
    fn point(&self, quart_x: i32, quart_z: i32) -> [f64; 2] {
        let (x, z) = (i64::from(quart_x) * 4, i64::from(quart_z) * 4);
        let first = [x, z, x, z].into_iter().fold(self.seed, Self::mix);
        let second = Self::mix(first, self.seed);
        [first, second].map(|draw| (draw >> 24).rem_euclid(1024) as f64 / 1024.0 * 0.9 - 0.45)
    }

    /// The quart whose biome the block column (`x`, `z`) has.
    fn quart(&self, x: i32, z: i32) -> (i32, i32) {
        let (qx, qz) = ((x - 2) >> 2, (z - 2) >> 2);
        let offset = |v: i32| f64::from((v - 2) & 3) / 4.0;
        let (fx, fz) = (offset(x), offset(z));
        let distance = |&(dx, dz): &(i32, i32)| {
            let [px, pz] = self.point(qx + dx, qz + dz);
            (fx - f64::from(dx) - px).powi(2) + (fz - f64::from(dz) - pz).powi(2)
        };
        let (dx, dz) = [(0, 0), (0, 1), (1, 0), (1, 1)]
            .into_iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .expect("four quarts are around a block");
        (qx + dx, qz + dz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::generator::parity::DimensionFixture;

    /// Blocks BDS only puts where the noise has rock.
    const ROCK: [&str; 7] = [
        "netherrack",
        "quartz_ore",
        "nether_gold_ore",
        "magma",
        "blackstone",
        "gravel",
        "ancient_debris",
    ];

    /// 100 chunks from five places of BDS's seed-12345 Nether and the middle 64 of
    /// two others, before caves and features: rock is rock, the sea is lava and
    /// what is open has no rock in it. BDS calculates in 32 bits, which decides a
    /// handful of blocks.
    #[test]
    fn the_terrain_is_that_of_bds() {
        // Measured: what BDS's arithmetic in 32 bits decides otherwise.
        for (seed, most) in [(12345, 9), (0, 16), (1, 9)] {
            let fixture = DimensionFixture::load(seed, "nether").unwrap();
            let noise = NetherNoise::new(fixture.seed);
            let (mut wrong, mut caves) = (0, 0);
            for chunk in &fixture.chunks {
                let blocks = noise.blocks(chunk.pos);
                for i in 0..256 * fixture.height {
                    let (y, z, x) = (i >> 8, i >> 4 & 15, i & 15);
                    let bds = fixture.block(chunk, x, y, z);
                    match blocks.get_block(x as u8, y as i16, z as u8) {
                        bb::NETHERRACK => caves += u32::from(bds == "air"),
                        bb::LAVA => wrong += u32::from(bds == "air" || ROCK.contains(&bds)),
                        _ => wrong += u32::from(ROCK.contains(&bds)),
                    }
                }
            }
            println!("seed {seed}: {wrong} wrong blocks, {caves} carved by BDS");
            assert!(wrong <= most, "seed {seed}: {wrong} wrong blocks");
        }
    }

    #[test]
    fn the_biomes_are_those_of_bds_to_the_block() {
        let fixture = DimensionFixture::load(12345, "nether").unwrap();
        let noise = NetherNoise::new(fixture.seed);
        let (mut columns, mut wrong) = (0, 0);
        for (pos, bds) in &fixture.biomes {
            let ours = noise.biomes(*pos);
            columns += ours.len();
            wrong += ours
                .iter()
                .zip(bds)
                .filter(|(a, b)| u32::from(**a) != **b)
                .count();
        }
        assert_eq!(columns, 384 * 256);
        assert!(
            wrong <= 15,
            "{wrong} of {columns} columns have another biome"
        );
    }

    /// What Java's structures ask for is the terrain that is there.
    #[test]
    fn a_column_is_the_one_of_its_chunk() {
        let noise = NetherNoise::new(-7);
        let pos = ChunkPos::new(-3, 5);
        let blocks = noise.blocks(pos);
        for (x, z) in [(0, 0), (3, 15), (9, 4), (15, 7)] {
            let mut column = [states::AIR; 256];
            noise.java_column(pos.x * 16 + x, pos.z * 16 + z, &mut column);
            for (y, state) in column.iter().enumerate() {
                let block = blocks.get_block(x as u8, y as i16, z as u8);
                assert_eq!(
                    crate::world::java_states::as_bedrock(*state),
                    block,
                    "y {y}"
                );
            }
        }
    }
}
