# What BDS 1.26.51 answered to the verification backlog

Answers to [verification-backlog.md](verification-backlog.md), session by session, measured black-box on plain BDS 1.26.51,
every session on two fresh worlds. "As ours" compares BDS's answer with our data or, where the code decides, with what the code
says when read; where a test reads the fixture, the section names it. Contraptions, vehicles, villagers' trades and rights are in
[technical-bds-1.26.51.md](technical-bds-1.26.51.md).

## B1. Stack sizes

`/give @s <item> 65` to an empty inventory for each of the 1,660 items BDS gives (`tools/bds-sweep/technical.py run stack_sizes`), and
the slots afterwards. Both runs agree on all. Fixture: `crates/unastar-data/data/measured/stack_sizes.json`, compared with our items by
`every_item_stacks_as_bds_gives_it` (`crates/unastar-data/tests/native_registries.rs`).

| | Items |
|---|---:|
| stack to 64 / 16 / 1 | 1,376 / 51 / 233 |
| as our item table (`crates/unastar-data/output/items.kdl`) | 1,660 |

36 names are those of an old group and give another item (`gives_instead`: `dye` an ink sac, `log` an oak log, `monster_egg` an infested
stone, ...). The size measured for them is that item's. Our table says 64 for the group's own entry where the item handed out stacks to 1
(`boat`, `chest_boat`, `shulker_box`, `banner_pattern`); nobody holds that entry, so it is no difference a player could see.
`/give` of 65 items that do not stack fills all 36 slots with one each; where the other 29 go was not looked at.

## Creative block picks

`tools/bds-sweep/technical.py run picks --repeat 2`, then `backlog_tables.py picks`: a creative player with an empty inventory picks every block whose own name
`/give` refuses (376 of them, two of which `/give` spells otherwise), the 15 behind the hidden items `item.<block>`, and five it knows, two blocks away, without the block's data and with it. Fixture:
`crates/unastar-data/data/measured/block_picks.json`. Both runs agree on all.

| Blocks | |
|---|---|
| give an item | 383 |
| give nothing | 8: air, water, fire, soul fire, lava, both portals, the end gateway |
| cannot be there | 5: a bubble column alone, moving blocks and chalkboards are air a tick later, flowing water and lava are still ones |

- **Of the blocks `/setblock` can place, one gives an item `/give` refuses**, all others an ordinary one: a wall sign gives its sign, a double slab its slab, a lit furnace the furnace, a crop its
  seeds, and so on. The one is `daylight_detector_inverted`, which gives itself.
- 212 of the refused blocks are unknown to `/setblock` as well (elements, hard glass, coloured torches, concrete and wool double slabs, the chemistry
  tables): only the script API places them. **Picked, 177 of them give themselves**, items `/give` refuses, the camera an
  `item.camera`, and the concrete and wool double slabs their slabs. In the table they carry `by: script`. A script can hand out any item anyway, so `parity ungiven` does not count them:
  412 of the 415 refused items are out of every player's reach. The other three are the inverted daylight detector, the NPC spawn egg (picked from an NPC) and the written book.
- With data, a block with a block actor gives its item with the lore line `(+DATA)`; for one that has none the data makes no difference.
- `minecraft:unknown` is sent to clients under the network hash `0xfffffffe`, which is not the hash of its name (147887818 in our table).

Ours (`inventory/pick.rs`) hands out only items of the creative inventory, so wall signs other than through their standing sign, double slabs, crops and lit
blocks give nothing, and a pick with data of a block with a block actor gives nothing either.

## The creative inventory

`backlog_tables.py creative` cuts it out of the logins of the pick runs: 1,980 items in 124 groups, the same both times (`creative_inventory.json`).
None of the items `/give` refuses is among them. Ours, from PMMP's data, lacks 137 of the 1,980 (everything of poplar, cinnabar and sulfur, the wool and
concrete stairs and slabs, ...) and offers 241 others.

## B2. Block items clicked on stone

`run placing --repeat 2`: 1,111 items a survival player can hold, clicked 17 ways. The two worlds agree on all but 79 of 18,887 clicks; those items were
clicked three times more, and three of the five runs always agree. Fixture: `block_clicks.json`; test:
`every_block_item_clicked_on_stone_places_what_bds_places` (`crates/unastar/src/server/game/placement_item_tests/clicked.rs`).

