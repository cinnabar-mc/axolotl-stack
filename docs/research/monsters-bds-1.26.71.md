# Zombies, skeletons, spiders, creepers, endermen and slimes on BDS 1.26.71

Measured on 2026-12-27 with the script harness ([`tools/bds-gametest`](../../tools/bds-gametest/README.md)):
simulated players, public script API and commands only, on the flat world. Scenarios:
`tools/bds-gametest/scenarios/monster_{spiders,creepers,endermen,zombies,mounts,bones,cures}.js`. The recordings
are distilled by `tools/bds-gametest/monsters_fixture.py` into
`crates/unastar/src/entity/mob/testdata/bds-1.26.71-*.json`, which the tests named below read. Ticks are the
arena's; a mob spawned at 0 has its first tick at 1.

## Spider and cave spider (`spider-leaps`)

Four spiders at a time were dropped 1 to 5 blocks from a player, half of them under Slow Falling, until they landed:
341 leaps, 168 of spiders and 173 of cave spiders.

- A leap sets the velocity to 0.4 toward the player and 0.4 up, plus 1.2 times its own horizontal velocity after the
  air's friction. All 341 fit within 0.001, 30 of them with a velocity of their own.
- It starts 2.00 to 3.98 blocks from the feet to the player's eyes. Falling ticks with a target below 2 blocks (528) and
  beyond 4 (5204) gave none.
- Never in the tick the target is taken (0 of 435), 45 of 406 in the next, then 0.20 a tick (296 of 1471).
- Both kinds do the same. On the ground neither leaps: the 0.42 rises of the walking runs are plain jumps.
- Bites come every 20 ticks.

## First step (`first-step`)

A mob that takes a target sets off one or two ticks later. None of 40 zombies, husks and drowned and none of 12
creepers (all of them after one tick) did so at once.

## Creeper (`creeper-water`, `creeper-kills`)

| Explosion of power 3, 1 / 2 / 3 / 4 blocks from a player | Easy | Normal | Hard |
|---|---|---|---|
| on land | 13.4 / 10.9 / 8.0 / 5.3 | 25.1 / 19.8 / 14.0 / 8.6 | 37.7 / 29.8 / 21.0 / 13.8 |
| in water | 0, pushed | 0, pushed | 0, pushed |

- In water it breaks no block (0 of 96), on land about 53.
- It is in water while its feet are less than about 0.65 up the top block of the water: harmless up to 0.642, hurting
  from 0.671 on, in water one, two and three deep.
- A creeper lit with flint and steel is its own killer: the husks it killed left no experience (6 of 6), as those of
  one lit by an event. A husk a player killed left some 20 ticks later.
- A charged one leaves the head of every zombie, skeleton, wither skeleton, creeper and piglin it kills (3 of 3 in one
  explosion each time), none of a husk or a stray.
- A creeper shot by a skeleton, stray, bogged or parched leaves one disc (8 of 8).

## Enderman (`enderman`)

- **Range.** The target is kept at 63.95 blocks and lost beyond 64, in the next tick.
- **Stares.** With a player 4 blocks away and another 10 away, the far one's stare provokes it while the near one
  looks away. When both look, the near one becomes the target; when none does, nobody. **Ours differs**: it asks the
  nearest player alone (`mob/life/looked_at.rs`). The change is to take the nearest of those that look, with the sight
  line still tested for one player after another.
- **Light.** At midnight with light blocks at its feet the rate is the dark one from 0 to 12 and the bright one from 13
  to 15. The 1.26.51 runs had the lamps three blocks up, 12 at the feet, and were bright. Both fit a light of 12 one
  block over the feet.
- **Chases.** With a target farther than 16 blocks it lands within 4 blocks across of the point 16 blocks on the way,
  on 0.022 of the ticks when the target stands on its own height and on 0.042 and 0.047 when it stands 15 and 33 blocks
  higher: the pack's 0.05, less the aims that lie in the ground, up to 8 blocks off up or down. A failed aim is not
  replaced by a random teleport: those come as seldom in all of them, 41 in 9940 ticks, which is
  less than the calm rate (70 in 9660) and not explained. Its anger, and with it the
  chase, ends after 25 seconds.
