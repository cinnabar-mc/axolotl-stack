# Pets, wild animals and the sulfur cube on BDS 1.26.71

Measured on 2026-12-26 on plain BDS 1.26.71, black box, with `tools/bds-gametest`: about 1,100 arenas with simulated
players, normal difficulty unless said. What scripts cannot see (poses, crumbs, sounds) was read from the packets of one
recording client (`--observer`). The scenarios are in [animals-bds-1.26.71/](animals-bds-1.26.71/); play one with
`python tools/bds-gametest/harness.py --slot DIR --port N run docs/research/animals-bds-1.26.71/pets_lands.js`.
Tables that tests read: `crates/unastar/src/entity/mob/testdata/bds-1.26.71-{pets,cubes}.json`, made by `distill.py`.
"Ours" is what stood here before.

## Pets

| Question | BDS | Ours |
|---|---|---|
| Tamed | a cat sits down; a wolf and a parrot stay standing | all sat |
| Health, damage | wolf 40, full at once, bites for 4; cat 20, 4; ocelot 10, 3 | the same |
| Walks to its owner | from 10 blocks on, new way every 11 ticks, on to the end of the way it has once within 2 | stopped at 2 |
| Teleports | when it finds no way at all, or the owner is more than 16 blocks (cell to cell) off: 16.2 walks, 16.5 does not, 12 + 12 does not, walled in at 12 it does | from 12 blocks |
| ... behind a wall, over a ditch | walks as near as it gets and stays there | teleported |
| Where to | the owner's own level, `stop_distance` + 2 blocks off on x or z (wolf, cat 4, parrot 3), up to 0.05 beside the middle. The one free place of 32 was found 700 times of 700 | 10 random tries, a block up or down |
| Which blocks | under it one that stops bodies, but not cactus, powder snow; in and over it none that does, no liquid, campfire, structure void. Fire, cobweb, wither roses, magma are fine (109 blocks asked) | none that hurts |
| Dead owner, spectator | followed; not followed | neither |
| On a lead | walks as far as the lead lets it, never teleports | stayed |
| `teleport_to_owner` | asks its filter every 20 ticks and lands 2 blocks off (44 of 44) | at once, 3 blocks |
| Sits and is hurt | gets up only if it panics: a cat by anything, a wolf by fire, not by magic or its owner's fist | always |
| Begging | `INTERESTED` without a break while the food is held | 20 to 40 ticks at a time |
| Sitting pets breed | cats do, one gets up and walks to the other; wolves do not | cats only side by side |

**Whom a wolf fights for its owner.** From the tick after the hit:

| | Owner hits it | It hurts the owner |
|---|---|---|
| Cow, sheep, villager, golem, horse, zombie, bat, armour stand, happy ghast | yes | yes |
| Creeper | no | **yes** |
| Ghast | no | no |
| Other player | yes, not with `pvp` off | the same |
| Pets of others: cat, wolf, horse | yes, all | yes |
| The owner's own pets | for one tick, then not | yes, until 60 ticks after the hurt |

Against an enderman the owner hit it joined only after 65 ticks (one try, not explained), against every other the tick after. Ours joins
against both the tick after.

How late it may join: 60 ticks after the owner was hurt (55 yes, 65 no); after the owner's own hit without end (240).

**Wolf armour** takes a hit whole for its damage rounded up, breaks by the 65th point and cracks with 60, 44, 20 left. The crack
names no actor; no other sound is sent. Past it go drowning, cold, magic, wither, starving, void, override, self-destruct; thorns,
piston, mace, temperature and `none` too, weakened by 11 points of armour (1.525 of 2.5).

**Llamas** frighten every wolf: 60 of 60 ran, strength 1 after 3 to 22 ticks, strength 3 and more after 3 to 7.

**Leaps**: 0.4 towards the prey plus 1.2 times the mob's own motion (wolf 14 leaps, cat and ocelot 23; those do not rise).

**Kills**: a cow that dies of something else pays experience for 400 ticks after the last hit of a player or a pet (90 to 360 yes, 50 of 50;
400 no, 4 of 4; without a hit never, 12 of 12). Ours: 100.

## A cat's night

30 cats, 30 sleeping owners. Every cat lay down on the foot of the bed about 20 ticks after its owner (flag `RESTING`, not
`LAYING_DOWN`). It gets `pet_slept_with_owner` the tick the owner wakes, teleports beside them the tick after, drops its gift the
one after that and has `cat_gifted_owner` one later. 25 of 30 dropped something (chance 0.7: 21 give or take 2.5): rabbit's foot 5, rotten
flesh 5, chicken 5, phantom membrane 3, rabbit hide 3, feather 2, string 2. All landed 2 and 4 blocks from the owner; the rule is not known.