1,063 items come out as our code says, 48 do not: they stand in [differences-found.md](differences-found.md) and in the test's `DIFFERS`. A live coral
block out of water dies after a random time; the table has them alive.

## B2. Block items and what is around them

`SITUATIONS=... run situations --repeat 2`, `backlog_tables.py block-surroundings`: 8,841 clicks of a survival player, each in blocks of its own. Eleven that
the two worlds answered otherwise were clicked three times more. Fixture: `block_surroundings.json`; test: `block_items_answer_what_is_around_them_like_bds`
(`crates/unastar/src/server/game/placement_item_tests/surroundings.rs`).

| Part | Clicks | |
|---|---:|---|
| `holders` | 4,614 | 89 plants and small things on top of 51 blocks, 15 of them in water too |
| `hangers` | 2,400 | 30 things under and beside 40 blocks |
| `dark` | 384 | eight plants on six soils in light 0 to 15 |
| `facing` | 675 | five blocks that face up and down, near and far, at three pitches |
| `scenes` | 768 | rails, slabs, stacks, what gives way, water, pairs, spikes, torches, pots, blocks with a screen, sneaking and not |

- **Which way it faces:** pistons, dispensers, droppers, barrels, observers and jigsaws never look at the pitch. Only when the middle of the block is less than two blocks from the
  player along x and along z can it face up or down: when it stands higher than the eyes, or its bottom more than two blocks lower. Else the yaw decides. The distance was asked in whole blocks.
- **A mushroom** off its own soils is placed below a light of 13 and not from 13 on. Crops, saplings and flowers are placed in any light.
- **A small dripleaf** goes on clay and moss, and in water on dirt and its like.
- **A lone rail** lies north to south for any yaw.
- The scripted client gets no answer to a click on scaffolding, not even with scaffolding, which players build with. Those clicks are left out.
- **Slips of an older sweep:** `surfaces.json` had grass blocks, light gray wool and others hold no wall torch, coral fan or spore blossom. Clicked, they hold them. `backlog_tables.py holders`
  puts them right in the table and in `support_holders.json`.

## W2. Overworld chunks

`tools/bds-sweep/overworld.py`, two worlds a seed, with the places of #227. At seed 12345 the 3 x 3 chunks around one place of each of the 56 biomes
(`crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_biomes_{1,2}.json`), at seeds 12345 and 1 every block of a dappled forest and of sulfur caves.

- Both kinds of place hold what was predicted: the dappled forests are biome 195 throughout, under both other places lies biome 194.
- **BDS does not build a world twice alike.** Two runs of a seed agree on the terrain, but glow lichen differs almost everywhere, and in places sculk, moss, cave vines, dripstone, coral
  colours, coal, cinnabar and sulfur. `two_runs_differ` in each fixture counts them by place. A test can ask of those kinds only how many there are.
- `/locate biome` does not know `deep_warm_ocean`.
- **Camps and trail ruins:** `/locate structure` from beside the predicted starts, the same in both worlds of a seed. All 32 places it names hold the structure, whose blocks and
  block entities are in `bds_1_26_51_seed_{12345,1}_camps.json` (5 x 5 chunks, 9 x 9 for the ruins, some 40 blocks high), with the answers under `locate`. Only two of the 32 are
  within 40 blocks of the first predicted start, so the grid of `overworld_sites.py` is not BDS's for them.

## B3. Break every block

`run breaking --repeat 2`, `backlog_tables.py breaks`: 1,249 blocks by hand and with the diamond tool of their kind, soft ones also with shears and a sword, 2,526 breaks.
What took over 600 ticks was dug under Haste V. Blocks `/setblock` does not know, redstone ore, coral blocks and one sample that lagged were played three times more. Fixture:
`block_breaks.json`; test: `every_block_breaks_as_fast_and_wears_as_much_as_on_bds` (`crates/unastar/src/server/game/mining/measured_tests.rs`).

