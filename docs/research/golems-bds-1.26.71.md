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
| Its damage | 7 to 21 in whole steps, each as likely (165 blows at pillagers) | any number between |
| A monster that pushes it, on a ledge it can't get to | never taken: 18 golems, 10,800 ticks of touching | taken in one tick of twenty |
| To whom it offers a poppy | to nobody in particular: golems alone do it as well. For 400 ticks, also when the flower was taken before; a client is told to stop at the taking and at the end | only with a taker near, until it is taken |
| Where a snow golem leaves snow | in each block under its box, up to four | in the block of its feet |
| Heat and height | a biome cools by 0.00125 a block from y 80 up, for its snow and its melting alike. In a flat world from about y 20 up | the biome's temperature at any height |
| Snowfall | hurts neither snow golem, enderman nor blaze | hurts like rain |
| How far a copper golem looks for a chest | 16 blocks aside, half the authored 32, and the whole authored 8 up | 32 and 8 |
| Which chests it reaches | from half a block beside it (its feet within 1.26 of the chest's middle on both axes), and one block over its feet from 1.51. In a deeper pit it stands on the chest. None two blocks up | within 1.6 blocks, from one up to two down |
| A double chest among the ten | one | two |
| A chest somebody else looks into | it waits for as long as that takes (400 ticks seen) and begins within 2 ticks after | gives up after 200 ticks |
| Its rest | 7 seconds to the tick | up to a second more |
| A chest broken under its look | the look ends 2 ticks later | after its 60 ticks |

## What agreed

- **Iron golem**: a blow every 20 ticks at the least; none through stone, glass or iron bars; `throw` with each, from its middle; creepers spared.
- **Snow golem**: needs `mobGriefing`; fills air only (not grass, flowers, carpets, water, vines, light blocks), a tick after it gets there; no snow on
  ice, slabs, stairs, farmland, carpets, barriers, nor in mid-air. A snowball every 21 ticks with `shoot` from its middle; 3 damage to a blaze, 0 to a zombie.
  Its authored `attack` was dealt to nobody, nor was the copper golem's.
- **Copper golem**: a look takes 60 ticks and shows what it will come to as it begins; what moves is decided at its end by what is in the chest then: one
  filled meanwhile was emptied though it showed `take_fail`. Up to 16 items; the next chest at once after a success. Of two golems the second begins in the tick
  the first ends. Oxidized, it turns into a statue at 0.58 % a tick, in air only, its feet in farmland never.
- **Doors** (`annotation.open_door`): shut 1.42 to 1.58 blocks behind it. They open from about 1.0 block, where we have 1.5.
