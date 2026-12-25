//! The Nether's ores. The packs only list the soul sand of the valleys.
//!
//! Amounts, vein sizes and heights are counted in 100 BDS chunks of seed 12345
//! (`tests/fixtures/bds_1_26_51_seed_12345_nether.json`), with the vein shape BDS
//! has in the Overworld: how much of the rock at each height is ore, divided by
//! what one vein of that size fills. They are the same in all five biomes, also
//! in the basalt deltas, where Java doubles quartz and gold.
//!
//! Ancient debris is the first thing BDS draws from a chunk's population seed:
//! 2,827 of the 3,306 blocks in 768 chunks of three seeds lie where these draws
//! put them. What places the others is not known.
//!
//! **unmeasured: to confirm by BDS fixture**: the random of the veins, so where
//! they lie.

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

/// Ancient debris: veins per chunk, most blocks of one, lowest height and number
/// of heights.
const DEBRIS: [(i32, i32, i32, i32); 2] = [(2, 3, 8, 16), (3, 2, 8, 112)];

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
}

/// Place the ancient debris from the chunk's population seed. A vein's first
/// block lies at its start, each further one two random steps further away.
pub(super) fn place_debris<W: BlockWorld>(world: &mut W, origin: BlockPos, population_seed: u32) {
    const STEPS: [(i32, i32, i32); 6] = [
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
        (-1, 0, 0),
        (1, 0, 0),
    ];
    let mut rng = BedrockRandom::new(population_seed);
    rng.skip(1);
    for (veins, most, lowest, heights) in DEBRIS {
        for _ in 0..veins {
            let x = origin.x + rng.next_int(16);
            let y = lowest + rng.next_int(heights);
            let start = BlockPos::new(x, y, origin.z + rng.next_int(16));
            for block in 0..rng.next_int(most + 1) {
                let at = (0..2 * block).fold(start, |at, _| {
                    let (dx, dy, dz) = STEPS[rng.next_int(6) as usize];
                    at.offset(dx, dy, dz)
                });
                // It never shows.
                let shows =
                    (STEPS.iter()).any(|&(dx, dy, dz)| bb::air(world.get(at.offset(dx, dy, dz))));
                if bb::nether_base_stone(world.get(at)) && !shows {
                    world.set(at, bb::ANCIENT_DEBRIS);
                }
            }
        }
    }
}

fn start(rng: &mut BedrockRandom, origin: BlockPos, heights: &RangeInclusive<i32>) -> BlockPos {
    let (x, z) = (rng.next_int(16), rng.next_int(16));
    let y = rng.next_int_inclusive(*heights.start(), *heights.end());
    BlockPos::new(origin.x + x, y, origin.z + z)
}