- 2,472 breaks take our ticks, give or take one, and wear the tool as ours. The other 54: shears on wool stairs and slabs, a sword on pumpkins with a face, chorus and bamboo.
- Haste V follows the formula measured for Haste I to III: obsidian by hand takes 703 ticks, ours too.
- Eleven blocks no survival player breaks: bedrock, barrier, the command and structure blocks, jigsaw, allow, deny, border block and the end portal frame.

`run drops_many --repeat 2`, `backlog_tables.py drops-many`: 193 pairs of block and tool, 20,000 times each through `/loot insert ... mine`. Fixture: `block_drops_many.json`, which
`crates/unastar-data/tools/block_drop_tables.py` weighs with the drop sweep. No law is left that another fits as well:

| Drop | Law |
|---|---|
| **carrots, potatoes** | 1 + binomial(3 + Fortune, 8/15) + uniform 0..Fortune. Ours had 3 + 2 x Fortune tries: the same mean, too little spread |
| **twisting, weeping vines** | 33, 55, 77 and 100 %, not 3, 5, 7 and 9 of 9 |
| sticks of leaves | 1 in 50, 40, 30 and 10, all fourteen kinds, 280,000 samples each |
| apples | 1 in 200, 180, 160 and 120 |
| flint, gold nuggets of gilded blackstone | 1 in 10, 1 in 7, 1 in 4, always |
| poisonous potato | 1 in 50 ripe ones |
| **decorated pot** | bricks for an axe, a shovel, a hoe and a sword as for a pickaxe; by hand and with shears the pot |

## B5. The garden

**Random ticks.** `GARDEN=noon|midnight TICKS=4000 technical.py run garden --label garden_noon|garden_midnight --repeat 2`, `backlog_tables.py growth`: 31 plants, a chunk of each, every plot read
every tick and planted again as it grows. Fixture: `plants/growth.json`. How often a chunk's blocks tick hangs on its highest sub-chunk, and a neighbour's tree raises that by a
quarter, so 64 lit redstone ores under each chunk tell its own rate.

| Plant | Chance a random tick, noon | Midnight |
|---|---|---|
| wheat, carrots, potatoes, beetroot, stems, torchflower, pitcher | 0.32 to 0.34 (wet farmland, rows of their own kind) | never |
| oak, spruce, birch, jungle, acacia, cherry sapling, each of its two steps | 1 in 7 | never |
| mangrove propagule | 0.040 (19 trees) | 0.036 (17) |
| nether wart | 1 in 10 | the same |
| **sweet berries** | 1 in 5 | **the same** |
| cocoa | 1 in 5 | the same |
| **kelp, twisting vines, weeping vines** | **0.21 to 0.22** | the same |
| cave vines | 1 in 10 | the same |
| bamboo shoot | 1 in 3 | never |
| cactus, sugar cane | an age every tick while they can grow | the same |
| budding amethyst, one given side | 1 in 30: 1 in 5 on a random side | the same |
| covered nylium, lit redstone ore | at the first tick | the same |

The light is noon's or midnight's open sky; where between them it starts is measured for wheat alone.

**Bone meal.** `TRIES=120 technical.py run bonemeal --repeat 2`, `backlog_tables.py bone-meal`: 76 plants and soils, 240 clicks of survival players each. Fixture: `plants/bone_meal.json`.

- As ours: a sapling's step 0.45, azaleas 0.45, mushrooms and fungi 0.4 (a fungus on the other nylium uses the meal up for nothing), nether vines with odds that fall by 0.83 a block, small
  dripleaves of 2 to 5 blocks, and nothing for nether wart, cactus, leaf litter, bare netherrack and single dark and pale oak saplings.
- Otherwise: `differences-found.md`, from *random ticks of kelp* on. The oddest is short grass: it grows at every click and the meal is mostly kept, in both worlds.
- The corals around the sea pickles died because the pool did not cover them; that is the scene's doing.

**Poplars.** `technical.py run grown_trees --repeat 2`, `backlog_tables.py poplars`: 96 trees from bone-mealed saplings. Fixture: `plants/poplars.json`. A sapling grows into what the pack's
`select_poplar_tree_feature` picks: red 36, yellow 32, orange 28, one kind of leaves a tree; trunks of 7 to 10 blocks (27, 23, 28, 18); leaves from 5 below the trunk's top to its top or
one above, 4 to 7 blocks out, 131 to 566 of them; 1 to 16 logs beside the trunk; one to three shelf mushrooms on 60 of the 96; no vines.

