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

## Village and outpost pieces: how far it is known

From the chunks saved around all 85 villages of the three seeds. The random is the one that drew the start chunk, read on (four draws for
the place, then number 5 and so on). BDS's templates are those of Java 1.14: a jigsaw has one attachment name and no priorities.

| What | Rule | Match |
|---|---|---|
| Rotation, villages and outposts | fifth draw modulo 4, quarter turns; the first piece turns about the corner of the start chunk | 85 of 85 villages, 3 of 3 outposts |
| Town centre | seventh draw modulo the weights below | plains 46 of 46, snowy 10, taiga 14, savanna 12, desert 3 |
| Sixth draw | not known; perhaps whether the village is abandoned | |

Weights are Java's divided by 50, without the zombie villages: plains 1, 1, 1, 1 (fountain first), snowy 2, 1, 3, savanna 2, 1, 3, 3, taiga 2, 2. For
desert 3 villages are too few.

From the eighth draw on the pieces are drawn, checked at the plains villages (`tools/bds-sweep/code_structures.py save --every village`):

- Every list is shuffled forward: for i from 1 up, swap i with `draw % (i + 1)`. First the connectors of a piece, as they stand in its template.
- At a connector the list of the pool, each piece as often as it weighs. For streets it is Java's (49 entries): the first street is BDS's in 44
  of 46 villages. BDS has one cat in the list where Java has ten and three times nothing.
- Then the rotations, from the list 90, 180, 270, 0 degrees; then for each rotation tried the connectors of the new piece. With that the first
  street has BDS's name and rotation in 39 of 45 villages, and in 28 of 29 where no cat was drawn before it.
- Java's list of fallbacks is not drawn before the rotations.
- **Branch first:** a piece placed gets its own children at once, before the next connector of its parent. So the street after the first one is
  right in 5 of 7 villages.

**Not found:** the list of houses. With Java's list the first house is never BDS's (0 of 13). Of the 711 houses found in the 46 plains villages the small
ones are far more frequent than they weigh, `plains_animal_pen_1` most of all (121, weight 1), and `plains_accessory_1`, the smallest, does not
stand once. So BDS seems to try the list until something fits, an empty entry seems not to end that, and the accessory seems not to be in the list.

## Outposts

An outpost has no jigsaws in BDS. Read from all 72 saved ones (`bds_1_26_51_outposts.json`), with the random of the start chunk read on:

1. The tower's quarter turns, modulo 4. It turns about the corner of the start chunk: 72 of 72.
2. For the quarters south-east, south-west, north-east, north-west: x and z of a feature's corner, modulo 8 each. East and south of the ground
   the turned tower stands on (15 blocks from the chunk's corner, to the side it turned to) plus 20, west and north minus 12.
3. For the same quarters: a fraction under 0.9 puts one there; then its quarter turns, modulo 4, and its kind, modulo 7: cage, cage with a golem,
   cage with allays, logs, targets, two tents. Kind, turns and corner of 220 of 220.

A feature stands on the ground at its middle (205 of 220), and none on water or ice (20 of the 44 drawn and not there).

**Not found:** why the other 24 are missing on dry land, and what the 28 towers stand on that are not on the ground at their middle.
