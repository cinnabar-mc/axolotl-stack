# The mobs of the Nether on BDS 1.26.71

Measured on 2026-12-26 with script scenarios (`tools/bds-gametest/scenarios/nether`, played with that folder's
`harness.py`): about 900 arenas, simulated players, no client; the hunts' dances, the sounds and nothing else with the
recording client. `distill.py` beside the scenarios makes
`crates/unastar/src/entity/mob/testdata/bds-1.26.71-nether.json` of the recordings (60 MB, not committed), and
`crates/unastar/src/entity/mob/tests/nether_bds.rs` plays the same scenes against it. Arenas stand in the overworld,
where piglins and hoglins turn after 300 ticks: they are told every 200 ticks to stop turning. `spawns.js` alone plays in
the Nether.

Velocities are blocks a tick.

## Blaze

- With a target its vertical speed is exactly 0.1, 0 or -0.1. It keeps its eyes at the target's eyes less an offset, to
  the nearest step, and follows a target that moves up and down. The offset is drawn as it spawns and every 100 ticks:
  533 draws over cows and chickens have mean 0.71 and deviation 2.8. A gaussian fits; so does a triangular draw but for
  its end (7.4; 8.2 was drawn).
- Without a target it falls at `(v + 0.08) × 0.98 × 0.6` a tick, 0.1142 in the end.
- `on_hurt` and `on_hurt_by_player` both fire for a player's fist, arrow, snowball and egg (which costs it nothing), in
  survival and creative, and neither for an iron golem's blows and arrow, magic or a hit without attacker. The pillager's do the
  same.
- One hurt by a ghast takes no revenge (`cannot_be_attacked`), and an iron golem ignores a ghast and takes the blaze.

## Ghast

- `float_wander` with `must_reach`: points are corners of the block grid, up to 10 blocks on x and z and 7 on y from the
  block it is in. One is drawn a tick until one is reachable: its box, a hundredth of a block smaller, meets nothing on
  the way (181 of 659 draws refused; the rule gives 177). Under one block from its point it takes the next; every 40 to
  140 ticks too, on a clock of its own.
- In water: 0.8 of the last speed a tick, and 0.04 up on about four ticks of five. It drowns from tick 300 on, 2 every 10
  ticks, with water at its feet alone. So does the happy ghast; a pig drowns in one block of water because its head is
  under, and a cow, creeper, witch, villager, horse, hoglin and iron golem do not.

## Fireballs

BDS lets nobody summon them; one that a mob shot was taken and sent off again.

- A player's hit sends a fireball along the view at 1.0, whatever its speed (0.8 and 1.6 tried), and makes it the
  player's. So does a player's arrow, snowball or egg that meets it; the arrow drops, the others break. A small fireball is
  not impressed by a hit, and all of them fly through it, though it authors `reflect_on_hurt` as well.
- A trap of these measurements: a snowball or an egg that a script sends off is put down to itself, whatever `owner` the script
  set, and fires no `on_hurt` and turns no fireball. An arrow keeps its owner. Only throws of a simulated player count here.
- A player's fireball does 1000 damage to a ghast. Any other pair does the authored 6. It explodes in the tick after the
  hit.
- A small fireball that hits somebody fire cannot hurt (ghast, vex, zombified piglin) is gone and hurts nobody.
- Mobs push a fireball that is in them by 0.05 a tick: the ghast its own as it leaves. Ours are not pushed
  (`differences-found.md`).

## Buried mobs

2 damage every 10 ticks, the first in the seventh tick inside the block, for all 24 kinds tried, those that breathe water
and those without `minecraft:breathable` (blaze, strider) too, and for a player. The enderman, a 25th, left unhurt. A ghast was put into other blocks than stone: sand and soul sand
do the same, dirt paths do it from the 21st tick on (ours from the seventh), and ice, glass and farmland do not. Those that
breathe water were the drowned, guardian, turtle, axolotl, zoglin and the undead; no fish or squid was tried.

## Piglins, brutes and hoglins

- Numbers: one against one and two against two nobody flees; with more on one side the other does, once those have a
  target. A friend that comes later counts after 3 to 19 ticks.