**A free cat never sits on a chest, burning furnace or bed.** 32 cats alone with six chests and furnaces and two beds for 5,950 ticks
(`seats_long.js`): the longest rest on one was 528 ticks, off its middle. 36 cats, one to a pen with a chest, two furnaces and a
bed, watched by a client for 5,900 ticks (`seats_wire.js`): not one `SITTING` flag after they were told to get up.

A tempted wild cat is heard at once and then after 0 to 100 **seconds**.

## Foxes

- **They do breed**, 10 pairs of 10, 60 ticks after the second is fed, whether the player stays, sneaks, spectates or leaves. So
  do camels (2 of 2; up to 240 ticks, one sat). The two pairs without young on 1.26.51 are not explained.
- Food is gone 70 ticks after it is in the mouth: `EATING` at 28, crumbs at 29, 34 ... 69, no sound. `delay_before_eating` is in
  **ticks**. It acts as on a player: golden apple, stew, spider eye, chorus fruit (teleports). Cake and milk are kept.
- Asleep on the first tick under a roof by day; a cow within 12 blocks of its box wakes it within 10 ticks, and it sleeps again
  the tick the cow is gone. A sleeping one does not eat.
- A cub trusts who fed its parents and defends them, grown or not, against cow, zombie, goat and wolf. Whom the player hits does not
  matter. A fed fox itself gains no trust. Whether each of two feeders is trusted was not told apart.
- A chicken seven blocks off is preferred to a cod two blocks off: the lower priority number wins (6 of 6 red foxes).
- Berries all drop; the fox picks one up two ticks later.

**Raids.** The goal looks at one random block of its box a tick, so a garden is found by how much is ripe in it: before 1, 9, 36 and
100 plants the first bite came after minutes, 330, 200 and 130 ticks. Boxes: fox 25 x 25 x 5, rabbit 33 x 33 x 3. A fox waits 40
ticks at the bush, a rabbit bites every 41, six times.

## Pandas

- Sitting down: `TRANSITION_SITTING` and `SITTING_AMOUNT` + 0.15 a tick, `SITTING` in the seventh; up - 0.19 a tick, six ticks. The
  overshoot stays (1.05, - 0.09). Lying: `LAYING_DOWN` at once, the amounts stop at 0 and 1.
- `random_sitting`: at least `min_sit_time`, then a stop chance a tick (81 pandas, 107 sits: 198 to 213 ticks). The first after 646 to 1,816
  ticks, half by 1,200; the next 709 to 1,344 after the last.
- `lay_down`: 1 in 400 a tick, up again 1 in 2,000 (19 ends in 30,000 ticks).
- `snacking`: sits at once, begins to eat with 1 in 80 a tick (11 times), eats more than 100 ticks, then ends with about 1 in 14 a tick.
  Crumbs every 5 ticks, `EATING_COUNTER` counts, no sound. The next item near is taken the tick it stands. Reach: 6 blocks from its box.
- `sneeze`: 20 ticks of `SNEEZING`; 44 sneezes of weak cubs in 25,000 ticks (0.002 a tick: 50).
- `roll`: 32 ticks at 0.2 a tick, hops of 0.27; no motion in the 7th, 15th, 23rd tick.
- **Bamboo**: they fall in love wherever they are. A cub comes only with 8 stalks within 5 blocks; 7, 8 at 6 blocks, or shoots: none.
- Aggressive ones bite for 6 again and again, the others for 2 and once. The worried run from cows, players and zombies within 16 blocks,
  not from pandas. A held snack is not dropped at death.

## Young animals

A baby pig, panda, chicken, bear, cat or wolf is given its voice (`ambient.baby`) 60 ticks after its birth, 54 of 54: ten ticks for each second of its
`ambient_sound_interval`, as the drowned's 80 are of its 8.

## Rabbits, goats, armadillos, bears

- **Rabbit**: a hop moves by movement x `distance_scale` x 1.5, whatever the goal's speed. Setting out it takes the fast one if the
  goal's multiplier is over 0.6 (0.75 yes, 0.6 no), then regular ones with one tick on the ground. Onto a block it jumps with 0.4. Two on
  their way to each other rested 15 ticks instead. In the last ticks of a hop it does not push itself on; ours does and gets six hundredths farther. A ladder did not get one up. Kits from an egg on a golden rabbit: 134 of 168
  were golden, as with one in five drawing its own coat.
- **Goat, ram**: its target is gone when it sets out. It stands, then gains speed over ten ticks as any walking mob: 0.508 (k/10)² blocks a tick more each tick.
  Hit in the 14th; the target leaves at 1.975 across, 0.41 up.
- **Goat, jump**: stands 46 ticks, then leaves at 80 degrees (4 of 4) and flies without drag, 0.08 a tick down. The box, shrunk to 0.6,
  hangs in the middle of the body: it starts 0.26 higher.
