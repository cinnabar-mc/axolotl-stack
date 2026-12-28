# The ender dragon and the end crystal on BDS 1.26.71

Measured on 2026-12-26 on plain BDS, black box, normal difficulty. Two tools: a script probe that reads every dragon
once a tick in the real End (`crates/unastar/src/entity/dragon/testdata/measure/`, up to 24 dragons at once, since any
dragon circles (0, 0)), and `tools/bds-gametest` for what a dragon does in its first ticks. Fixtures are beside them.

## Flight

Recovered from the positions tick by tick; a model with these rules keeps to recorded courses within 0.02 blocks
(`bds-1.26.71-flight.json`, ten courses of 70 to 80 ticks).

| | BDS | Before |
|---|---|---|
| Order in a tick | moves by its old motion, loses 9 % of it across and 10 % of its turning, then steers and moves by the new | one drag of the product |
| Push, climb | 0.06 forward, 0.1 of a climb of at most 0.6 (blocks up for each across) | the same |
| Turn | at most 50 degrees count, by 0.7 / (speed + 1)², of the turning 0.8 x 0.9 = 0.72 is kept | 0.8 kept |
| Coming down | turns by 1 at any speed | the same |
| In a block it cannot break | the new part of its step counts 0.8 | the whole step |
| Points | 8 at 40 blocks (15 over the ground), 4 at 20 (5 over it), whole blocks cut towards 0, around (0, 0), never under 73 | 12 more at 60; half a block off |
| Height | up to 20 more, drawn for each point | the same |

In a flat Overworld the lowest point is about 15, not 73. Why is not known.

**No ring at 60 blocks.** Every point the ten courses aim at is 20 or 40 blocks out. In two runs of 6,100 ticks with
seven dragons each, one without crystals and one with all ten, this is how far out they were each time they turned back
inwards:

| Blocks out | under 20 | 20 to 35 | 35 to 40 | 40 to 45 | 45 to 50 | 50 to 52 | beyond |
|---|---|---|---|---|---|---|---|
| no crystals | 14 | 0 | 359 | 48 | 11 | 1 | 0 |
| ten crystals | 19 | 0 | 345 | 40 | 13 | 0 | 0 |

## What it decides

- **Rounds**: from the point nearest to it one on, always the same way round; one time in eight it turns around (from the
  point six further). A landing puts the direction back.
- **Landing**: one time in three at the end of each way: 97 landings at 284 ends with ten crystals (0.34), 99 at 291 with
  none (0.34), same routes, in the two runs above. (An end: within 10 blocks of a point of the wide ring, between a takeoff
  and the tick it coasts before it comes down.)
  **Crystals change nothing** about where or how it flies.
- **Attack**: else, if a player is within 64 blocks of its perch and in its sight, one time in d²/512 + 2 or one in two.
  Seen: 0.66 of 77 decisions within 24 blocks, 0.57 of 178 at 25 to 35, about half at 52 to 62, none of 54 in sight at 72
  and 75. The towers hide a player: 0 of 43 from (28, 28), 13 of 28 from (40, 0), with the player at (0, 45).
- **Fireball**: as soon as the player is within 10 degrees of its look; from 2.5 over its feet, 1 block towards them.
- After a fireball or a takeoff it drifts a tick, stands still, and starts a new round: it never decides anew at once.
- **It never charges**: 0 of 514 takeoffs, with the player 9 to 76 blocks away, although the definition has the goal and it
  warns a player. Each time it flew 10 to 12 blocks, drifted a tick and stood still for its next round.
- **A broken crystal provokes nobody**: ten were broken in the player's name while 35 dragons were in the air between a
  takeoff and a landing (13 with the player over 64 blocks from the perch, 22 with them near). None turned on the player in
  the next four ticks; two began to land, and one stopped because it had just spat a fireball.
- **Way in**: over the side away from the nearest player; with nobody to attack from (20, 0).

## On the perch

- 101 ticks with nobody near; with a player within 20 blocks, at any height, four breaths, 267 ticks each, the cloud in tick 74.
- The cloud lies 2.5 blocks past the corner of the block its head is in, on the line from its own place.
- It leaves when it lost **more than 50** points there (20 perches, hits of 5, 6, 10 and 20).

## Hits

- A blow takes a quarter of itself and 1 more, wherever it is aimed (46 of 46, 3 of a diamond sword's 8; only 3 of
  them near the neck). It reaches as to any mob: from the eye to the dragon's own place. The farthest of the
  46 blows that hit came from 6.66 blocks, and none of those from 6.69 on did; two from 6.34 and 6.52 missed, why is not known.
- Arrows: in full at the front, a quarter and 1 more elsewhere, nothing on the perch. Where the front ends is **not
  settled**: of 49 slow arrows that met the box of Java Edition's neck 31 counted in full, of its head alone hardly any do.
- A crystal's blast takes 22.25 anywhere within 6.5 blocks of its place, less with the distance beyond that
  (`bds-1.26.71-touch.json`, 20 places in the open).

## What it touches

- **Only players.** 14,000 places of cows in and around flying and perched dragons, and 64 beside one that just appeared, lost nothing.
- Wings 5, bite 10; not the 3 of its definition. Each throws the player 0.4 away from the dragon's own place and 0.4 up,
  as any blow. Wings: up to 6 blocks ahead and behind and at least 9 aside; bite: up to 8 ahead.
- **The bite is a tick late.** A dragon that just appeared strikes with its wings in its first tick and bites in its second
  (80 players, `bds-1.26.71-touch.json`): one 6 blocks ahead loses 5 and then 5 more, the rest of 10; one 7.5 ahead 0 and
  then 10; one 9 ahead nothing in either. Its head and neck are where it held them a tick ago, moved along with it. With that
  rule all 80 are bitten in the tick they were in the 12 that were recorded, those 3 blocks aside and 9 ahead included; with
  the head as it is now, those aside would be bitten a tick early.
- Of 1,495 block types inside its body 45 stay: what nothing breaks, obsidian and crying obsidian, end stone, iron bars, **all
  eight copper bars**, respawn anchor, reinforced deepslate, light blocks, fire. Invisible bedrock goes. No drops. `mobGriefing` off: it breaks nothing.

## End crystals

- Heal within **32 blocks** of the dragon's feet (31.97 yes, 32.03 no), one point every 10 ticks of the dragon's own age.
- Placed on obsidian or bedrock by a click on any side, with **two** blocks of air above and no actor there, an item included.
- Go off in the tick of any hit, by a blow, an arrow or an explosion; the next one a tick later. They do not fall, and
  outside the End they set no fire.

## Respawn

Five respawns, four crystals each, read every tick (`bds-1.26.71-respawn.json`; ticks since the fourth crystal):

- Undisturbed the towers come back from tick 140 on, one every 40, and the dragon in tick 603, as on 1.26.51.
- **One of the four hit** in tick 60 (before the towers), 250 (among them) and 560 (after the last): in the next tick the
  portal is open again, in the one after the other three crystals have gone off too. No dragon came in what was left of 660 ticks.
- **Nobody in the End** from tick 60 to 260: the first tower came back in tick 340 and the dragon in 803, both exactly 200
  ticks later. It waits, and goes on where it was. Only tried before the first tower, and with
  the arena kept loaded by a ticking area: what it does once its chunks were unloaded is not known.

## Not measured

Difficulties other than normal; the wings of a perched dragon; whether blocks hide a player from a perched one; hitting a
fireball back and how far it flies (scripts may not make one); a moving block in its way.
