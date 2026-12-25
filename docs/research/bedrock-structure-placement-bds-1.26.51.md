# Where BDS puts the Overworld structures it builds in code

From session W3 of the [verification backlog](verification-backlog.md): `/locate structure` asked at seeds 12345, 987654321 and -7
(`crates/unastar/tests/fixtures/bds_1_26_51_overworld_structures.json`, `tools/bds-sweep/code_structures.py`). Seeds 12345 and 987654321
were asked twice with the same answers. All randoms are the 32-bit Mersenne Twister. "Cell" and "salt" are those of
`bedrock/placement.rs`; range is how many chunks of a cell a start may lie in.

| Kind | Chunks per cell, range, salt | Draws per axis | Places that fit | Biomes |
|---|---|---|---:|---|
| Village | 34, 26, 10387312 | mean of two | 85 of 85 | the one in the middle |
| Pillager outpost | 80, 56, 165745296 | mean of two | 72 of 72 | the middle: a village's and the mountains' |
| Desert and jungle temple, igloo, swamp hut | 32, 24, 14357617 | one | 158 of 158 | the middle |
| Monument | 32, 27, 10387313 | mean of two | 64 of 64 | deep ocean everywhere within 16 blocks |
| Woodland mansion | 80, 60, 10387319 | mean of two | 19 of 19 | dark forest or pale garden within 32 blocks |
| Shipwreck | 24, 20, 165745295 | one | 85 of 85 | ocean, or beach within 12 blocks; not whole, see below |
| Ocean ruin | 20, 12, 14357621 | one | 99 of 99 | the middle |
| Buried treasure | 4, 2, 16842397 | mean of two | 74 of 74 | a beach in the middle |
| Ancient city | 24, 16, 20083232 | mean of two | 63 of 63 | not fitted (deep dark, below ground) |
| Ruined portal | 40, 25, 40552231 | one | 123 of 123 | any |

All of them are named as the middle of their chunk. `/locate` takes the first fitting cell in square rings, by x and then by z, as it does in
the Nether and the End.

**Mineshafts** have no grid. A chunk's random is seeded with `(x * a) ^ (z * b) ^ seed`, a and b the first two draws of the world's random
shifted right by one. One draw is thrown away; the next has to be under 0.004 and the one after, modulo 80, less than the greater
distance in chunks from (0, 0). Any biome will do. 123 of 123 questions, and all 145 chunks with rails in two older saved worlds lie by one.

**Strongholds** are of two kinds (40 of 41 places; the corner of the chunk plus 2 is named):

- 32 of 32 on a grid of 200 chunks: the random is seeded with the middle of the cell, `(200 cx + 100) * 784295783249 +
  (200 cz + 100) * 827828252345 + seed + 97858791`; two draws below 100, each plus 50, are the place, and a third under 0.25 decides.
- Three below villages. From the world's random an angle (first draw) and a distance of 40 plus the second modulo 16 chunks. The first
  village site in the 16 x 16 chunks around that point takes the stronghold. While there is none, the angle grows by an eighth of a turn
  and the distance by 4; after one, by three tenths of a turn and 8. The one miss: our climate gives (87, -14) of seed -7 a village
  and BDS names another place.

## Biomes, how well they are known

The middle's biome comes from the committed climate, which is BDS's at 96.5 % of all places. Sites BDS passed over although their biome
fits: village 8 of 297, temple 12 of 1,935, outpost 1 of 160, ruin 2 of 726, treasure 3 of 1,555, monument 2 of 1,337, mansion none of 2,741.

**Not found:** what keeps a shipwreck away from 36 of 116 sites with ocean all around. Not the biome, the next five draws of the cell, a site of
any other kind nearby, or the climate that shapes the sea floor.

## Stronghold pieces

Solved whole for the three saved ones, all below villages (`bds_1_26_51_strongholds.json`): 752 pieces, their heights, 28 of 28 chests in their
room, 86,528 of 86,607 stone bricks inside a piece. Java's assembly with these differences:

- The random is the chunk's population random, `((x * a) + (z * b)) ^ seed` with a and b odd, behind its first draw.
- A piece makes its rooms with a **copy** of the random, and each of its doors starts from that copy again. So the rooms at the doors of one
  piece repeat (left, chest, left ...), as far as "not the same kind twice" lets them. Only the choice of the next piece moves the random on.
- The portal room weighs 10, not 20; all weights together are 135.
- A filler corridor can be one block long: Java's loop over its length goes on down to 0.

The blocks of a chunk come from the same population random from its first draw on, piece by piece in Java's order. All bricks of the three
portal rooms are as cracked, mossy or infested as drawn, and all 36 frames have or lack their eye.

Not known: what BDS does when a layout has no portal room (none of the three), and whether the strongholds of the grid are made the same way
(none is saved). `/locate` names the nearest one for 143 of 153 questions; the other ten are open.

## Mineshaft pieces

Java's assembly on the chunk's random, read on, with two differences: the room's size is drawn z, y, x, and one draw after it is unused. The
move below sea level is Java's. Four saved shafts: 183 of 198 corridors have BDS's wood in them.