- **Armadillo**: rolls up when a threat's box touches its own grown by 7 and 2 (zombie 7.65 off, 2.6 over it), looks every 4 ticks. A
  player who hit it is a threat for 400 ticks; a spectator is none. Rolled up it takes (damage - 1) / 2, but
  at least 1 of anything over 1 (1.1 to 3 all cost 1).
- **Polar bear**: hits neither through glass nor stone. A target stays its own at 46 blocks and not at 49. With a cub it goes for players at 10, 14 and
  18 blocks (when that one came within 16), not at 22, 30, 40.

## Sulfur cube

With a block in it, for each of the twelve kinds, to four digits:

- air: keeps 1 - 0.09 x `air_drag_modifier` a tick, on all axes; gravity 0.08.
- ground: times 1 - (1 - block friction) x `friction_modifier` (grass 0.6, packed ice 0.98).
- **bounce**: speed x `bounciness`, less gravity for what was left of the tick after the impact, found from
  distance = speed x t + 0.04 t². 65 bounces to 0.0001. A fall no faster than one tick of gravity does not
  bounce: none of 0.050 or less did, all of 0.081 or more. Walls: speed x `bounciness`, however slow.
- **push**: a player who moves within 1 block, centre to centre (0.987 pushes, 0.993 does not), adds every tick 2 x 0.3 of their speed x `push_scale_self`, straight away from
  them, and 0.3 of that upwards from the ground. Behind a slow one they make it faster; past it they push it back.
- water: planks, clay, wool, TNT, magma bob between 0.43 and 0.90 under the surface, 20 ticks a turn, all in step; the others sink. Ours rests.
- **hits** add to its motion `horizontal_power` along and `vertical_power` up, times the root of the damage (fist 1, iron sword 7) and
  1 - `knockback_resistance`, times two factors that hang on the aim (`aims.js`, 28 looks): along at most 1 and at least 1/3, up at most 1.2.
  Looking at its side lower down makes it steeper: aimed at the foot from two blocks off 0.33 and 1.2, at the middle 0.49 and 1.2, at 0.7 high 0.81 and 1.2, at
  0.85 1 and 0.99, at 0.97 1 and 0.68; from above 1 and 0.14; missing it 1 and 0.4. The nearer the player, the steeper. Aimed 0.4 beside its middle it goes 0.44 of
  its way to the other side. Not copied: every hit also goes 0.17 blocks' worth to the player's left, and one from a player who looks away goes anywhere.
  Without harm; so for anvil, explosions, contact, fall, falling block,
  cold, piston, stalactite, stalagmite, magma, ram, mace, temperature. Thorns, fire, lava, magic, drowning and the rest hurt it.
- TNT: 120 ticks after flint and steel, redstone under or beside it, fire or a burning arrow; not with `tntExplodes` off. Fire Aspect lights it too (3 of 3). After
  another explosion 19 to 57 ticks (12, creepers and TNT).
- magma: 1 every 10 ticks to whom its box grown by 0.4 touches, nobody blamed, no push. Frost Walker boots did not help.
- empty: hops 0.42 up, 0.157 (small 0.088) a tick, rests 10 to 29 ticks, 3 to 9 when tempted. Takes blocks within 8 blocks; 100 ticks after it
  was shorn again. The same block again is refused.

## Sniffers

Given the scent by its event (`sniffers.js`), 20 on grass:

- It digs up to 20 blocks away **along each axis** (9 of 20 more than 15), not within a square 20 wide. It walks onto the end of its path and
  digs there, 0.2 to 20 blocks from where it began. The item lies 2.25 blocks ahead of it exactly 120 ticks after `on_digging_start`, 20 of 20.
- The dig ends after 168 to 200 ticks. **`on_item_found` comes then, with `on_search_and_digging_success`**, not with the item. In 16 of 20
  `on_fail_during_searching` and `on_item_found` came once more a tick later; not copied.
- Four in stone with two blocks of dirt 8 away, their event fired again every 10 ticks: no search failed but where the event came again, and they
  set off about once in 170 ticks. Five random columns a tick out of 41 by 41 give one in 168: it **searches until it finds**. They never got to dig.
- A hit, food in a hand or water stop it the next tick, and then **both** `on_fail_during_searching` and `on_fail_during_digging` fire (6 of 6), so it
  stands up as after a dig. A lead does not stop it: tied to a stand, two failed only after 321 and 393 ticks.
- Eggs, 6 pairs: one egg each, 60 ticks after the two touched, one tick after it is pregnant, and the carrier is the one that was fed first, 6 of 6.
- Not asked: whether it digs the same place twice, a dig (not a walk) that is stopped, and whether the block under it or the one ahead must be a target.
