# The iron, snow and copper golem on BDS 1.26.71

Measured on 2026-12-26 on plain BDS 1.26.71 (protocol 2259) over loopback, black box: the scenes `tools/bds-gametest/scenarios/golem_*.js` read every
mob on every tick through the public script API, and one recording client got the packets of `golem_wire`. `docs/research/golems-bds-1.26.71/distill.py`
makes the table the tests compare with, `crates/unastar/src/entity/mob/testdata/bds-1.26.71-golems.json`; its head names the recording each part
needs. `biome_run.py` plays a scene in a flat world of another biome, `terrain_run.py` in a world with terrain (seed 12345). The raw runs stay on the
lane machine. The world is flat and on Normal unless said otherwise.

## What differed from what we assumed

| Question | BDS 1.26.71 | We had |
|---|---|---|
| How high an iron golem throws | it adds 0.4 to its authored knockback, over that one's cap: a monster on the ground leaves at 0.8288 and gets 4.23 blocks high. The target's resistance scales both | 0.43 and 1.30 blocks |
| How far it pushes | by the authored 0.52 itself, along the ground in the first tick | 0.4 of that, 0.208 |
| Its damage | 7 to 21 in whole steps, each as likely (165 blows at pillagers); a hoglin's and a zoglin's is not whole (`nether-mobs-bds-1.26.71.md`) | any number between |
| A monster that pushes it, on a ledge it can't get to | never taken: 18 golems, 10,800 ticks of touching | taken in one tick of twenty |
| Whom a village's golem attacks | players at -15 and below, but only within 300 ticks of a blow at a villager, whoever dealt it (7 of 28 times such a player was near then; 0 of 24 at -14 and better). While nobody is hurt: nobody, 6,400 ticks with players at -15 to -25 | players at -15 and below at any time, and whoever hurt a villager, whatever their standing |
| To whom it offers a poppy | to nobody in particular: golems alone do it as well. For 400 ticks, also when the flower was taken before; a client is told to stop at the taking and at the end | only with a taker near, until it is taken |
| Where a snow golem leaves snow | in each block under its box, up to four | in the block of its feet |
| Heat and height | a biome cools by 0.00125 a block from y 80 up, for its snow and its melting alike. In a flat world from about y 20 up | the biome's temperature at any height |
| Snowfall | hurts neither snow golem, enderman nor blaze: on flat ice plains (`falling` of the table) and on natural ones at y 160, three of each for 35 ticks, where the same on plains drowned all (that run is not in the table) | hurts like rain |
| How far a copper golem looks for a chest | 16 blocks aside, half the authored 32, and the whole authored 8 up | 32 and 8 |
| Which chests it reaches | from half a block beside it (its feet within 1.26 of the chest's middle on both axes), and one block over its feet from 1.51. In a deeper pit it stands on the chest. None two blocks up | within 1.6 blocks, from one up to two down |
| A double chest among the ten | one | two |
| A chest somebody else looks into | it waits for as long as that takes (400 ticks seen) and begins within 2 ticks after | gives up after 200 ticks |
| Its rest | 7 seconds to the tick | up to a second more |
| A chest broken under its look | the look ends 2 ticks later | after its 60 ticks |
| The copper golem's clock | runs on while its chunks are not loaded: 72 golems away for 900 ticks past the end of a stage had turned in the tick they were back | stands still (`fix/mob-records` saves the tick it ends in, as BDS does) |

A stage of oxidation lasts 25,200 to 27,600 **seconds**, seven hours and more, not ticks: none of 72 golems turned in 28,400 ticks. The clock was asked with a copy of the
definition whose stages last 30 to 40 seconds (`clock_run.py`); loaded golems turned after 604 to 796 ticks.

## What agreed

- **Iron golem**: a blow every 20 ticks at the least; over a fence, which it sees over, but through no glass pane or iron bars, behind which it forgets its target after 60 ticks; `throw` with each, from its middle; creepers spared.
- **Snow golem**: needs `mobGriefing`; fills air only (not grass, flowers, carpets, water, vines, light blocks), a tick after it gets there; no snow on
  ice, slabs, stairs, farmland, carpets, barriers, nor in mid-air. A snowball every 21 ticks with `shoot` from its middle; 3 damage to a blaze, 0 to a zombie.
  Its authored `attack` was dealt to nobody, nor was the copper golem's.
- **Copper golem**: a look takes 60 ticks and shows what it will come to as it begins; what moves is decided at its end by what is in the chest then: one
  filled meanwhile was emptied though it showed `take_fail`. Up to 16 items; the next chest at once after a success. Of two golems the second begins in the tick
  the first ends. Oxidized, it turns into a statue at 0.58 % a tick, in air only, its feet in farmland never.
- **Doors** (`annotation.open_door`): shut 1.42 to 1.58 blocks behind it. They opened 0.90 to 0.99 blocks before its middle, ours as the golem touches the door's cell.

## Villages

A golem that somebody summons is no member of a village, with `minecraft:from_village` neither. A village of 20 beds and 10 villagers with work made its own 400 to 2,300 ticks
after that; about a third made none in 3,000. It needs `doMobSpawning` (none came without at 16 such places in 1,700 ticks). Slimes keep golems busy on a flat world, so the scenes take them away.

- Set 22 and 47 blocks outside the bounds, a golem walks back at once, the summoned one too: 12 times of 12 it was 14 blocks and more nearer after 500 ticks. Most stopped about the bounds, one went on across.
- In 1,200 ticks of a night three golems went to no bed, job site or bell; none came nearer to one than 12 blocks. They walked up to 16 blocks at a time, as by day. Ours goes its round (Java Edition's).

## Paths

To a target 13 blocks off a golem goes 4 blocks out of its way for a path (cost 0 against 1.5 for grass), and up to 3 blocks around a step rather than jump; ours jumps it from 2 on. With the way round 4 blocks aside or more it took
no target behind the step at all: why is not known.

## Not measured

- Whether a creative player, or anybody on Peaceful, is spared by a village's golem: nobody was hit before their eyes in those scenes.
- The lava branch of a golem's `hurt_on_condition`; the egg's push along the ground.
- What makes a golem not attack three times of four that it could, and offer 29 poppies where one in 8,000 ticks makes 46.
- `target_when_pushed` with a monster it could get to; the point `move_towards_target` walks to; how long a door may stay open; a chest two blocks below with the golem on a ledge over it.
- A look into a chest across a save.