- Piglins and hoglins mind a mob only from under 4 blocks, whatever `max_dist` says and wherever they look: at 3 and 3.5
  they ran at once, from 4.5 to 10.5 never. Players as the ones avoided were not tried.
- The same of mobs from elsewhere (the `others` scenes, two runs a distance; "fled" is a step of over 0.12 blocks within 20
  ticks of being let go):

  | Runs that fled, of 2 | 2.5 | 3.5 | 3.9 | 4.5 | 5.5 | 7.5 |
  |---|---|---|---|---|---|---|
  | spider, from an armadillo | 2 | 2 | 2 | 0 | 0 | 0 |
  | creeper, from a cat | 2 | 1 | 0 | 0 | 0 | 0 |
  | villager, from a zombie | 2 | 2 | 0 | 0 | 1 | 1 |

  Only the spider's fit the 4 blocks. The villager's two far ones may be a step of another goal, as nothing but its speed was
  looked at, and the creeper stops short of 4; both keep `max_dist` here. The scenes also have a skeleton with a wolf and a
  wandering trader with a zombie: `distill.py` leaves them out of the table, so nothing is claimed of them.
- The target is dropped as the flight begins; `on_escape_event` fires as it ends.
- `avoid_block`: 8 blocks far and 4 high count, 9 and 5 do not. A hoglin that hunted a player dropped it as it set off and
  as it arrived. A piglin runs while the block is nearer than 8 to 8.9 blocks.
- Rests: 90 fresh piglins 613 to 2,394 ticks, 60 hoglins after a flight 202 to 300, both evenly spread. A resting piglin that
  is hit gets angry, and all resting piglins around it.
- Doors: opened when the mob touches the door's cell, shut 1.53 blocks behind the door's middle, or in the next tick when the
  mob has nowhere to go any more.
- Trades: 160 ticks after the gold is in hand the item leaves from 1 block over the feet, 0.3 up, and across at 0.2 times the unit
  vector to the nearest player's eyes, up to 10 blocks away, not 11, and not to the one that paid. Without a player x and z are drawn within 0.2.
- After 19 of 262 hunts everybody in reach danced, after the others nobody; 201 ticks either way.
- A brute takes a player 10 blocks away before a wither 5 away, and keeps whom it has. It walks 38 blocks home without a
  stop, to 0.3 blocks from the place.
- From around a corner every one of them hits exactly when the line from eye to eye is free, but for the baby zoglin: BDS's hits
  over a whole block at its feet, where ours, looking from 0.72 up, does not.
- An adult hoglin and a zoglin knock back like everybody: 0.4 and 0.4. Nobody is flung.
- A crossbow's shot sounds `shoot`, on piglin and pillager.
- What turns stays for ever if it did before, and else not: with a player 128 blocks off it was gone at once.
- Baby piglins set off for a mount after 15 ticks. Zombified piglins need 50 to 60 ticks for a clutch of turtle eggs, single eggs
  crack before.

## Strider and magma cube

- It rises 0.0098 a tick and stops in the first tick with its feet 0.4 over the bottom of the lava's top block. Dropped, it
  sinks a block in and rises again.
- It never goes to lava: in 33 runs of 500 to 900 ticks beside, above and in sight of lava its fastest step on land was a stroll's.
- Steered, it and the pig are pushed by `movement` (in lava `lava_movement`) × `movement` × `mount_speed_multiplier` from
  the first tick, and 3.055 times that for the 320 ticks of a boost, which authors 1.35. They turn 5 degrees a tick.
- It brings its baby, and never the zombified piglin, whose spawn event gives it no family.
- BDS sends no sound of it, tempted, hurt or in panic.
- A magma cube's touch costs 3, 4 and 6 by size, on players and iron golems. It hops into water.

## What spawns

Six places of 80 × 80 blocks for 4,000 ticks each, every mob taken away every 100 ticks: 2,294 mobs. 371 zombified piglins,
no two of one tick in one place, though their rule says two to four. Piglins come by four in the wastes and two to four in
the crimson forest, hoglins up to four, magma cubes two to five in the deltas and one to four in the wastes, ghasts and
endermen alone.

## Not measured

The blaze in snowfall; whether a blaze begins its chase only from the ground; light checks of the natural spawns; what a
restart does to a rest; spears; where a piglin puts what it admired; why the zombified piglins come alone.
