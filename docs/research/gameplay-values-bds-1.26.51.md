# Gameplay values we guessed, measured on BDS 1.26.51

Measured on 2026-12-24 with `tools/bds-sweep` on the superflat world (slot 2, Endstone 0.11.12, or
plain BDS where it says so). Each question had a control case in the same run. "Ours" is the code this
branch started from; nothing in the server was changed here. The server was matched to these tables
afterwards, with tests that replay them; what still differs is in the parity rows: ours hands the items in a
closed enchanting table back, and names a TNT nobody lit as nobody's. The jobs are described in the
[harness README](../../tools/bds-sweep/README.md).

## Infested blocks

Data: `crates/unastar-data/data/measured/infested/infested_release.json`.

| How the block goes | Silverfish on BDS | Trials | Ours |
|---|---|---|---|
| creative break (hand, pickaxe, Silk Touch) | none | 23 | none |
| survival break with a pickaxe (the control) | one | 3 | one |
| TNT or creeper | one per block it breaks | 160 blocks in 20 blasts | none |
| `/setblock ... destroy`, `/fill ... destroy`, also `/setblock stone destroy` | one | 45 | none |
| `/setblock` without `destroy` | none | 9 | none |
| `destroy` commands with `doTileDrops` off / on peaceful | none | 45 / 45 | none |
| blasts with `doTileDrops` off / on peaceful | none | 48 blocks in 6 / 24 in 3 | none |
| creeper with `mobGriefing` off | block stays | 24 blocks in 3 blasts | same |

The silverfish comes in the tick the block goes, with full health: the blast that frees it does not hurt it.
Where it stands follows one rule in all 45 command cases and in the survival breaks of
`infested_break.json`: it starts on the block's lowest corner while the block is still there and is pushed
out of it by its half width, 0.2, along x or z, whichever overlap is smaller in single precision; x when
they are equal. So at x = 29, z = 15 it moves along z and at x = 29, z = 21 along x. Ours always moves it
along x.

## Concrete powder and water

Data: `crates/unastar-data/data/measured/liquids/liquids_powder_*.json`; three runs each, all alike.

| Case | BDS | Ours |
|---|---|---|
| set, `/setblock`, clicked or landing with water (a source or flowing) on a side or above | concrete in that tick; the client is sent concrete only | same |
| water only diagonal, only below, or only in the cell the powder takes | stays powder (over open water it falls in) | same |
| water arrives beside or above powder that is there | concrete one tick after the water shows | in the same tick |
| a waterlogged block beside, above or below, its water shut in | stays powder, also after a block update | hardens |
| the same with room for its water to flow out | concrete 11 ticks later, when that water reaches it | hardens at once |
| falling through water | stops and hardens in the first water cell that has water beside or above it: the surface cell of a pool, the second cell of a shaft one block wide; from 1 to 8 blocks up | falls to the bottom, hardens there |
| falling past water in the next column, from air to air | keeps falling | same |
| lava | nothing | same |

Powder set without a block update beside water hardens two ticks later, with its own check for falling.

## doTileDrops off, and experience from destroyed ore

Data: `crates/unastar-data/data/measured/block_updates/tile_drops.json`; three runs a case, with the rule on as the
control.

| Case, rule off | BDS | Ours |
|---|---|---|
| a torch popped or washed away; stone or diamond ore under `/setblock ... destroy`; dirt, stone, ore and a torch in a TNT blast; snow under a shovel | nothing drops | same |
| diamond ore mined | no item, no experience | same |
| a chest with five diamonds mined, destroyed or blown up | the diamonds fall, the chest does not | same |
| sand landing on a torch | drops as an item | same |
| a silverfish hurt by the player among six infested blocks | all six blocks break, no silverfish comes out (rule on: six) | silverfish come out |

With the rule **on**, diamond ore gives experience orbs also when a command destroys it (3 of 3) and when a TNT
blows it up (3 of 3). Ours gives none in either case.

## Creeper damage

Data: `crates/unastar-data/data/measured/explosions/creeper_hits.json`, `creeper_player.json`.