Tests: `crates/unastar/src/server/game/growth/tests/measured.rs`, with the rows known to differ in `GROWTH_DIFFERS` and `BONE_MEAL_DIFFERS`.

## B14. Border blocks as walls

`technical.py run border_walls|border_rights|border_pushed --repeat 2`, `backlog_tables.py borders`; `StartGame` says `education_features_enabled: false`. Fixture: `borders.json`. A row of
border blocks across a corridor, the same with a cobblestone wall and with nothing; both worlds say the same everywhere.

- **A wall without an end that was found:** at its height, 3 and 100 blocks above it and 5 and 60 below, a player and (3 above, 5 below) a cow and an item stop at the edge of the whole block, `6.0` less half
  their width. A block that stands alone is as wide: a player whose side is 0.05 clear of it passes, one 0.05 over it does not.
- **Who passes above and below:** an operator in creative mode, and nobody else of survival operator, creative, adventure and survival member. At the block's own height it stops that operator too.
  A spectator passes everywhere.
- **What passes** (3 above): arrow, snowball, splash potion, wind charge, and the vex and the ender dragon. **What does not:** cow, villager, iron golem, wither, armor stand, boat, minecart,
  lit TNT, item, experience orb. Not seen: ender pearl, trident, fireball, fishing hook (scripts may not make them), zombie and bat (gone at once, no player was near).
- **Who is pushed** by a piston, a sticky piston's slime or the lid of a shulker box, from beside the row, at its height and 3 above, ten times each: a survival player and a cow are held every time, a
  creative operator at the block's height alone. Without the row all of them pass its edge. The player stops at 5.7 and is put back to 5.65; the cow is in the wall for one tick
  (to 5.95 by the piston, 6.45 by the slime) and at its edge in the next. Calves among the cows stop at theirs, 5.78.
- A cow that follows wheat walks up to the wall above and below, and stops a little sooner (5.29) at the block's own height.

## Liquids of new terrain

`PLACES='1000,1000;-1500,700;2200,-900;-800,-2400;3100,2100;-2600,-1300;400,-3300;5200,300' technical.py run settling --repeat 2`, `backlog_tables.py settling`: seed 12345, eight places
nobody has seen, y -60 to 50, every liquid block read every tick for the first 200 ticks its chunk is there. Fixture: `liquids_settling.json`.

- **Nearly everything lies still:** 110 of 128 chunks change nothing. In the other 18 some 470 cells do, 438 of them the same in both worlds; the rest hang on the order of the chunks.
- **A source with air beside or under it does not flow by itself.** There are 11 among some 145,000 liquid blocks (chunk edges not looked at), and all 11 stay as they are.
- **What moves is what the generator left running:** water and lava that go on at the first tick the chunk ticks, then water every 5 ticks and lava every 30. That first tick is
  the one the last of the eight neighbours comes in, or up to 5 later (11 of the 12 starts where all eight were watched; the twelfth chunk is flooded from the one beside it after some 60).
  Where water reaches the lava of an aquifer the lava goes; what stands there then was not kept.
- **Bubble columns** are not there at first: plain water stands over the magma, and the column rises a block a tick from the first tick on.

## Note blocks

`technical.py run note_blocks --repeat 2`, `backlog_tables.py note-blocks`: a note block on every block of the palette, struck by a block of redstone, and by hand on one block of each
instrument and under heads. Both worlds say the same. Fixture: `note_blocks.json`; tests: `note_blocks_know_every_block` and `note_blocks_play_what_bds_plays`
(`crates/unastar-data/src/utility_blocks.rs`), `a_note_block_under_a_mob_head_plays_the_mob` (`crates/unastar/src/server/game/utility/tests.rs`).

- **The numbers:** 0 harp, 1 bass drum, 2 snare, 3 hat, 4 bass, **5 flute (clay), 6 bell (gold), 7 guitar (wool), 8 chime (packed ice)**, 9 xylophone, 10 iron xylophone, 11 cow bell,
  12 didgeridoo, 13 bit, 14 banjo, 15 pling, 16 to 19 the trumpets of plain, exposed, weathered and oxidized copper, waxed or not. Ours had 5 and 6, and 7 and 8, the other way.
