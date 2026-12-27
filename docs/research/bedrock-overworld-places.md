# Where BDS shows the Overworld biomes and structures no fixture has

For session W2 of the verification backlog ("natural chunks of the missing biomes"). The places are in
[bedrock-overworld-places.json](bedrock-overworld-places.json): per seed the nearest place of every
Overworld biome (`wide` true: the same biome 32 blocks around it, 80 for cave biomes) and up to three starts of every
abandoned camp and of the trail ruins. `tools/bds-sweep/overworld_sites.py` calculates them from the climate alone,
for any seed.

## How far they can be trusted

| Checked against BDS 1.26.51 | Result |
|---|---|
| Biomes of the 22 Overworld chunks saved with a seed-12345 fortress session, every quarter position | 32,603 of 33,792 (96.5 %) before the zoom to blocks was known, 33,481 with it: all but 5 of the others are in the sky, where a saved world repeats the biomes below ([bedrock-same-seed-overworld.md](bedrock-same-seed-overworld.md)) |
| The seven places `/locate biome` named at seed 12345 (desert, ice plains, cold taiga, plains, forest, savanna, cold beach) | seven of seven |
| `sulfur_caves`, `dappled_forest`, whose climate is Java 26.3's (below) | the biomes BDS saved at both places, at seeds 12345 and 1 |
| Starts of camps and trail ruins | 32 of 32 places `/locate structure` named, see below. In a world of ours 31 are built: the ruin at 610, 30 of seed 12345 starts at y 79, where our lush caves still are and BDS has mega taiga down to y 75, one of its ragged borders |
| `deep_warm_ocean` | `/locate biome` does not know it: BDS never generates it |

Java 26.3's climate points differ from those of the pinned 1.21.11 in 93 of 7,594: 92 of `plains` became
`dappled_forest` (cool, dry, not low weirdness), and one is new, `sulfur_caves` (continentalness -0.19 to 0.55, erosion
over 0.45, depth 0.2 to 0.9, weirdness -1.1 to -0.85). `deep_warm_ocean` has no point in either; warm water has no deep kind.

## Camps and trail ruins follow Java's random

BDS places everything in the Nether and the End with its 32-bit Mersenne Twister, but these two structure sets with
Java's 48-bit random. Checked against the saved blocks of seeds 12345 and 1 (test `jigsaw_structures_are_those_of_bds`):

| What | Seeded with | Match |
|---|---|---|
| Chunk of the start | cell of the grid and salt | 32 of 32 |
| Which camp, where the biome suits several | start chunk | 9 of 9 |
| Rotation, first piece, all further pieces | start chunk, anew | 98 of 98 pieces |
| Weathered gravel and mud bricks | the block's position | 3,690 of 3,690 |
| Suspicious gravel | world seed and the piece's position | 176 of 176 |
| Loot seeds of gravel, chests and barrels | not found | none |

`/locate` answers with the middle of the first piece, `(min + max) / 2`, which can lie in the chunk before the start's.
The sulfur caves' bands are Java's noise as well (`minecraft:sulfur_cave_gradient`, first octave -5): where it gives neither
sulfur nor cinnabar, 96 of 90,994 blocks have one of them.

**Not found:** the loot seeds. Two runs agree on them, so there is a rule. Tried on 394 of them: the chunk's population random
(700 draws, whole and shifted right by one, as for the chests of fortresses and end cities), Java's decoration and
feature seeds with both of its randoms, the position's random in both kinds, the random of the suspicious gravel read on.

**Not found:** the noise behind the coarse dirt of dappled forests and the depth of the soil. None of Java's named noises, no octave
0 to 87 of the world seed's Mersenne Twister (improved or simplex, 8 scales) and no stack of 1 to 8 octaves from the 36th
to the 45th separates coarse dirt from grass at both seeds.

## What to save (session W2, done but for the camps' chunks)

Seed 12345 has all of them but some camps; those are at seed 1. A `DEFAULT` world, random ticks at 0.

1. For each entry of `"12345"."biomes"`: 3 x 3 chunks around (`x`, `z`), the columns as `bds_1_26_51_seed_12345.json` holds
   them, and the biomes of all heights for the four cave biomes. **First `dappled_forest` and `sulfur_caves`**, with every
   block (`region_fixture.py`), at both seeds: nothing about them was ever compared.
2. For each entry of `structures`: `/locate structure` from (`x` + 200, `z`), then every block with block entities of the 5 x 5 chunks around
   the first start (9 x 9 for the trail ruins). A camp of `taiga` can stand in `cold_taiga`, one of `mega_taiga` in
   `redwood_taiga_mutated`: which of the two BDS takes is part of the question.
3. `/locate biome minecraft:deep_warm_ocean`, and `minecraft:sulfur_caves` and `minecraft:dappled_forest` from ten points each, at both seeds.
4. `/place feature` of `minecraft:sulfur_pool_with_potent_sulfur`, `minecraft:red_shrub_single_block_feature` and each poplar tree, 20 times
   on grass, if a slot has time left.