The falloff is TNT's: `(i^2 + i) / 2 x 7 x 2 x power + 1` with `i = 1 - distance / (2 x power)`, power 3 or 6
charged, a mob's distance less half its width. But the distance starts **1.62 blocks above the creeper's
feet**; TNT's starts at its middle, 0.49 up (measured again as the control). With that, all 72 blasts on
pigs (1 to 6 blocks and two diagonals, 3 each) come out within 0.0005 and all 40 on the player within
0.005, at easy, normal and hard. Ours starts at the creeper's middle, 0.9 up: 29.9 instead of 25.1 at one
block, 9.8 instead of 8.6 at four. At 6 blocks a normal creeper does not hurt the player, ours neither.
The attacker of the damage is the creeper.

## Recipe unlocking and doLimitedCrafting

Data: `crates/unastar/src/crafting/testdata/bds-1.26.51-recipe-unlocks.json`; three runs a case, all alike but for
a tick here and there.

| Case | BDS | Ours |
|---|---|---|
| a locked recipe crafted in the 2 x 2 grid with `doLimitedCrafting` on, in survival, creative or adventure; taken away with `/recipe`; under every pair of the two rules (78 crafts) | crafted, never refused | refused, status 3 |
| recipes that name no unlock condition, or are always unlocked, under the rule | crafted | crafted |
| an item arrives with `doLimitedCrafting` on, `recipesUnlock` on or off, in survival or creative | unlocks nothing | unlocks if `recipesUnlock` is on |
| an item arrives with `doLimitedCrafting` off, `recipesUnlock` on or off | unlocks | nothing if `recipesUnlock` is off |
| two to five kinds of item in one tick, in either order | one list, sorted together in the `/recipe` order | same |
| the tenth slot filled in the tick another item unlocks something | one list, the chest first | same |
| items from before `doLimitedCrafting` went off | unlock nothing when it does; the next new item does | same, for `recipesUnlock` |
| a recipe taken with `/recipe`, its item held; another item given; more of the item given (or cleared and given) | stays taken; stays taken; comes back alone | same |
| getting into water (a source, a thin flow, a waterlogged slab at the feet) | the ten boats and the raft one tick later, in a list of their own after the items' of the tick before | in the tick, before the items' |
| all recipes taken while in water | boats and raft back in that tick | only the next time in |

So on BDS `doLimitedCrafting` is what stops unlocking, and nothing on the server keeps a player from crafting a
locked recipe this way; that is left to the client. Crafting from the recipe book (its own request) was not
tried. The saved player our `recipesUnlock` rule came from had `doLimitedCrafting` on as well.

At a join everything the player holds counts as arriving: two players given an oak log and a bone while
`doLimitedCrafting` was on got both items' recipes in one list right after the saved one when they came back with
the rule off; a third, whose items had unlocked before, got nothing new (`scripts/recipes-join.txt`). As ours.

## Enchanting table requests

Data: `crates/unastar/src/server/game/inventory/stations/testdata/bds-enchanting-requests.json`. One request per
trial: craft an offer, consume the sword, consume lapis or not, take the result.

| Request | BDS | Trials | Ours |
|---|---|---|---|
| creative, no lapis in the table, 0 levels, each offer | accepted | 18 | same |
| creative, 5 lapis in the table, the request names none, 0 or 30 levels | accepted; 5 lapis and all levels left | 18 | same |
| creative, the request pays 1, 2 or 3 lapis, 0 or 30 levels | refused, status 24; nothing used | 27 | accepted, takes the lapis |
| survival, third offer costing 1 or 2, at level 2 / 3 / 4 | accepted; 0 / 0 / 1 level and 2 of 5 lapis left | 7 / 3 / 2 | refused below level 3 |
| survival, third offer (cost 30) at 30 levels, pays 3 | accepted; 27 levels, 2 lapis left | 3 | same |
| the same with 0 levels / no lapis in the table / lapis not named | refused, status 39 / 40 / 18 | 3 each | 39 / 40 / not compared |

So the level has to reach the offer's cost only; the price is the offer's position in levels, or what the player
has.

**A closed table keeps the sword.** This rests on one refused request in one session (`closed` in the fixture), whose
client took nothing out before it closed: after that close the player had no sword, and in each of the 54 windows
after it BDS refused to put a new one in the taken slot, although `/clear` ran before every window. Whether the lapis
stayed too was not seen, as the sword's refusal hides it. Ours hands both back when the window closes. Not measured: what
becomes of them when the player leaves, dies or is saved, and any other station.