- **Roofs.** At noon a glass roof changes nothing (0.022 a tick, 0.027 without). Under leaves, slabs and stone, with 9, 9
  and 7 of light from the sides, the rate is the dark one.

- **Blocks** (`enderman-blocks`). Endermen with a block in the hand put down 75 in some 600 000 ticks on stone, sand and
  grass, about one in 8000 ticks each, and none on glass, leaves or slabs in 81 000 to 142 000. A cactus never went on stone,
  a dandelion neither.

## Zombies and their kin

- **Mounts** (`find-mount`). A young zombie or drowned looks on tick 16 and every 16 ticks after (`start_delay` 15), a
  husk, without a delay, on every tick. It gets on when the feet are nearer than the mount's width and 3.2375
  (3.232 to 3.242 over eleven kinds 0.48 to 1.4 wide). Cows, sheep, pigs, wolves, cats, ocelots, pandas, spiders and
  horses are all taken. Looking in vain does not count as an attempt: chickens that came at 390, 420 and 500 ticks
  were ridden. Behind glass, found and out of reach, they were ridden or not after it opened in no order we can read.
- **Turtle eggs** (`turtle-eggs`). Search in the first tick, walk onto the clutch, a hop every six ticks (+0.3, three
  ticks later −0.3), the four eggs gone at once on tick 92, 58 after it came within `goal_radius`: 12 of 12.
- **Spears** (`spear`). The first hit comes 2.6 blocks from the target, the next every 18 ticks while it is bounced
  back to 3.4 blocks, then it runs past and goes off 5 to 8 blocks before it comes again. Players, villagers, iron
  golems and other zombies in the way are hit, cows and armor stands never. How it picks the place it goes back to is
  not known.
- **A drowned's hit** (`drowned-throw`). On land 0.4 away and 0.4 up. In water 0.6 away and 0.72 down on top of half
  the old velocity.
- **Sight** (`melee-pane`). Ten kinds were held at a thin pane of glass, 0.3 blocks from the player behind it: no bite in
  100 ticks, the first within nine ticks of its end and one every 20 ticks after.

## Breath, blocks and names (`breath`, `snow-and-light`)

- Out of air after 300 ticks, then 2 `drowning` every 10. Kelp counts as water.
- In stone and in dirt paths 2 `suffocation` every 10 ticks, those that breathe water too. The first hit comes on the
  seventh tick in the block (20 of 20 walled in at different ticks). Ice, farmland and glass hurt none.
- Silverfish and endermites stand on powder snow at its full height; the others sink to the floor. A skeleton in it is a
  stray after 402 ticks. The stray fires no event of its own and shoots every 61 ticks all the same.
- Twelve of fifteen kinds did not leave a pen lined with ladders in 400 ticks. The spiders climb its walls, the slime
  hops out.
- Burning skeletons, strays, bogged, drowned and zombie villagers go under a roof at once and stop at its bright edge
  first. The parched does not burn in the sun (4 of 4).
- Daylight from the side loses a level a block.
- A mob nobody is near is gone in a tick. A name tag keeps it, a name a script gave does not.

## The cure of a zombie villager (`cures`)

100 patients with 7 of 20 health in cells of their own, a golden apple each, 20 for every number of helpers within four
blocks:

| Helpers | least | mean | most |
|---|---|---|---|
| none | 3770 | 4840 | 5856 |
| 1 iron bar | 3635 | 4752 | 5918 |
| 14 iron bars | 3595 | 4858 | 5894 |
| 40 iron bars | 3652 | 4556 | 5826 |
| 14 beds | 3627 | 4669 | 5753 |

This is the pack's 180 to 300 seconds with a few ticks off; 20 cures are too few to tell whether helpers beyond the
fourteenth count. The apple takes the weakness and gives 5999 ticks of strength, and does not heal. The villager has
full health and no effect. Helmet and sword fall every time (100 of 100).

## Slime (`slime-float`)

Every tick in water the speed is 0.8 of the last, less 0.02, and 0.04 more when it jumps, four ticks in five. In lava it
is 0.5 of the last with the same steps. A magma cube in lava stays on the floor and hops there now and then.
