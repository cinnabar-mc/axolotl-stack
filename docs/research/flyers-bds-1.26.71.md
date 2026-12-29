# The phantom, parrot, allay, bee and bat on BDS 1.26.71

Measured on 2026-12-27 on plain BDS 1.26.71 (protocol 2259) over loopback, black box: the scenes `tools/bds-gametest/scenarios/flyer_*.js` read every mob on
every tick through the public script API, and one recording client got the packets of `flyer_sounds`. `docs/research/flyers-bds-1.26.71/distill.py` makes the
table the tests compare with, `crates/unastar/src/entity/mob/testdata/bds-1.26.71-flyers.json`; `packets.py` reads what the client got, `terrain_run.py` plays a
scene in a world with terrain (seed 12345). The raw runs stay on the lane machine. The world is flat and on Normal unless said otherwise.

```sh
python tools/bds-gametest/harness.py $SLOT run flyer_bee                 # or _parrot, _allay, _phantom, _bat, _rain (alone)
python tools/bds-gametest/harness.py $SLOT run flyer_sounds --observer PATH/bds-sweep-client.exe --together 1
python tools/bds-gametest/harness.py $SLOT run flyer_insomnia --change entities/player.json days_until_insomnia 1
```

## How they fly

BDS tells no waypoint, so `flights.py` finds the one point (and for the phantom the speed at the start) with which a law repeats a stretch of flight. Positions
are read to four decimals.

| Mover | A tick | Repeated |
|---|---|---|
| **Hovering** (bee, allay) | keeps 0.95 of its motion on every axis besides the 0.91 of the air sideways; is pushed sideways by `0.98 × flying_speed × s` and up or down by `0.98 × flying_speed ×` the way left, at most `s`. `s = flying_speed × multiplier`, built up in ten ticks, times the square of the way left (half at least) within a block of the end. So 0.163 blocks a tick for the bee, 0.072 for the allay, 0.58 for one that brings something. `minecraft:movement` does not matter | a bee's last 48 ticks to its hive, stop included, to 0.007 blocks; three times 15 ticks of allays to 0.005 |
| **`navigation.fly`** (parrot) | 0.91 of its motion sideways, all of it up and down; pushed by 0.02 straight at the waypoint, whatever its speed; faces it at once. With nowhere to go `(v − 0.08) × 0.98 × 0.6`, at last 0.1142 down | 13 stretches to 0.002 blocks, 3 descents of 25 ticks to 0.0002 a tick |
| **Gliding** (phantom) | turns 4 degrees; speed 0.1 at the start, + `0.005 × 1.8 / speed` below 3 degrees of turn, else 0.025 toward 0.2. Its motion goes a fifth of the way to what its heading and speed *before* the turn say; the air takes 0.09 sideways, nothing up or down | 12 stretches of 13 to 20 ticks: 11 to 0.007 blocks, one to 0.033 |

A waypoint is the middle of a cell: a hovering mob's box is centred in it, a parrot's feet are. It is reached within 0.5 blocks. Past the end of its path a mob is
still pushed to it but keeps only 0.35 (hovering) or 0.25 (parrot) of its motion; it stands still 0.2 blocks from it.

## What differed from what we had