## Block light

BDS sends no light levels; wheat, grass and monsters are the sensors. Data:
`crates/unastar-data/data/measured/light/`.

- **Crops.** Wheat in a sealed, roofed cell grows when its own cell has a block light of 9 and never at 8
  (four plants per level, 75 random ticks each), whether the light comes from the side or from above.
- **What a cell takes.** Light entering a cell loses the cell's dampening, at least 1. Wheat needs 11 behind
  one cell of air, glass, oak leaves, slime, honey or powder snow (each takes 1) and 13 behind a hopper
  (3); water between two panes of glass takes 1; oak leaves standing in water take 1, not 2: the larger
  value counts. All as ours.
- **Ice** melts to water at random ticks with a light block of 12 beside it, not of 11 (its own cell then has 9
  and 8 if it takes its 3). It takes at least 2: with a light block of 11 wheat grew behind air in 4 of 4
  cells and behind unmelted ice in none. More could not be told, because it melts before wheat behind it
  could have light enough.
- **Grass** spreads when the cell over the spreading grass block has 9, not at 8, and the dirt needs no light
  at all: it turned with 0 over it (96 of 96 cells at 0 to 9, `ice.json`). A grass block under air does not die in the dark.
- **The sky counts darkened.** Under the open sky wheat grew and grass spread in 8 of 8 cells each at noon and
  at time 12950 (the sky darkened by 6, which leaves 9), and in 0 of 8 at 13150 (by 7) and at midnight; with a
  light block near, in 8 of 8 at midnight. Ours counts the undarkened sky, so both go on all night.
- **Glowstone and sea lanterns**, which let no light in, light the cell beside them with 14, one less than they
  emit: behind media that leave 9 wheat grew in 4 of 4 cells each, behind media that leave 8 in none. As ours.
- **Monsters need a block light of 0 at their feet.** At midnight, 800 ticks per level (`spawns.json`):
  under a stone roof 107 and 83 monsters spawned on the dark floor and none on a floor at 1, 2, 4, 7 or
  8, except slimes (5), which ignore light, and two endermen, which teleport in their spawn tick and
  may have come down from the roof. The unlit top of the roof made 65 to 87 each time (`on_roof` in the table, not among its `monsters`). In the open 86 and 72 on
  dark ground; on lit ground (1, 4 and 7, twice each) only slimes and, four times, a zombie 0.6 up (in
  the two that recorded it, on a zombie horse), whose own spawn rule takes light up to 7 and brings the rider. Same rule as ours, slimes included, and
  the zombie horse, which asks for no block light of 0 (`entity/spawning/tests/horses.rs`). Our zombie
  sits on the seat, 1.1 up, not 0.6.

## What a mob hits through

Data: `crates/unastar/src/entity/mob/testdata/bds-1.26.51-melee-sight.json`. A frozen mob and the player
less than 0.8 blocks apart; blocks put between them for three spells per trial, with hits before and
after as the control. `tools/bds-sweep/sight_fit.py` looks for the eye height that explains a mob's cases.

- **One rule for all four mobs:** a hit needs a clear straight line from the mob's eye to the player's.
  Closed doors, open trapdoors, panes, bars, glass, stone and leaves stop it where the line meets them; a
  one-block gap lets it through if the line passes the gap. One eye height per mob explains all 18 cases of
  the zombie (1.44 or more; one exception, below), the wither skeleton (1.43 or more), the spider (0.26 to
  1.31) and the silverfish (0.09 to 0.23).
- **A fence is one block tall for sight,** not the 1.5 that stops a body: the spider hits over a single one in
  every spell, on a line 1.2 to 1.4 up, and no eye height explains its cases with the taller box. Ours tests the
  collision boxes.
- **`track_target` changes nothing here.** The spider, the silverfish and the wither skeleton, whose goals set
  it, do not hit what they cannot see, also not through a closed door. Ours lets every such goal hit unseen
  targets. The cave spider and the endermite, whose goals set it too, were not tried.
- **A crawling or swimming player counts with its low eye.** Under a ceiling that starts at its head it is
  hit in every spell by all four mobs. A zombie moved from 0.7 to
  1.25 blocks away hit a crawling player in 24 of 24 spells; from the nearest spot the ceiling cuts every
  line to an eye above about 0.38. A swimming one was hit in 18 of 24, the misses spread over all
  distances, for a reason not found. Ours uses the standing eye, 1.62, and does not hit either.