- The client gets a `BlockEvent` (instrument, note) and the level sound `note` (instrument x 256 + note), no pitch and no particle, the same by hand and by power.
- **Odd ones:** slabs and stairs of concrete play the bass; infested stone, honeycomb and resin blocks the flute; a heavy core the snare; copper bulbs, grates, doors and trapdoors
  no trumpet.
- **Under a mob head:** 20 zombie, 21 skeleton, 22 creeper, 23 dragon, 24 wither skeleton, 25 piglin, whatever is below. The event still carries the note, the sound's low byte is always 9.
  A player's head, stone, glass, a torch and water on top: silence.
- A note block set on a block of redstone or a redstone torch is powered from the start and makes no sound then; struck by hand it plays the harp
  (`HAND=redstone_block,redstone_torch ... --label note_blocks_hand`).
- **Not measured** (no note block stands on them): bubble columns, chalkboards, flowing water and lava, moving blocks, powered repeaters, unlit redstone torches.

## Structures that spawn mobs

`TIME=midnight|noon [KEEP=1] technical.py run structure_spawns --label structures_midnight...`, `backlog_tables.py structure-spawns`: seed 12345, ten minutes a run, each twice; a still player some 30 blocks
from the middle of each structure and one out of its reach. Fixture: `structure_spawns.json`.

- **Swamp hut:** witches, one at a time, in the middle column of its box (1107, -3868), on the floor at 66, in light 0 or 1: 39 and 46 in ten minutes at midnight, none at noon. The other witches near it
  come everywhere else too. **The cat comes once:** taken away after a minute, none came again in any of the nine runs.
- **Ocean monument:** guardians, day and night, 843 to 922 in ten minutes when each is taken away, never outside. **All 3,515 came in the middle column of the monument's piece in their chunk**: 11 chunks, 11 columns,
  at the edge the middle of the narrower piece there, at seven heights on its floors and roofs. Most come in twos and threes, then fours and ones. An elder guardian never came; three are there from the start and stay.
- **Pillager outpost:** pillagers, day and night, one or two at a time, always at (552, 120) on the floor at 159, the top of the tower: the middle column of that chunk's piece. 55 to 81 in ten minutes.
- **Left alone** at most 17 to 29 guardians, 11 to 14 pillagers and 2 to 5 witches were there at once. They despawn: guardians from some 270 ticks on, most between 600 and 800.

## T2. What stays loaded without ticking

Reported by the Helix project's public issues for another version, measured here on 1.26.51. Fixture: `loaded_chunks.json`.

**How it is seen.** Neither commands nor scripts reach a chunk that does not tick, an actor in it shows only once it has ticked, and the files hold only chunks that changed. So a scout comes to the place
(`arrivals`): in natural terrain a chunk that is loaded ticks within one tick, one that has to be made takes 10 and more. The home of the other players, where chunks are loaded that do not tick,
is the control. For places that have ticked, an armor stand tells when they go (`kept_time`).

| Place, its player 5,000 blocks away | Loaded |
|---|---|
| the own spawn point (`/spawnpoint`), its player was never there | **3 x 5 chunks**: 1 to the east and west, 2 to the north and south |
| the own spawn point, land around it that was loaded once | **stays within 15 x 15 chunks around it, but for the four corner chunks** (7 to a side; 221 chunks), with a view distance of 6 and of 12 alike (`kept_box`) |
| the own spawn point by a respawn anchor in the Nether | stays |
| the own spawn point by a bed | stays, watched for ten seconds |
| the world's spawn, for a player without a spawn point | stays while that player is online |
| the world's spawn, set by command, nobody's spawn point | no |
| a place left behind, with nothing, a chest, a hopper, a clock, a mob, an item | gone after 3 ticks |
| a map taken along; a map in a frame | gone after 3 ticks |

- **None of it ticks**: a hopper at the world's spawn moved nothing while its player was away. With nobody online nothing is loaded, five minutes after the last one left and from the first tick after a
  restart: BDS has no spawn chunks as Java had.
