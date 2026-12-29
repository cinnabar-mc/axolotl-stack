# The same Overworld from the same seed

How BDS 1.26.51 gets from its climate and noise to biomes, caves and ravines, as far as saved worlds show it. Black-box
throughout: a rule builds blocks from the seed alone and is counted against the blocks BDS saved.

**Data.** Two worlds from session W2 (`tools/bds-sweep/overworld.py`): 2,042 whole chunks at seed 12345 and 764 at seed 1. 27
chunks of each are committed (`crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_carved.json` and `..._seed_1_carved.json`),
cut by `overworld.py carved`. Those were chosen for many caves and ravines and few blocks no carver explains, so they
say how exact the carvers are, not how many blocks of a world structures open.

## What was wrong

The noise was not. Terrain, noise caves and aquifers from Java's exact noise (decision 0053) already are BDS's: in 1,698 of the
2,042 chunks not one block that BDS has as bare rock was open in ours. What differed was the carvers and the biomes' borders.

| Whole chunks, seeds 12345 and 1 | Before | Now |
|---|---:|---:|
| Blocks up to y 59 with BDS's biome | 93 to 94 % (every fifth chunk) | 99.98 % |
| Chunks with every such biome right | not counted | 2,777 of 2,806 |
| Blocks carvers open that are rock in BDS | about 40 % of ours (the old rules rebuilt, seed 12345) | 0.1 % |

## Biomes: a zoom from 8 blocks

BDS asks the climate every 8 blocks along each axis. A block has the biome of the nearest of the 8 points around it, and each
point is moved off its corner by `(f - 0.5) * 0.9` cells along x, y and z. The three `f` are the first floats of Java's 48-bit
random at the position of the corner (counted in cells), xor the low 32 bits of the world seed, without a sign. `bedrock/biome_zoom.rs`.

How it was found, since earlier attempts had failed on the assumption of Java's cells of 4:

1. Biome changes along an axis repeat every 8 blocks, most of them 4 blocks from a multiple of 8.
2. With cells of 8, the biome of all but 58 of 540,000 blocks is that of one of the 8 corners.
3. The points of 1,500 corners were fitted to the blocks around them. They are uniform within 0.45 cells and good to 0.05.
4. That is enough to tell randoms apart by correlation: 0.98 for the right one, 0.33 for the best of 1,367 others. Java's
   own (its 64-bit congruential generator, coordinates in cells, quarts or blocks) is excluded for every seed there is.

In the 29 chunks that differ a corner's climate lies on the edge between two biomes: an exact tie, or a value one ten-thousandth
off. **Not found:** which biome wins a tie.

Above the topmost sub-chunk that has a block, a saved world repeats the biomes of the one below. We do not copy that.

## Carvers of the Overworld

Three carvers share one random per source chunk, `(x * a + z * b) ^ seed` (known before). All draws are in
`bedrock/overworld_carvers.rs`. New, each with what showed it:

| Rule | Evidence |
|---|---|
| The number of caves is `r(r(r(40) + 1) + 1)`, not 15 | tunnels were right or wrong as a whole, and after the first wrong start all later ones were wrong. 40 meets 165 of 169 bounds on the true number, the next best bound 137 |
| Tunnels do not use the radius multipliers, though they are drawn; rooms do | best fit of 46 tunnels: 1.0 and 1.0 for 45 of them. Wrong blocks fall from 97,000 to 370 |
| `height_limit` is a ceiling too: the extra carver opens nothing above y 39 | 2,063 blocks opened at y 39, 88 at y 40 |
| What an opened block becomes is the aquifer's to say, barriers stay rock | of 47,700 blocks on barriers within reach 21 are open. Air, water and lava are where the aquifer has them |
| One chunk in 100 starts a ravine, on the same random | 15 of the 26 chunks so drawn hold a tall opening, 13 % of all do |
| Ravine: start at y 10 to 67, length `120 - r(30)`, thickness `3 f + 3 f`, 4 times as high as wide | length: 25 of 25 fitted ravines to the block. Together: 467,000 blocks right, 1,200 wrong |
| Heights share a width in runs, 128 of them; those above y 65 have the last one's | rows of the walls, one by one |
| Positions are 32-bit floats | wrong blocks of caves 420 with 64 bits, 362 with 32 |

Carved blocks right and wrong, from the code itself: 930,424 and 824 at seed 12345, 349,704 and 552 at seed 1. BDS has 441,558 and
256,916 more open blocks. At seed 12345 73 % of them lie in 94 chunks, 1,137 chunks have fewer than 5. The few looked at are straight
corridors and halls, so structures, which we do not build there; which ones was not looked up.

## Base rocks

Both rules are right for every block counted: 3,108 chunks of eleven seeds (12345, 1, 0, 2, 3, 4, -1, -7, 2^32, 2^32 + 1, 8589934597), two
of them on 1.26.51 as well.