- **A mob in the cell of a block at its feet** (a pane, bars, a fence or a gate) sometimes does not attack
  at all for a while (12 of 36 spells of the zombie, none of 15 one cell further back). It keeps its
  target; the likely reason is that it finds no path out of that cell. Not a matter of sight.

## Half-open doors

Data: `crates/unastar/src/entity/mob/testdata/bds-1.26.51-door-halves.json`. A player's click switches only
the lower half's `open_bit`; `/setblock` of the lower half places both halves alike. With only the lower
half open a zombie and a walking player pass (3 of 3 each), with only the upper half open neither does (0
of 3), as with a door that is all open or all closed. As ours.

## Pistons

Data: `crates/unastar-data/data/measured/pistons/pistons_fliers.json`. A piston pushes a bat that is in its
way like the pig of the control, to the head's edge, half a block a tick, although only the pig has
`minecraft:pushable_by_block`. It never moves a vex (0 of 8), whose `minecraft:physics` has no collision.
Ours pushes the vex too.

## The drowned's ambient sound

BDS plays no ambient sound itself: the client does, from the name in the mob's actor data
(data: `crates/unastar/src/entity/mob/testdata/bds-1.26.51-drowned-ambient.json`, twelve frozen drowned per run). Dry (24 of 24) and with one block
of water at its feet (24 of 24) the name stays `ambient`. In water two or three blocks deep (48 of 48) a
`SetActorData` changes it to `ambient.in.water`, every time on tick 71 of the run, about 81 ticks after the
summon, not at once. The depth is as ours. Ours changes the name in the tick the condition turns; what
BDS's delay counts from (the summon, a fixed period) was not measured.

## The enderman

Data: `crates/unastar/src/entity/mob/testdata/bds-1.26.51-enderman-more.json`. A frozen enderman at midnight on normal, put back to
its spot every five ticks.

- **Any block overhead keeps the rain off.** Under a roof of stone, glass, leaves or slabs 20 blocks up it was
  never hurt in 12 runs of 300 ticks; in the open it was hurt by the tenth tick and gone within 30. One block
  of stone, glass or leaves two blocks over its head does the same for its own column: in nine such runs
  (about 2,000 ticks under it) 18 of 19 hurts came in the very tick a teleport took it out into the rain; the
  other fell on a run's last tick, where the next position is not known. As ours.
- **Snowfall hurts it like rain, a desert keeps it dry.** On a stone platform at y 110 in a natural world (seed
  12345), `/weather rain`: on plains hurt in its first tick and gone within 8, in 3 of 3 runs; on an ice plain
  the same, gone within 11, in 3 of 3; in a desert never hurt in 3 runs of 300 ticks. The ice plain's platform was
  cold enough to snow: 21 of 49 water blocks in it froze within 490 ticks, none on the others (no snow had
  settled by then, so the snowfall itself is inferred). Ours takes no harm from snow; the desert is as ours.
- **It dodges every projectile like an arrow.** A dispenser two blocks away on the open floor: arrows 20 of 20,
  snowballs 20 of 20, eggs 20 of 20, tridents 8 of 8, fire charges 19 of 19, wind charges 19 of 19,
  experience bottles 17 of 17 and splash potions 9 of 9, with no hit among them (shots at a spot it had
  already left are not counted). As ours.
- **It tries 64 places to dodge a projectile.** With water over the floor but for a few dry posts, one try
  lands with a known small chance (from the measured rule that it draws a point in its cube and drops it),
  so the share of dodged arrows gives the number of tries: 24 posts, 166 of 300 dodged, 63 tries (95 %
  range 54 to 74); 96 posts, 171 of 179, 63 (50 to 77). 32 would dodge 33 % and 79 %, 128 would dodge
  80 % and over 99 %. As ours.