- What is kept goes when its player leaves the game, and in the tick after the point is moved. It stays while the player is in the Nether and after `/clearspawnpoint`. A point set from the Nether has its 3 x 5 too
  (`point_moves`). A zombie on kept land is there after more than two minutes.
- A player who carries a map or hung one in a frame and walks around it keeps nothing: no 17 x 17 chunks appear. In three early runs places of players who had just hung or been given a map stayed 25 seconds and more, those of players without one too; four later runs
  made for it, two of them with the same timing, show nothing of it. What held them is not known.
- Scripts are no use for what is in a bundle: BDS stops when a script reads it from a player's slot.
- Redstone in such chunks runs on and commands do not reach them: `technical-bds-1.26.51.md`, L2.

## T2. Contraptions

Fixture: `contraptions.json`.

- **Within a tick the newest moves first**, arrows and lit TNT alike, whatever their chunks, beside a player as in a ticking area. What is made next takes the place in that order of the last that went, so
  after eight went the next eight move oldest first. After a restart the order goes chunk by chunk, in each the newest first.
- **An actor that a piston takes out of a chunk that does not tick** hangs where it is put. It goes on 1 to 3 ticks after any actor is made, here or in the Nether, after a teleport, and when its old chunk ticks.
- **Hopper:** it takes an item up to 9/16 of a block from its middle, within a tick, not one at 10/16. In the first column of a chunk it leaves the item whose middle is over the line in the chunk before;
  in the last column it takes the one over the line in the chunk after. Measured along x.
- **What a dispenser or dropper drops into stairs** leaves them by the low side, upright and upside down.
- **TNT in a block** stays there; its first tick there lifts it to the next whole block, no more.
- **A full composter over a full hopper** stays full; over one with room it is empty a tick later. Nothing is lost.
- **A trident that stands in a block a piston pushes** always goes along (`leads_trident`, 56 throws, `a` its place along the push, 0 to 1 on the block). East and south: 1 block if `a` is under 0.5, else half a block,
  in the 4th tick after the power. West and north: half a block in the 4th tick and half in the 5th if `a` is under 0.5, else 1 and then half, so 1.5 blocks. It does not stick anew. Glass in place of the block holds
  it too; when air comes there it falls in the 3rd tick, unless its box (0.125 to each side) still touches the block behind: then it hangs. One of the 56 was gone in the tick of the push; why was not looked at.
- **Not measured: hanging blocks.** Three ways to hang one failed: `/structure load` tells the blocks and they fall; a feature of a pack is refused by `/place`; `gravel_ore_feature` put no gravel into a floating
  slab of deepslate, four places a slab in 24 slabs.

## T2. Stasis chambers

`technical.py run pearl_alone` (`SPAWN=1 --label pearl_spawn`), `pearls`, `pearl_pull`; `backlog_tables.py stasis`. Fixture: `stasis.json`; test: `a_chamber_left_alone_pulls_whom_it_pulls_on_bds`
(`crates/unastar/src/dimension/travel/tests/across.rs`). A pearl bobs in a column of bubbles, a trapdoor over it shuts, and its thrower is somewhere else.

- **As long as its chunk stays loaded the pearl pulls** from 30, 700, 2,000 and 5,000 blocks alike, for 5 health: onto the trapdoor if it falls on it, into the water under it if it hits it from below.
- **Left alone it is unloaded with its chunk**: after 200 ticks, the shortest tried, it is out of memory (the console does not list it). It comes back with the next visitor, goes on from where it was, lands, and **pulls nobody**, as after a restart.
  The thrower at home, in the Nether and back, respawned or joined again: none is pulled.
- **On the land of a spawn point it goes on alone**: the thrower's own point at the chamber or 7 chunks away, or another player's; 9 chunks away it does not. The Nether and back does no harm. When the player whose
  point it is leaves the game the land goes, and the pearl with it: back again, they are not pulled.
- So the session of `dimensions-bds-1.26.51.md`, whose chamber stood at the world's spawn, saw kept land.
- A pearl thrown straight down still drifts 0.026 a tick and ends at the wall of a narrow shaft after some 20 ticks; the script took that drift away here, which changes nothing else (`pearl_pull`).
