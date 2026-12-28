# How the wither grows and fights on BDS 1.26.71

Recorded on 2026-12-26 from plain BDS 1.26.71: a script pack read the wither, its skulls and what they hit in every tick, and
scripted players kept every packet. Flat world, a player that does not die (Resistance, Health Boost) and stays in its place,
one wither for each player, far apart, up to ten at once. All ticks are the server's own, counted by the pack; four sessions ran below its
pace (`half` 0.83 to 0.88, one of `slams` 0.93), which changes no count.

- Scenes: `tools/bds-sweep/technical/scenarios/wither_fight.js`, `wither_half.js` with the cases in `technical/wither_cases.js`.
- Table: `crates/unastar/src/entity/mob/testdata/bds-1.26.71-wither.json`, written by `tools/bds-sweep/wither_table.py`
  (49 withers, 140 flights that nothing disturbed, 84 dashes). Tests: `mob/tests/wither.rs`, `mob/ai/wither/tests.rs`.

Ticks count from the summon. "Feet" are the wither's position. **Hurt** means damage; health set by a script changes nothing below.

## Growing

| Difficulty | Health | A tick | Full after | Burst |
|---|---|---|---|---|
| easy | 300 | 2 | 150 ticks | tick 200 |
| normal | 450 | 3 | 150 | 200 |
| hard | 600 | 3 | 200 | 200 |

- It starts with 1 and gains `ceil(maximum / 200)` a tick. `UpdateAttributes` and `INV` (199, 198, ...) are sent every tick, the boss bar
  every 20 or 21 ticks.
- Every player hears `spawn` (`is_global`) in ticks 17, 40, 58, 74, 88, 100, 112, 123, 133, 143, 152, 161, 169, 177, 185, 193, 200 and once more
  with the burst. The players were up to 3,600 blocks away; another dimension was not asked.
- The burst has power 7 and is 2.7 over the feet. After it the wither's movement is 0.6, where the pack says 0.25.

## Volleys

Three black skulls and a blue one, then it moves, then the next volley.

- Ticks between two skulls: **20**. A hurt that leaves at most 5/6 of the maximum halves them to **10**, one that leaves at most 4/6 to **5**.
  The hurt that takes it to half sets them back to **20**; 2/6 and 1/6 halve them again. Found with withers 2 points above and
  below each sixth. One hurt halves once, however deep it goes.