- **How often it teleports by itself depends on brightness, block light included, and on the open sky; the
  time of day alone does not count.** Teleports from its own spot, 2,000 ticks a case, against a model
  without a fitted number (its random timer, 1 in 300 ticks, plus the chance the component names):

  | Where it stands | Chance a tick on top of the timer | Noon | Midnight |
  |---|---|---|---|
  | bright, open sky | `light_teleport_chance`, 0.05 | 57 and 59, expected 65 and 69 (with and without light blocks) | 65, expected 57 (light blocks) |
  | dark | `dark_teleport_chance`, 0.01 | 17, expected 22 (roofed) | 28 and 24, expected 22 and 22 (open and roofed) |
  | bright, under a roof | none | 8, expected 6 (light blocks) | 6, expected 6 (light blocks) |

  All eight together: chi-square 7.4. Ours takes sky light by day alone for the high chance and rolls the low
  one everywhere else (chi-square 210): it teleports too rarely on a torch-lit surface at night and too often
  in lit rooms. Only light 15 and light 0 were tried, so the brightness where it changes is not measured.

## What armour and the Protection enchantments reduce

Data: `crates/unastar-data/data/measured/armor_causes.json`. `/damage <player> 40 <cause>` twice for all 36 causes of
the command and seven sets; four diamond pieces take a hit of 40 to 24. Armour goes first, the enchantment
takes its share of what is left.

| Causes | Four diamond pieces | Ours |
|---|---|---|
| `block_explosion`, `campfire`, `contact`, `entity_attack`, `entity_explosion`, `fire`, `fireworks`, `lava`, `lightning`, `mace_smash`, `magma`, `piston`, `projectile`, `ram_attack`, `soul_campfire`, `thorns` | 24 | same |
| `charging`, `none`, `temperature` | 24 | 40 |
| `anvil`, `falling_block`, `stalactite` | 15 | 24, 24, 40 |
| `drowning`, `fall`, `fire_tick`, `fly_into_wall`, `freezing`, `magic`, `override`, `stalagmite`, `wither` | 40 | same |
| `self_destruct`, `sonic_boom`, `starve`, `void` | 40 | same |

- **A helmet first takes a quarter of what falls on the head.** For `anvil`, `falling_block` and `stalactite` a diamond
  helmet alone leaves 29.28 of 40 (30 after the quarter, then its armour value) where it leaves 39.04 of an
  `entity_attack`; the other three pieces without it leave 31.086 of both. Only a diamond helmet was tried.
- **Protection works against every cause but the last row's**, also where armour does nothing: level IV on four pieces
  leaves 36 % (14.4 of 40). Ours applies it to `entity_attack` only.
- **The special ones go up to 80 %.** Level IV on four pieces leaves a fifth: Fire Protection of `fire`, `fire_tick`,
  `lava` and `magma` (not of `campfire` and `soul_campfire`), Blast Protection of `block_explosion` and
  `entity_explosion`, Projectile Protection of `projectile` only. Feather Falling IV on the boots leaves 52 % of `fall`
  and `stalagmite`. Ours has Feather Falling in its own falls only, and none of the others.
- `suffocation` is refused for a player too, as already known for mobs.

A trap for later sweeps, in our plugin and not in BDS: setting a worn slot from an enchanted piece straight to a
plain one of its kind changes nothing, the slot still holds the enchanted one when read back. The job empties the
slots first; its first runs did not, and are not in the table.

## Sounds of armour put on, and /gamemode

Data: `crates/unastar/src/command/exec/testdata/bds-equip-sounds.json`, one `/replaceitem` for each item on the player, a cow
and a zombie, which agree.

- Leather, chain, copper, iron, gold, diamond and netherite sound by their material, the elytra and the shield as
  known. The turtle helmet plays `armor.equip_leather`, a carved pumpkin and a skeleton skull `armor.equip_generic`:
  ours is silent for these three. A totem in the off hand and a sword in the main hand make none.
- On a mob the helmet sounds at its eye height (0.85 of its height), a cow's 0.765 ahead of it, a zombie's right
  above its feet; chest, legs and off hand at half its height, boots at its feet. Ours is the same but for the
  cow's 0.765.
- `/gamemode` to the named mode the player is in sends nothing (7 of 7 for each of four). `/gamemode default` always sends
  `UpdatePlayerGameType`, also when the player is on the default already (7 of 7) or plays the same mode by name
  (2 of 2, in a world whose default is creative); from the default to that mode by name it sends nothing (2 of 2).
  Ours sends it only when the mode played changes.
