# The warden and the sculk shrieker on BDS 1.26.71

Recorded on 2026-12-26 on plain BDS 1.26.71 with scripted players
(`tools/bds-sweep/warden_probe.py`, scenes in `technical/scenarios/{warden,shrieker,grudge}`).
Tables: `crates/unastar-data/data/measured/mobs/warden.json` and `shrieker.json`.

**How its anger was read.** In the sets named `anger` the probe's pack changes one thing of the warden's
definition: its heart beats once in as many seconds as it has points of anger. The interval is actor data, so clients
are told the anger exactly. The same rounds with an unchanged warden (`player`) went alike to the tick in 10 of 24, the
player who stands still at 4, 6, 8, 20 and 23 blocks included; the others differ by a few ticks, as rounds with movement do between two runs.

Ticks count from the warden's first. The script API tells a hurt one tick late.

## A player who does nothing

| Blocks away | Sniff ends | Anger rises | Roar | First blow |
|---|---|---|---|---|
| 4 | 84 (+35, near) | 126, 146 | 146 to 231 | 252 |
| 6 | 84 | 147, 167, 188 | 188 to 273 | 294 |
| 8 | 84 | 168, 188, 209 | 209 to 294 | 315 |
| 16 | 84 | 253, 276, 299 | 299 to 384 | 405 |
| 20 | 84 | 294, 314, 335 | 335 to 420 | 441 |
| 23 | 84 | 325, 346, 367 | 367 to 452 | 473 |

It smells the player at once, walks to the very place and into the player. Pushing one another is what counts as a touch
(centres at most 0.95 apart for a player, and not in the same spot): 35, once in 20 ticks. A blow does 30 at normal difficulty, one every 20 ticks.
Sneaking changes nothing. White wool in between only makes the way longer.

## Rules

- **Sniff.** 84 ticks. Whoever's box is within 24 blocks of its box on every axis, corners included (24.7 blocks yes, 24.8 no). A player comes
  before a nearer cow; with no player it smells cows. Less than 6 blocks across (5.9 yes, 6.0 no), and at most 20 up or down from its feet to the *eye*:
  35. Walls do not matter. A noise cuts the sniff short, but it still counts, and it goes to the player and not to the noise.
- **Noises.** 35 each. Heard at 16 blocks, not at 17. Deaf for 40 ticks from when it *takes* a noise: with a ball 13 blocks off, one
  2 blocks off thrown 39 ticks later is lost and one thrown 40 later is heard, 29 ticks after the first arrived.
- **Projectiles.** 10; another 99 ticks later 35, 100 ticks later 10 again. The thrower 29 blocks away is blamed, 31 is not. An arrow that hits: 100, and 10 for its noise.
- **Places.** The last one counts. There is no end to it: held fast for 600 ticks, it still went there.
- **Hurt.** 100 at once. By a blow it takes the target without a roar from any distance; by an arrow from 4 blocks, but not from 6.
- **Roar.** 85 ticks, 20 more at its end, then the target. It breaks off when the anger falls below 80. A player goes before a mob it is as angry at.
- **Boom.** The charge starts 200 ticks after it takes the target by a blow, each time it takes one (it charged none at a player it hunted again
  after a roar, `hunt at 12`, though in reach before its next blow), and 100 after its last blow. It strikes 35 ticks later; the flag lasts 61 and the next charge starts 41 after
  that, also when it broke off. The target has to be less than 15 blocks away across and at most 20 up or down, to the eye, all the while. 10 damage through three blocks of stone, a shield and full netherite.
  It shows as `LevelEventGeneric` 2039 with `x`, `y`, `z` at every block of the line from the middle of its box to 0.1 below the eye, and 6 blocks on. The push is the one of every hit, then one of 1.0 across, however steep, and 0.24 times the slope up.
- **Coming and going.** 141 ticks out of the ground, deaf and beyond harm. 1,201 later it digs; gone 111 after that. Three runs, equal to the tick.
- **Sounds.** The server sends none for emerging, digging, roaring, sniffing, the heart or its ambient voice.
- **Heart.** 27, 14 and 10 ticks at an anger of 35, 69 and 80 or more, changed with the anger.
- **Darkness.** Effect of 260 ticks every 121, survival and adventure only. The 121 run on from its first tick with nobody near (`flee at 12`: 0, 484, 605; `still at 26`: 484, 605).
- **Falls.** It walks off 20 blocks and stays on 21.
- **Record.** `Nuisances`: `ActorId`, `Anger`, and `Priority`, 0 for a player and 1 for a mob. Both kinds are known again after a restart. With its `TargetID` loaded it goes on without a roar.

## Shrieker

- 90 ticks of shriek, 200 between two calls that warn. `nearby_close`, `nearby_closer`, `nearby_closest`, then a warden, and another at every call after that.
- A warning fades after 12,000 ticks (not after 11,900, but after 12,050).
- Players share it up to 16 blocks from the block's *corner* (15.4 from its middle yes, 15.8 no). Darkness: 39 yes, 40 no.
- A warden within 24 blocks on every axis keeps it silent (24 yes, 25 no).
- The warden stands within 5 blocks across and 6 up or down. No room: `listening_angry` instead. It comes with an `agitated` and faces south. Within 6 blocks of the player it has 35 anger at once (60 of 60, none of 7 farther off).

## Not measured

- Whether the first boom after a *roar* waits the whole 200 ticks: 99 passed without one before a blow put it off.
- What it does to a player who has just got darkness from a shrieker: only one of the two was near at a time.
- Whether it hits somebody it does not see: behind the walls it had walked round them first.
- Between 4 and 6 blocks, where it stops striking back at once at who shot it.
- What it does about a noise it finds no way to, and how it walks to one far off.
- Whether the void and `/kill` reach it in the ground.
- `doMobSpawning` and Peaceful at a shrieker, how often it looks for a place, one broken while it shrieks, and what its event 2035 carries.
- Whom a called warden is angry at when several players are near.
- What cuts a sniff short when the player stands high above (after 20 to 50 ticks in six rounds).
- Whether a warden in the middle of digging can be called back or hurt.
- Whether a player's warnings are saved, and shriekers toward negative coordinates.
- Which game events it does not hear at all.
