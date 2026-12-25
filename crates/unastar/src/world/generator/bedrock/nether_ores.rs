//! The Nether's ores. The packs only list the soul sand of the valleys.
//!
//! Amounts, vein sizes and heights are counted in 100 BDS chunks of seed 12345
//! (`tests/fixtures/bds_1_26_51_seed_12345_nether.json`), with the vein shape BDS
//! has in the Overworld: how much of the rock at each height is ore, divided by
//! what one vein of that size fills. They are the same in all five biomes, also
//! in the basalt deltas, where Java doubles quartz and gold.
//!
//! **unmeasured: to confirm by BDS fixture**: the random, so where the veins lie,
//! and how the debris is spread over its tries (only its amount and heights fit).

use std::ops::RangeInclusive;

use super::features::ore;
use super::generated::bb;
use super::molang_noise::MolangNoise;
use super::rng::BedrockRandom;
use super::world::{BlockPos, BlockWorld, Ctx};

/// Veins of one ore in a chunk.
struct Veins {
    count: i32,
    size: i32,
    heights: RangeInclusive<i32>,
    replace: fn(u32) -> Option<u32>,
}

const VEINS: [Veins; 6] = [
    Veins {
        count: 16,
        size: 14,
        heights: 10..=117,
        replace: |id| in_netherrack(id, bb::QUARTZ_ORE),
    },
    Veins {
        count: 10,
        size: 10,
        heights: 10..=117,
        replace: |id| in_netherrack(id, bb::NETHER_GOLD_ORE),
    },
    // Around the lava sea there are more than Java's four.
    Veins {
        count: 4,
        size: 33,
        heights: 27..=36,
        replace: |id| in_netherrack(id, bb::MAGMA),
    },
    Veins {
        count: 2,
        size: 33,
        heights: 23..=26,
        replace: |id| in_netherrack(id, bb::MAGMA),
    },
    Veins {
        count: 2,
        size: 33,
        heights: 5..=36,
        replace: |id| in_netherrack(id, bb::BLACKSTONE),
    },
    Veins {
        count: 2,
        size: 33,
        heights: 5..=36,
        replace: |id| in_netherrack(id, bb::GRAVEL),
    },
];

/// Ancient debris: tries per chunk, most blocks of a try, heights. Java has one
/// try of each kind.
const DEBRIS: [(i32, i32, RangeInclusive<i32>); 2] = [(2, 3, 8..=23), (2, 2, 8..=119)];

fn in_netherrack(id: u32, ore: u32) -> Option<u32> {
    (id == bb::NETHERRACK).then_some(ore)
}

/// Place the ores of the chunk whose lowest corner is `origin`. Each kind has a
/// random of its own, so that none shifts another.
pub(super) fn place<W: BlockWorld>(
    world: &mut W,
    seed: i64,
    origin: BlockPos,
    population_seed: u32,
) {
    let stream = |kind: u32| BedrockRandom::new(population_seed ^ (0x6f72_6573 + kind));
    for (veins, kind) in VEINS.iter().zip(0..) {
        let mut rng = stream(kind);
        let mut ctx = Ctx {
            world: &mut *world,
            rng: &mut rng,
            noise: &MolangNoise,
            seed,
        };
        for _ in 0..veins.count {
            let pos = start(ctx.rng, origin, &veins.heights);
            ore::place(&mut ctx, pos, veins.size, 0.0, veins.replace, bb::air);
        }
    }
    for ((tries, most, heights), kind) in DEBRIS.iter().zip(VEINS.len() as u32..) {
        let mut rng = stream(kind);
        for _ in 0..*tries {
            let pos = start(&mut rng, origin, heights);
            for block in 0..rng.next_int(most + 1) {
                let mut away = || {
                    let (a, b) = (rng.next_float(), rng.next_float());
                    ((a - b) * block as f32).round() as i32
                };
                place_debris(world, pos.offset(away(), away(), away()));
            }
        }
    }
}

fn start(rng: &mut BedrockRandom, origin: BlockPos, heights: &RangeInclusive<i32>) -> BlockPos {
    let (x, z) = (rng.next_int(16), rng.next_int(16));
    let y = rng.next_int_inclusive(*heights.start(), *heights.end());
    BlockPos::new(origin.x + x, y, origin.z + z)
}

/// Ancient debris never shows: none of BDS's 434 blocks touches air.
fn place_debris<W: BlockWorld>(world: &mut W, pos: BlockPos) {
    let around = [
        (1, 0, 0),
        (-1, 0, 0),
        (0, 1, 0),
        (0, -1, 0),
        (0, 0, 1),
        (0, 0, -1),
    ];
    let shows = around
        .iter()
        .any(|&(x, y, z)| bb::air(world.get(pos.offset(x, y, z))));
    if bb::nether_base_stone(world.get(pos)) && !shows {
        world.set(pos, bb::ANCIENT_DEBRIS);
    }
}