| Question | BDS 1.26.71 | We had |
|---|---|---|
| Speed of bees and allays | above | three times as fast (bee), and by their movement speed |
| When a phantom dives | in the tick it finds its first target: the first bite comes 101 to 107 ticks later from 25 blocks up. After that 19 bites in 60,785 ticks | 10 ticks after, then every 10 to 20 seconds |
| Its height over a target | drawn anew every 80 to 120 ticks | only at a dive |
| Its height without one | 20 to 40 blocks (−4 to +5) over the highest block where it appeared (12 places with terrain: 17 to 47 blocks), but at 6 (−4 to +5) of the world in the flat one, whose ground is at −61, also for one that starts at 160 | where it appeared |
| What a cat does | ends a dive within 16 blocks **on each axis**: 15 blocks beside the player it works, 17 does not | within a sphere |
| Its pitch | positive upwards | as everybody's |
| Bite | 4, 6, 9 by difficulty | the same |
| What shakes a parrot off | a fall of more than about 1.5 blocks, water over the eyes, sleep, spectating, death. Not a jump, a hit, flying, gliding, water to the knees, nor what happens in its first second | Java Edition's list, after a second |
| Where it is then | where it sat | beside the player |
| Who carries it | its owner; anybody who walks into it once the owner has left the world | its owner |
| Where a pet teleports to | exactly 3 blocks beside its owner on x or z (15 of 15). A parrot 16.5 blocks away flew, 17.3 teleported. **A wolf 16.1 blocks away walked and one 16.5 away teleported**, 4 blocks beside | within that distance; from 12 blocks |
| Parrots and music, parrots and monsters | no packet says that a parrot dances, by the disc of a player or a script; no sound of 200 held and 40 free parrots in 180,000 ticks | dancing within 3 blocks, a monster's sound every 40 seconds |
| Allays and music | dance to a disc put in within 10 blocks (9.9 yes, 10.1 no), stop when they leave, never join one that plays | joined late |
| How far an allay brings things | any distance (24 of 24, up to 80 blocks) | 64 blocks |
| What it throws at | from 0.9 of its height at a point 1 block over its owner's eyes, or in the middle of the block above the note block; from 3 blocks between its feet and the eyes or the middle of the block | a block higher over a note block |
| Bee at a flower | 400 ticks | 20 |
| Pollen | the plant at its feet or one below; ten stages a load, never two in a row to one plant | one or two below, any number |
| Leaving the hive | 600 or 2,400 ticks, then by chance, 15 ticks later on average (71 bees), from the middle of the cell in front | on the tick, lower and farther out |

## What agreed

- **Allay**: hears a note 16 blocks away and not 17, through stone, not wool; keeps to the first of two note blocks, and for 30 seconds; heals a point every 10 ticks; a second
  shard does nothing until 6,000 ticks have passed (12 of 12 before; 8 of 10 worked after, why two did not is not known); one item given, one thrown a tick; its collection
  falls when its item is taken back; a renamed sword counts as a sword, and it carries one at a time.
- **Bee**: goes home for the night and 20 ticks after rain begins; stays in until 80 ticks after it ends, at night, and while the cell in front is closed; one level of honey with nectar;
  a fourth bee is turned away; stings for 2, 2 and 3 with no poison, 10 and 18 seconds of it; dies 10 to 60 seconds later; anger goes from bee to bee, a tick each. A player who breaks a hive
  angers those around, a command or an explosion does not.
- **Bat**: wakes at eyes within 4 blocks, when hurt and when its roof goes, in the next tick; never by a spectator.
- **Parrot**: a wild one goes to a cow 5 and 12 blocks away, one of three to one 19 away, none of three to one 21 away; one tame gets on its owner's shoulder 100 ticks after it began to want to.

## Known to differ still

- Bees and allays that wander were 0.4 to 9.7 blocks over the ground, most of them 1 to 3. Ours keep to the authored 1 to 4 and what they overshoot, below 6.

## Not measured

- Phantoms that insomnia sends: see below.
- What the least height of 6 is in a world with a sea. We take the sea's.
- What a wall does to a glider, how often its circle changes, what a phantom sounds like as it dives.
- Whether a piston that moves a hive angers its bees.

## Insomnia

Not one phantom came by itself, so how they are sent is still not known, and our rule stays Java Edition's. What was tried, always on Hard, by night with the clock
stopped, `doInsomnia` and `doMobSpawning` on, players on a platform at a height of 70 of the world under the open sky:

| Players | Days asked for by `minecraft:insomnia` | Ticks awake |
|---|---|---|
| 10 simulated, and 23 under roofs, at other heights, creative or spectating | 0 | 7,300 |
| 10 simulated | 0.05 | 7,300 |
| 12 simulated | 1 | 29,000 |
| 5 clients that logged in, and one each creative, under a roof and at 20 | 1 | 30,000 and 62,000 |
| 20 simulated beside them | 1 | 62,000 |

Zombies, spiders, creepers and skeletons came to them in these runs. By Java Edition's rule dozens of visits were due in the last one. It may be the scene and not BDS: the stopped clock, the changed
player definition, or monsters on the ground that fill the count phantoms belong to. The next to try is an unchanged player awake for three days with the clock running.
