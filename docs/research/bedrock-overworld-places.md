# Where BDS shows the Overworld biomes and structures no fixture has

For session W2 of the verification backlog ("natural chunks of the missing biomes"). The places are in
[bedrock-overworld-places.json](bedrock-overworld-places.json): per seed the nearest place of every
Overworld biome (`wide` true: the same biome 32 blocks around it, 80 for cave biomes) and up to three starts of every
abandoned camp and of the trail ruins. `tools/bds-sweep/overworld_sites.py` calculates them from the climate alone,
for any seed.

## How far they can be trusted

| Checked against BDS 1.26.51 | Result |
|---|---|
| Biomes of the 22 Overworld chunks saved with a seed-12345 fortress session, every quarter position | 32,603 of 33,792 (96.5 %); the rest lie on borders, which BDS makes ragged |
| The seven places `/locate biome` named at seed 12345 (desert, ice plains, cold taiga, plains, forest, savanna, cold beach) | seven of seven |
| `sulfur_caves`, `dappled_forest` | not yet: their climate is Java 26.3's, see below |
| Starts of camps and trail ruins | not yet: the grid is the one that fits 212 of 212 places in the Nether and the End |

Java 26.3's climate points differ from those of the pinned 1.21.11 in 93 of 7,594: 92 of `plains` became
`dappled_forest` (cool, dry, not low weirdness), and one is new, `sulfur_caves` (continentalness -0.19 to 0.55, erosion
over 0.45, depth 0.2 to 0.9, weirdness -1.1 to -0.85). `deep_warm_ocean` has no point in either; warm water has no deep kind.

## What to save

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
