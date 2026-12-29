# The breeze, wind charges, the creaking and trial spawners on BDS 1.26.71

Measured on 2026-12-26 on plain BDS 1.26.71 (protocol 2259) with the `trials_*` groups of
`tools/bds-sweep/technical/scenarios` (played with `technical.py`; `BDS_VERSION=1.26.71` needs the
runner of `feat/v70-bds`) and distilled by `tools/bds-sweep/trials_fixture.py` into
`crates/unastar/src/entity/mob/testdata/bds-1.26.71-{breeze,wind,creaking,trial-spawner}.json`. Scripts
read every actor on every tick, scripted clients stood as players and recorded their packets. The
raw runs are `slot13-1.26.71/captures/technical` on the lane machine (not committed). Normal
difficulty, flat world. Positions of heights are over the feet, speeds in blocks a tick.

## Breeze

- **Shots** leave 1.416 up, 0.8 of its height, at 0.7 a tick, at the middle of the target: 0.9 of a
  standing player, 0.75 sneaking, 0.3 crawling, 1.45 of an iron golem. So `owner_offset` 0.3 and
  `target_offset` 0.5 count in heights, from the middle (anchor 2) and the feet (0). *We had blocks:
  1.185 and 0.5.* On normal there is no spread; on easy each axis is off by a gaussian of 0.0075 (40
  shots), the spread of every mob's shot.
- **Clock.** A shot 18 ticks after a landing (234 of 235), a jump 15 after a shot (237 of 237), two
  shots without a jump between 30 to 52 apart: 30 and the walk. The step after a goal's start does not
  count.
- **Jumps** (238). Spot and speed are settled when it crouches, ten ticks before it leaves. The spot is a
  block behind the target: off its back by a gaussian of 45 degrees (half of 90), the *square root* of a
  draw between 4 and 8 away, 2 to 2.83 blocks. It aims at a point one block over the ground there and 0.35
  off the middle along x **and** z, both with the sign x has towards the breeze. Of the authored angles
  the first in random order that needs no more than 1.4 is taken. 233 of 238 launches are that, to 0.001.
- **In the air** nothing slows it; gravity takes 0.08 a tick. The first tick lifts it 0.2655 besides. After
  landing it slides two more ticks at full speed.
- **When it cannot jump.** It needs the four blocks over the one it stands in free (roof five up: jumps; four
  up: never). A roof over the landing side, two or four high, does not stop it: the flight is not checked.
- **Walks** start within 4 blocks of the target, or when it cannot jump. From 18 blocks it jumps at once; from
  21 and 23 it walks to within 4 to 8 in one go. *We walked from beyond 8.*
- **Packets.** `mob.warning` at the target, `shoot` at its middle, `jump` and `land` at its feet; no
  `charge`. Flag `JUMP_GOAL_JUMP` from the crouch to the landing. A burst is `LevelEvent` 3610 with data 3.

### What bounces off it

Arrows, tridents, snowballs, eggs, pearls, bottles, potions, llama spit and fishing hooks turn by 180 degrees give or
take 20, at half their speed, with `reflect`. Then **they stay where they met it** as long as it stands
there, while gravity and drag go on changing their motion, and fly on with that once it leaves. They stay
their thrower's: a pearl takes them along, with 5 damage, and one that came back flew through its
thrower and hit nobody. Their climb or fall is flattened to 0.39 to 0.48
of the angle; the rule is not known. A rocket pushed at it flew through it. Wind charges burst on it for 1.

## Wind charges

- **Place.** 0.25 in front of the block it hits, or where its tick ends when it hits an actor; the event (3614
  with data 1, 3610 with data 3: the power without its fraction) and the sound are there.
- **Push.** `(1 - distance / (2 x power)) x exposure x knockback_scaling` from there towards the eyes, 41 of 45
  on open ground to 0.01: distances and eyes as for an explosion. Players in creative are pushed, spectators
  are not, armour's knockback resistance counts. Items, orbs, TNT, boats, arrows and end crystals (1.2) are
  pushed; armour stands, minecarts, iron golems, shulkers and wardens are not. A push aims at 0.9 of the height
  of most mobs, 0.76 of a breeze's, 0.85 of a creaking's; without a tick of gravity in the first motion the
  fixture gives half the height of TNT and items and the feet of orbs, arrows and crystals. A sneaking player's
  aims lower, a boat gets 0.4 of the strength. *We aim at 0.9 of all, push minecarts, and push no arrows and no crystals.*
- **The fall it spares** is the one down to where the player was: 4, 6, 10 and 16 blocks over the floor cost
  1, 3, 7 and 13. Pushed in mid-air 9 blocks up, it counts from there. The breeze's spares nothing.
- **Blocks.** Wooden and copper doors and trapdoors, gates, buttons, levers, lit candles and candle cakes
  and **bells**. Pots and chorus flowers break, and dripleaves tilt, only when hit themselves. 36 other kinds
  do nothing. No wall hides a block, not even two of bedrock. A lever is thrown up to 1.8 blocks from a wind
  charge and 4.7 from a breeze's: an explosion's rays that pay no resistance.
- **`mobGriefing` off** stops nobody's, and not a player's.