- On **easy they always stay 20**.
- The timer runs all the time and starts anew when it runs out, whether the wither may shoot or not.
- A skull starts 2.6 over the feet and one block ahead of its head's column. It is aimed from 3.0 over the feet at the target's eye less 0.1
  (1,088 skulls: 1.46 and 1.50 off the head's height on average) with the pack's spread. Speeds 1.2 and 0.6.

## From place to place, until half its health

- 40 ticks after the blue skull it picks an angle at random and flies to `ceil(target + 10 (cos, sin))`: the corner of a block about 10 blocks
  from its target. All 126 flights of the first sessions fit that; `floor`, `round` and a radius of 9.5 or 10.5 do not.
- Its push is 0.1764 a tick towards that place (after a start of ten ticks in which it grows by a tenth each), with the air's drag of 0.91. Within
  0.316 of the place it stops pushing. It is often too quick to end a tick there: then it turns round and comes back, which looks like
  strafing. After it stops it glides about ten blocks on, so it ends anywhere from 1 to 27 blocks from its target.
- While it flies, and for two ticks after its last push, its height is `floor(y) + 0.5` exactly.
- It may shoot again 21 ticks after it arrived, at the next time its timer runs out. So the pause is 75 to 120 ticks at 5 a skull and 80, 100 or 120
  (23 %, 49 %, 27 % by the rule; 26 %, 47 %, 24 % recorded) at 20.
- Under a roof five blocks up it did not move at all and shot a volley every 60 ticks. What it checks was not found out.

Otherwise it hovers: it sinks as any body does and keeps 0.6 of that, and where its feet are under the target's eye + 5 it is pushed up by 0.3.
It climbs a tower of 20 the same way, and attacks from 60 blocks away. Without a target it sinks to the ground.

## At half its health

1. The hurt makes it fall, one block a tick faster each tick, wherever it is; one on its way to a place gets there first (it fell 4 to 6 ticks after the hurt, others after 1 or 2). `AERIAL_ATTACK` turns 0 at once.
2. One tick after it is down it bursts again: power 7, 3.0 over the feet. On normal and hard **three wither skeletons** come out of the
   middle of it, on easy none.
3. It lies on the ground for 80 ticks and shoots from there.
4. From now on it hovers at its target's eye.
5. It stays in its place. After the first volley, and then after every second one, it **dashes**: 99 ticks after the blue skull, nine ticks
   of two blocks, straight through where its target was 20 ticks before that, and stops at once. All 84 dashes had these numbers.
   The other volleys come 60 ticks after the last. If no volley was under way when it fell, the first dash comes as it gets up.
6. A dash does **15 damage** to everybody in its way, its own skeletons too, on normal and hard. A player without armour lost 8.5 on easy, 15 on normal and 22.5 on hard, scaled as any mob's blow.
7. A dash breaks what is within two blocks of its box: 6 x 8 x 6. The blocks drop.

Between these it drifts by up to 0.05 a tick: it strolls in the air.

It did not dig itself in: on 45 blocks of stone it went one block down. In one of five long fights on loose ground it sank three blocks, into holes its
own bursts had made.

## What it breaks

| | breaks | leaves |
|---|---|---|
| 20 ticks after a hurt, within one block of its box: 4 x 6 x 4 | obsidian, crying obsidian, ancient debris, netherite, ender chest, enchanting table, respawn anchor, vault, trial spawner, spawner, heavy core, budding amethyst, lodestone, beacon, conduit, dragon egg, ice, **jigsaw block, water, lava** | reinforced deepslate, bedrock, barrier, allow, deny, border block, the three command blocks, end portal and its frame, structure block, structure void, light block |
| dash | the same as far as asked: stone, planks, end stone, iron, ancient debris, crying obsidian, netherite, ender chest, water | **obsidian**, reinforced deepslate, bedrock |
| blue skull | end stone, obsidian, crying obsidian, netherite, ancient debris | reinforced deepslate; water and lava stayed in three hits each |
| black skull | planks, stone | end stone, obsidian, netherite, ancient debris, crying obsidian |

Not asked: nether portal, end gateway, moving piston (no command places them).

Box height: the summon `AddActor` capture (`crates/bds-extractor/captures/1.26.51/operator/summons/wither.bin`) reports a height of 3.5, whereas from the tick after summon BDS returns to the definition's 3.0 height (observed in the two BDS 1.26.51 `spoils` recordings summarised in `crates/unastar/src/entity/mob/testdata/bds-1.26.51-wither-death.json`, where eye height is 2.55 = 0.85 x 3.0). Both the 4 x 6 x 4 hurt box (±1 around 0.9 x 3.0) and the 6 x 8 x 6 dash box (±2 around 0.9 x 3.0) measured on BDS 1.26.71 match that 3.0-block height across fractional foot heights.

## Heads

- An **idle side head** (2.2 up, 1.3 aside) looks around every 10 to 19 ticks while the wither may shoot, and at the 17th look shoots a blue
  skull at a random point within 10 blocks across and 5 up or down. Every hurt counts as three looks. Not on easy. The rule gives 514 ticks
  between two while it flies about, 533 while it dashes, 247 without a target; recorded 510 (30), 529 (24) and 251 (14).
- When the wither **turns to another target**, a side head keeps the one before and shoots black skulls at it, 40 to 59 ticks apart. With one player and up to six
  golems beside it nothing else made a side head attack: 7 fights, 1,500 ticks each. Seen in two fights, twelve skulls.

## What hurts it

- It has **4 armour points**: 20 damage cost 19.36, 3 cost 2.7, 2 cost 1.76, 1 costs 0.86.
- Nothing: fire, fire tick, lava, magma, drowning, fall. Whole: freezing, flying into a wall, magic, wither, stalagmite, sonic boom, starving, void, override.
  (`suffocation` damage is refused for any mob.)
- It takes no effect but instant health, which hurts it, and instant damage, which heals it.
- After half its health arrows bounce off it, and snowballs, eggs, wind charges and ice balls do nothing. It **stays so when it is healed over half**.
- It regains nothing: not in 4,000 ticks, nor from a kill.
- A player who hits a blue skull sends it where the player looks, one block a tick. It hurt the wither for 1.8 and 3.3, also after half its health.
  Snowballs and arrows that a script threw at three skulls went by; whether a hit turns them is open.

## What it leaves

- Whom it attacks: player, cow, villager, iron golem, creeper, bat, enderman, sheep. Not: ghast, zombie, phantom, armour stand. A player shut in bedrock is not found.
- Killed by its skulls, two sheep and a bat left a wither rose as an item, on grass, soul sand and stone, also with `doMobLoot` off. A villager who fell and
  one who died of the effect left none.
- Its skulls gave Wither II for 200 ticks on normal, 800 on hard, none on easy.
- It dies the same whoever kills it, on every difficulty: 200 ticks later a burst of power 7 (it breaks nothing in the air), the star and its experience.
  That the star never goes was not waited for.

## The wiki's article, line by line

| Claim | BDS 1.26.71 |
|---|---|
| 220 ticks beyond harm | **200** |
| 300 / 450 / 600 health, the bar fills | yes |
| blast of power 7 | yes |
| three black and one blue skull, then another place | yes |
| about 4 blocks above reach | 5 over the target's eye |
| quicker at 500 and 400 health, anew at half, quicker at 200 and 100 | on hard. It is 5/6, 4/6, 2/6, 1/6, so 375, 300, 150, 75 on normal, and **never on easy** |
| blue skulls at random when it finds no way | no: they come all the time, on normal and hard |
| blue skulls can be hit back and hurt it | by hand yes; by projectiles open; "not on the heads" not asked |
| crashes at half health, big explosion, 3 skeletons, not on easy | yes |
| dashes into the ground, about 40 blocks | not seen |
| dash after every second volley, at high speed | yes |
| the dash breaks 6 x 8 x 6 | yes |
| cannot dash through obsidian, its blue skulls break it | yes |
| armour stays after healing | yes |
| regains health | **no** |
| breaks 3 x 4 x 3 when hurt | **4 x 6 x 4** |
| breaks no liquid; blue skulls remove water and lava | the other way round: its hurts remove both, the skulls did not |
| immune to freezing | freezing damage hurts it; whether it freezes was not asked |
| skulls 0.3125 wide | 0.15 in the actor data; the sound of its start is 0.156 over the head |
| roses always as an item, also without mob loot | yes |
| always 50 experience | the same four orbs whoever kills it |
| star never goes | not asked |
