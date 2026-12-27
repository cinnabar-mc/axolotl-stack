# Mounts on BDS 1.26.71

Horses, donkeys, mules, both undead horses, camels, llamas and the happy ghast, asked on 2026-12-26 (protocol 2259).
Black box only: script scenarios over `tools/bds-gametest` (PR #368, `452a1ac7b`), records out of `/structure save`, and one
scripted client for what only a client can ask.

- Scenes, runner and distiller: [mounts-bds-1.26.71/](mounts-bds-1.26.71/). `run.py HARNESS --slot DIR --port N SCENE` plays one;
  `wire.js` needs `--observer` and one arena at a time.
- What the tests compare with: `crates/unastar/src/entity/mob/testdata/bds-1.26.71-mounts.json` (`distill.py`).
- Tests: `mob/tests/mounts_measured.rs`, `player_life/tests/riding/measured.rs`.

## Taming

| Asked | BDS 1.26.71 | We had |
|---|---|---|
| Temper of a new mount | evenly over `min_temper` to `max_temper` (252 mounts of six kinds) | the same |
| How long it runs with a player | **60 ticks**, in every one of 535 rides, whatever the kind | 1 in 50 a tick |
| Then | a roll below temper / `max_temper` tames it | the same |
| A throw | adds 5 to the temper, all six kinds | the same |
| Food | heals a hurt mount and leaves its temper alone; a well one gets calmer with each bite, **past `max_temper` too** (240 of 100) | both at once, up to the highest |
| Turns of the run | within about 5 blocks across (90 turns read off the paths) | 5 |

## Driving

A push a tick, added to what friction leaves. `speed` is `minecraft:movement`. To four digits on seven kinds, the horse at three speeds:

| | Push |
|---|---|
| Ahead | the whole `speed` (0.175 for a donkey), **not 0.98 of it** as for a player on foot |
| To a side / back | half / a quarter |
| Two keys | together one long, then the shares |
| In the air | a tenth |
| Ice, soul sand | by the floor's friction, as a player |
| Water / lava | `underwater_movement` / `lava_movement` (a skeleton horse: 0.08 / 0.02), same shares |
| Steps | up a block (camels 1.5), not one and a half |

- **Turn.** The mount turns to the driver's yaw by `max(0.35 (1 − off / 45°), 0.126)` of the way a tick, and goes where it faces then.
- **Nod.** Its pitch is half the driver's less 10 degrees, never past 0 (12 angles, donkey and camel).
- **Silence.** A mount moves only when its driver's input comes: without one it stands still at once, also in mid-air, and goes on at its
  old speed with the next (5 to 50 ticks). A happy ghast does not: it flies on by the last keys for as long as was asked (50 ticks).
- **Reports.** BDS takes over a reported place up to about 0.1 off, pulls its mount slowly toward one up to about 0.55 off, and leaves one
  0.8 off alone. A client that stays off is corrected with every sixth input.

Not copied, on purpose (decisions 0086 and 0104): the place a client reports for its mount. That is what makes mounts of our own test client
seem to hang at the top of a jump, or at 1.62 blocks: it reports where the mount was. Thrown up from below, none hangs.

## Jumps

The key held 1 to 30 ticks gives the charge of 1.26.51 (`technical/camel.json`), and a full one leaves the ground at exactly
`horse.jump_strength`. With the forward key it adds 0.4 ahead, times the share of the full jump. **A key let go in the air is lost**; one
pressed there and held past the landing has charged all the while. Camel and camel husk dash alike.

## Young

| Asked | BDS 1.26.71 | We had |
|---|---|---|
| A stat listed in `parent_centric_attribute_blending` | mean of the parents ± three rolls over their difference and 0.3 of the range (448 young, none further) | the same |
| Any other stat | **exactly the mean of both parents' and the young one's own** | the stats with a range only |
| Whose list | either parent's, by chance: of 56 mules 32 had the mean of three, 24 had 0.175 and 0.5 | the asking parent's |
| Health | the mix is what the foal **has** (17.6), its most stays a fresh whole draw (29). A mix over the most is cut in its second tick | the mix was the most |
| Hurt parents | count as whole ones (28 foals) | whole |
| Strength of a cria | **one parent's**, and in 9 of 288 one more | any roll up to the stronger one's |
| Coat, marks | a parent's; the share that mutates is the pack's, the last number of its interval never comes | the same |
| Egg used on a grown one | the same with itself twice | the same |
| Two camels with cactus | **a young one after 59 ticks, 16 of 16 pairs** (one more was still at it when its time was up). Two foxes with berries too | an open question of the audit |

## The rest

- **Skeleton trap.** Sprung by a player's eyes within 10 blocks, creative too, spectators not. The trap horse is gone; four new ones, all
  thrown apart by a gaussian of 0.5 along x and z. Their bows are always enchanted, and so is the iron helmet of whoever came without one
  (levels 5 to 19 fit 72 bows best, on normal and hard alike). The bolt lights nothing.
- **Traps of a storm.** Two storms of 24,000 ticks over 4,809 chunks (`storm.js`): 32 traps with 1,152 strikes on hard, 16 with 1,168 on
  normal. 0.005 for each point of regional difficulty fits both (off by 0.3 and 0.7 deviations); our 0.01 was off by 3.8 and 3.6. The
  difficulty number times 0.01 is not ruled out (0.4 and 1.5). Without `doMobSpawning`: none with 566 strikes on hard.
- **Camels sitting.** The goal fires `minecraft:start_sitting` and `stop_sitting`. A rider on an unsaddled camel does not keep it from
  sitting down, one on a saddled camel does. In water it is up again within two ticks.
- **Happy ghast healing.** 1 health every 600 ticks of its own life; every 20 while its box reaches into y 192 to 196 (feet 188 to 196 for a
  grown one, 191.05 for a small one), **also under a roof**, or while rain falls on it, which a roof keeps off.
- **Happy ghast flight.** Push 0.016 along the view, 0.91 kept; jump key half of that up; all keys together one long. Off the seats, riders
  stand on the middle of its top, **also where a ceiling leaves them no room**.
- **Horse armour.** 3, 4, 7, 5, 11 and 19 points for leather, copper, gold, iron, diamond and netherite; nothing against a fall.
- **Mobs on wild mounts.** A small zombie stayed on a wild horse, donkey, mule and zombie horse for the 300 ticks it was watched: only a
  player is run about with.
- **Llamas.** A hit llama spits 41 ticks after the hit, once, for 1 damage (`charge_shoot_trigger` alone: what PR #357 measured on other
  shooters). A row needs a lead, holds ten with the led one, and closes up when one dies. A follower more than 26 blocks behind gets
  a fifth faster three times over; one put 45 blocks away never came. **Nothing fires `join_caravan` or `leave_caravan`**: one that left a row
  spits again (3 of 3).

## Found on the way in ours

- Every young one mixed its stats twice: `breeding.rs` asked for it twice.
- A llama more than 16 blocks behind never came back to its caravan: no path search reaches that far. It now goes in legs of 15.

## Not answered

- How long a llama that cannot catch up keeps its place in the row.
- Snow on a happy ghast; anything but plains.
- A trap over a restart. Its 900 seconds were not waited for.
- Sounds, and what viewers are sent of armour and harness.
- Whether a grown foal hands on its mixed health or its most (BDS keeps both, we keep the most).