- **Bedrock does not depend on the seed.** A Mersenne Twister seeded with `x * 341872712 + z * 132899541` (chunk x and z, 32 bits)
  gives each column `2 + draw % 4` blocks, x before z. Found because the seeds 0, 1 and 2 have the same floors; chunk (0, 0), where any
  mix of the position is 0, then showed the draws. The two numbers are the only 32-bit seeds, tried from 0 up, that give the
  first 40 columns of the chunks (1, 0) and (0, 1).
- **The Nether's** floor is the same with `x * 341873128712 + z * 132897987541`: the first 256 draws, `2 + draw % 4`. The roof is the next 256,
  `1 + draw % 5`. 228 of 228 chunks at the seeds 12345, 1 and 0.
- **Deepslate** at y 1 to 7 is `f < 1 - y / 8`, `f` being the first float of Java's positional Xoroshiro random named
  `minecraft:depth_based_layer`, from all 64 bits of the seed. 0 of 4.1 million blocks of stone and deepslate are wrong. A trap on the
  way: with a wrong name up to 98 % are right.

## Dry hollows under the sea's level

The noise places all the water. Ground it leaves dry below y 62 stays dry in BDS and has the biome's top block: 1,982 such
columns out of reach of the carvers, in 94 chunks at both seeds, most of them grass over dirt, none of them sea floor. 158 have
water above now, which features can bring. Our surface builder used to fill every such column up to the sea's level and gave it
the ground of shallow water. The sea's floor under an iceberg touches ice, not water, and stays sea floor: taking it for dry land
more than doubled the error of the blocks' amounts in a deep frozen ocean (0.021 to 0.052).

In 27 chunks with many caves at seed 12345, blocks that hold air, water or lava in both but not the same went from 1,233 to 949.
Most of the rest is water and lava that flows later.

## 1.26.71

Eleven worlds of BDS 1.26.71, 25 to 100 chunks each, and four more around ice caves.

| | |
|---|---|
| Same as 1.26.51 (97 chunks at seed 12345) | every biome, every block of base rock, all caves and ravines but what two runs of one version also differ in |
| Carvers at the new seeds | 165,024 blocks right, 267 wrong, all but 8 of them around x 4000, z -4000 at the seeds -1 and 8589934597; why is not looked into |
| The zoom of the biomes | takes the **low 32 bits** of the seed, unsigned. With all 64 bits 5.8 % of the blocks are wrong at seed -1, with 32 none |
| Ores | the packs rewrite some 25 rules and add 56: coal and the clay of lush caves lie elsewhere |
| **A new biome, `ice_caves` (196)** | generated in ordinary worlds. One entry of the climate table: temperature up to -0.8, continentalness up to -0.19, depth 0.2 to 0.9, weirdness 0.5 to 1, humidity and erosion open. Fitted at the seeds 4 and 12345 (15 of 44,861 corners wrong), then 10 of 43,815 at 1 and 7. The bounds at -0.8, -0.19, 0.2 and 0.5 are sharp, the others have room: depth to 0.9 or more, weirdness to 0.88 or more |

Climate ties: in the two that were clear the entry that comes first in the list won. That is too few to call it a rule.

## The whole pipeline

With features and all, seed 12345, measured by `crates/unastar/tests/bedrock_worldgen.rs`:

| | Version 2 | Version 3 |
|---|---:|---:|
| Columns with BDS's height of ground (68 chunks) | 96.64 % | 97.70 % |
| Mean error of that height, blocks | 0.315 | 0.126 |
| Columns with BDS's surface biome | 99.50 % | 99.97 % |
| Columns with BDS's top block | 88.99 % | 88.91 % |
| Error of the blocks' amounts | 0.0262 | 0.0066 |
| Open cells below y 0 that are open in BDS (13 chunks) | 5,605 of 10,221 | 9,636 of 10,221 |
| Exact blocks of trees in a roofed forest | 789 of 1,828 | 694 of 1,828 |
| Trail ruins and camps found where BDS has them | 31 of 32 | 32 of 32 |

The top block and the trees are lower because other trees stand near the borders that moved. A rule's trees share one random, so
one attempt that goes another way changes those after it. Asking for the biome at the surface, as we do, fits BDS best of six heights
tried: of the first trees in chunks where it matters 130 of 180 are right, against 126 for the block of the ground.

These rules are in the compiled-in generator (feature `bedrock-worldgen`). `RuntimeBedrock`, which reads the packs at the start and is
what the server uses without that feature, has none of them.

## What is open

1. The generator reads the packs of 1.26.51. Those of 1.26.71 bring the ice caves' surface and features and the new ores.
2. More ties of the climate, for which entry wins.
3. Which structures stand in the 94 chunks with most unexplained holes (`/locate`).
4. The soil's depth. The bedrock's stream has not ended after its 256 draws, and may well go on there; not looked at.
5. The Nether's caves. Its chunk seed above was tried for them too, alone, xor and plus the world seed: no.
