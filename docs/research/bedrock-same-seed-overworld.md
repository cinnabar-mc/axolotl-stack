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
random at the position of the corner (counted in cells), xor the world seed itself. `bedrock/biome_zoom.rs`.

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

## Base rocks, half found

- **Deepslate** at y 1 to 7 is `f < 1 - y / 8`, with `f` the first float of a *positional Xoroshiro* random at the block, as in
  Java's vertical gradient. With a fitted key this is right for 99.99 % of the stone and deepslate of 60 chunks at each seed. Keys that work:
  low `0xeec5b2d53aa4a092`, high `0xd7345015ec3d8fd2` at seed 12345; `0xb2447792945d8d4e`, `0xfd0a24417d4e4c78` at seed 1 (one of many
  equal ones each, as the first float does not depend on all bits).
  **Not found: how the key follows from the seed.** Excluded: the hashes of 24 names (`minecraft:deepslate`, `deepslate`, ...)
  by MD5, SHA-256, FNV-1, FNV-1a and Java's string hash on the world's factory, its later forks, swapped halves, and pairs
  of draws of the world seed's Mersenne Twister and 48-bit random. So `bedrock/geology.rs` still draws its own.
  A trap: a wrong key can be right for 98 % of the blocks. Only 99.9 % or more counts.
- **Bedrock** is 2 to 5 thick, each a quarter of the 205,000 columns counted, in one piece. Not found: the draw. Not positional Xoroshiro
  or 48-bit by those names, nor the first 600 draws of six chunk seeds.

## What to ask BDS 1.26.71 next

1. **Drift**: `overworld.py run` with three places of seed 12345 on 1.26.71, then `carved` with chunks of the fixture. Equal
   files mean that all of this holds there. Nothing here was measured on 1.26.71.
2. **Deepslate's key and the bedrock's draw**: one chunk each at the seeds 0, 1, 2, 3, 4, 2^32 and -1. Keys of neighbouring
   seeds show whether the seed enters by xor, by sum or through a mix.
3. **Ties of the climate**: the 29 chunks are known; more need only the biomes of chunks whose corners tie, which the climate tells.
4. **A third seed above 32 bits** (8589934597) for the carvers and the zoom. The zoom takes the whole seed by the evidence of
   its formula, the carvers the low half by that of the End; neither was seen above 32 bits in the Overworld.
5. **Structures**: which of ancient city, mineshaft, stronghold and trial chambers stands in each of the 94 chunks (`/locate`).
6. **Nether caves**: still open. The Overworld's new rules (bound 40, ceiling) were tried there as well; see
   [nether-end-seeding-bds-1.26.51.md](nether-end-seeding-bds-1.26.51.md).
