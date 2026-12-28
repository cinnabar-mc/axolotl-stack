//! The rocks under everything: bedrock at the ends of the world, and deepslate in place of stone.
//!
//! BDS's block for block. Right for every block counted: the Overworld's in 3,108 chunks of eleven seeds, the Nether's
//! in 228 of three (`docs/research/bedrock-same-seed-overworld.md`, "Base rocks").

use std::ops::Range;

use unastar_noise::random_hashes::DEPTH_BASED_LAYER;
use unastar_noise::xoroshiro::PositionalRandomFactory;

use super::generated::bb;
use super::rng::BedrockRandom;
use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::proto::DenseBlocks;

/// Above y 0 there is less deepslate the higher it is, and from here on none.
const ONLY_STONE: i32 = 8;

/// The random of a chunk's bedrock. It knows the place alone: every world has the same bedrock.
fn bedrock_random(pos: ChunkPos, [x, z]: [u32; 2]) -> BedrockRandom {
    let place = (pos.x as u32).wrapping_mul(x);
    BedrockRandom::new(place.wrapping_add((pos.z as u32).wrapping_mul(z)))
}

/// What a draw for each column says, by `x * 16 + z`: `least` and up to `bound - 1` more.
fn thickness(random: &mut BedrockRandom, least: i32, bound: i32) -> [i32; 256] {
    std::array::from_fn(|_| least + random.next_int(bound))
}

/// Bedrock at the bottom and at the top of the Nether.
pub(super) fn nether(blocks: &mut DenseBlocks, bounds: Range<i32>, pos: ChunkPos) {
    // The low halves of the numbers Java mixes chunk positions with.
    let mut random = bedrock_random(pos, [0x9939_f508, 0xf156_5bd5]);
    let floor = thickness(&mut random, 2, 4);
    let roof = thickness(&mut random, 1, 5);
    for (column, (floor, roof)) in floor.into_iter().zip(roof).enumerate() {
        let below = bounds.start..bounds.start + floor;
        for y in below.chain(bounds.end - roof..bounds.end) {
            blocks.set_block(
                (column >> 4) as u8,
                y as i16,
                (column & 15) as u8,
                bb::BEDROCK,
            );
        }
    }
}

/// The Overworld's.
pub(super) struct BaseRocks {
    deepslate: PositionalRandomFactory,
}

impl BaseRocks {
    pub(super) fn new(seed: i64) -> Self {
        Self {
            deepslate: PositionalRandomFactory::new(seed).fork_from_hash(DEPTH_BASED_LAYER),
        }
    }

    fn is_deepslate(&self, x: i32, y: i32, z: i32) -> bool {
        y <= 0 || self.deepslate.at(x, y, z).next_float() < 1.0 - y as f32 / ONLY_STONE as f32
    }

    pub(super) fn apply(&self, blocks: &mut DenseBlocks, pos: ChunkPos) {
        // Not Java's numbers, but theirs with digits missing.
        let mut random = bedrock_random(pos, [341_872_712, 132_899_541]);
        let floor = thickness(&mut random, 2, 4);
        for (column, floor) in floor.into_iter().enumerate() {
            let (x, z) = ((column >> 4) as u8, (column & 15) as u8);
            let (block_x, block_z) = (pos.x * 16 + i32::from(x), pos.z * 16 + i32::from(z));
            for y in MIN_Y..ONLY_STONE {
                if y < MIN_Y + floor {
                    blocks.set_block(x, y as i16, z, bb::BEDROCK);
                } else if blocks.get_block(x, y as i16, z) == bb::STONE
                    && self.is_deepslate(block_x, y, block_z)
                {
                    blocks.set_block(x, y as i16, z, bb::DEEPSLATE);
                }
            }
        }
    }
}

/// Keeps the stream of [`first`] apart from the surfaces' stream.
pub(super) const SALT: u32 = 0x6261_7365;

/// The Overworld's in worlds of version 1 and 2: as thick and as mixed as BDS's, at places of our own.
pub(super) fn first(blocks: &mut DenseBlocks, rng: &mut BedrockRandom) {
    for z in 0..16 {
        for x in 0..16 {
            let thickness = 2 + rng.next_int(4);
            for y in MIN_Y..=0 {
                if y < MIN_Y + thickness {
                    blocks.set_block(x, y as i16, z, bb::BEDROCK);
                } else if blocks.get_block(x, y as i16, z) == bb::STONE {
                    blocks.set_block(x, y as i16, z, bb::DEEPSLATE);
                }
            }
            for y in 1..ONLY_STONE {
                if blocks.get_block(x, y as i16, z) == bb::STONE && rng.next_int(8) >= y {
                    blocks.set_block(x, y as i16, z, bb::DEEPSLATE);
                }
            }
        }
    }
}