## Creaking

- **The look.** Within 60 degrees of its head, its middle or half a block over its feet, at any distance: 12
  blocks wake it, one that hunts is held within 24. One row of holes in a wall is enough, 0, 1 or 2 up.
  Creative and a carved pumpkin do not count; a skull, invisibility, blindness and sneaking change nothing.
  Turned 62 degrees left or 65 up BDS still felt it at 4 to 10 blocks, though not 60 right: not explained.
- **What a look goes through.** All blocks were asked (1,191): glass, stained and tinted too, panes, iron and
  copper bars and copper grates do not hide the player, everything else does as its collision box does,
  leaves and barriers included. *We had every box hide it.*
- **Any player** will do: it stands still for one 20 blocks off while another 4 blocks away looks away. *We
  asked only the nearest.*
- **Sounds.** `stare` at its head with every scan that finds a look, every third tick, and `mob.warning` and
  `activate` with the first.
- **Blows** of 3, 40 ticks after it was let go and every 40 from then on, with `attack`.
  Pressed against a pane, a fence or bars with its player 0.2 blocks behind them it never hits.
- **Crumbling** is `LevelEvent` 16478 (particle 94) at its middle, to the whole dimension. *We send 2009.*

## Creaking heart

- Awake from 12601 to 23400, all hearts on that tick. Both ends need a pale oak log or wood, stripped or not,
  along its axis.
- A call comes 22 to 46 ticks after the last creaking went (117, on average 33.7): what is left of one wait of
  20 to 24 ticks and all of the next. It appears anywhere on a square of 16 blocks each way (121), if a
  player's feet are within 32 blocks of the block's corner, with `LevelEvent` 2004 (769) and
  `creaking_heart_spawn` there and at the heart.
- Resin: two or three clumps (16 of 32), all on one of the logs beside the heart, once in 100 ticks. The trail
  is `LevelEvent` 9816 with 20 at the heart, then 50 with 1 and 1, and `block.creaking_heart.trail` ten times
  from 0.2 to 0.92 of the way, whose data is 2000 times the way less 1000.
- A comparator reads `15 - floor(15 d / 32)`, `d` from the middle of the heart's bottom to the feet.
- Past 34 blocks it crumbles (33.8 stays, 34.2 goes in two ticks). It hunts up to its 32 blocks and waits
  there. *Ours does not start on a way that leads out of them.* A broken heart's creaking is gone 49 ticks later.

## Trial spawner and ominous item spawner

- BDS saves what a placed one uses: range 14, 6 mobs and 2 more a player, 2 at once and 1 more, 20 ticks between
  two, rest 36,000, the same reward tables (key or consumables, 1:1) ordinary and ominous. Its `ominous_config` lists no mobs.
  Those in the structure files of a chamber (read on 1.26.51) do, with the `equipment` they carry, or are only
  the name of such settings: by that we tell whose mobs are armed.
- First mob 40 ticks after it wakes, then one every 20 at least. *We had none and 40.* The shutter 40 after the
  last, the first reward 20 after that, 30 between two, 30 to the rest. Rewards come out 0.875 up.
- No `detect_player` and no `charge_activate`. `spawn_mob` sounds at the mob. Events 3611, 3612, 3613 and
  3616 stand at the block's corner.
- An omen: ominous with the next look, Trial Omen for 18,000 ticks a level, the mobs anew.
- An item hangs whenever the world's clock is a multiple of 160, over all spawners at once, over a mob or a
  player (even odds), at its exact place, 2, 3, 4 or 5 over its eyes (1.52 for a player), with a 3612 at the
  spawner. It hangs 60 to 120 ticks, is heard at once, 35 ticks before it lets go and then. Actor data 16 is the
  item, 17 the wait. A lingering potion leaves at 0.5, a wind charge at 1.5, an arrow at 1.1.

## For docs/quirks/bds.md

Odd, and copied: the square root in the breeze's landing distance; the one sign for both axes of its landing
point; projectiles that hang in a breeze; pushes that work levers through bedrock; an ominous item clock all
spawners share.

## Not measured, or not copied

- About once in thirty shots ours walks a step first and jumps 24 ticks after the shot, not 15.
- A rocket from a crossbow: it was still on its way when its scene ended. Hooks bounce on BDS and not here.
- Obstacles in the breeze's sight line (`line_of_sight_obstruction_height_ignore`), its cooldown after a hurt, `ranged_fov`.
- The push on a flying player (ours never took off in the scene: it was pushed and fell as one who stood), and
  what else than standing ends the spared fall.
- Where a charge bursts that hits an actor with a block right behind: ours bursts 0.25 before the block.
- Whether an enderman, too, feels the look of any player and not only of the nearest.
- Where an item hangs under a low roof, an omen during a rest, the arms of a chamber's ominous mobs.
- Known and still different, in files of other lanes: the crumbling event (`mob/event_actions.rs`), the creaking's
  way to the edge of its range (`mob/ai/go_home.rs`), the places of the breeze's sounds (ours: `shoot` at the
  muzzle, `jump` and `land` at its middle; `mob/ai/mod.rs`, `mob/combat/ranged.rs`).
