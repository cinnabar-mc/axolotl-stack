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

## M2. Every mob: what it is made of, how it falls, what it leaves

Fixture: `crates/unastar-data/data/measured/mobs/census.json` (`technical.py run census falling spoils`, two sessions each, then
`backlog_tables.py mobs`). Test: `crates/unastar/src/entity/mob/tests/measured_census.rs`; it reads the whole table and was not compiled yet.

- **107 kinds**, each summoned plain, as a young one and with a name: every component a script can read (health, speeds, families, what it can walk on, boxes' heads),
  kept where both sessions agree.
- **Falling**: 66 kinds fall alike (0.0784 more each tick, times 0.98). Others: fish hop up half a block as they begin, tadpoles 0.8; guardians rise first
  as well; the blaze and the chicken sink slowly; squid fall faster; minecarts by 0.04 a tick and arrows by 0.05 without that drag.
- **What a fall costs** (from 4, 8, 23 and 24 blocks, the damage BDS reports):

| Health | Mobs |
|---|---|
| 1, 5, 19, 21 | 45 kinds, the usual rule; the zombie, panda and polar bear too, but for one landing each |
| 0 | allay, armor stand, bat, bee, blaze, breeze, cat, chicken, copper golem, ghast, happy ghast, iron golem, magma cube, ocelot, parrot, phantom, shulker, snow golem, vex, wither; the enderman teleports away |
| 0, 1, 8, 9 | horse, donkey, mule, skeleton and zombie horse, llama, trader llama: 3 less than usual, then half |
| 0, 1, 15, 17 | camel, camel husk: 4 less |
| 0, 0, 14, 16 | frog: 5 less |
| 0, 0, 9, 11 | goat: 10 less |
| 3, 7, 21, 23 | cod, salmon, tropical fish, pufferfish: they hop before they fall; the tadpole 3, 6, 21, 21, the guardians 2, 6, 21, 23 |

- **What they leave**: 24 kills by the player's blow, 4 by a fall and 4 by `/kill` for 112 kinds: items with how many kills gave them, and the experience of each kill.
  Orbs of one kill can be paid with the next, so single numbers of experience are not exact, their range is.

Ours: the camels, the frog and the goat are spared by the `damage_modifier` of their `minecraft:damage_sensor` (-4, -5 and -10), the seven horses and llamas by a rule of
their class (`mob/native.rs`). The fox falls like the others; its five safe blocks of the Minecraft Wiki are not BDS's.

## M3. Pushing

`technical.py run pushing bumping resting crowds plates --repeat 2` (two fresh worlds each), then `backlog_tables.py pushed`. No client. What lives is held where it
stands until the push, else a fish or a flyer is gone before it. A probe pack repeats the definitions of 12 thrown things with nothing changed but `is_summonable`, so that a script can make them.
Fixture: `crates/unastar-data/data/measured/mobs/pushed.json`, read by `crates/unastar/src/entity/mob/tests/measured_pushes.rs`.

- **Pistons.** 103 kinds follow one rule: in each half of the push the actor's near side comes to the head's front. Thrown things too, none breaks. A vex is not moved by a head. Bats and NPCs slip out sideways where the head only brushes them, shulkers jump a whole block, cushions break.
- **Slime** gives whatever it lands in a speed of 1 along the push, a vex too: that is a whole block in the same tick, then what friction leaves (mobs 0.55, items 0.59, thrown things all of it, boats 0.36, carts 0.2).
  An end crystal is only moved. Ours did not fling; mended.
- **Mobs** push each other as we had it. New: a bat neither pushes nor is pushed, an end crystal pushes and never moves. Mended.
- **Seats.** An empty minecart takes in every mob it touches, squids, guardians and armor stands too, but not cod, salmon, tropical fish, pufferfish, dolphins, bats, creakings, wardens, withers, sulfur cubes and wandering traders. A boat takes the trader,
  and leaves all of those, armor stands, squids, tadpoles, guardians and nautiluses, and what is wider than its definition allows. Mended.
- **What rests on what.** Boats and carts lie on boats (0.455) and carts (0.7), not on a cart with a command block, a shulker or a mob. Mobs lie on boats and shulkers. Items and TNT fall through all of them.
- **Crowds.** 50 cows, chickens, villagers or zombies in one block for a minute: nobody is hurt.
- **Plates.** All 17: stone and blackstone feel what lives and armor stands; wooden and weighted ones everything but experience orbs, which only string feels. End crystals and cushions do not press stone. Mended.

## M1. Every mob in water, blocks, snow, fire and on ladders

`technical.py run breath climbs --repeat 2`, and `surroundings` in eight parts (`PART=0/8` to `7/8 --label surroundings_N`) and at noon (`TIME=noon PLACE=under+the+open+sky --label surroundings_noon`), each twice; then `backlog_tables.py breath`,
`climbs` and `surroundings`. No client. Fixtures: `crates/unastar-data/data/measured/mobs/breath.json`, `climbs.json`, `surroundings.json` (every mob a minute in 39 surroundings), read by `measured_breath.rs`, `measured_climbs.rs` and
`measured_surroundings.rs` in `crates/unastar/src/entity/mob/tests`.

- **Where a mob breathes.** For `breath` the mobs get a copy of their definition with no air to lose, so that they are hurt in the tick they cannot breathe while they sink. Animals, villagers and the horses' undead breathe at 0.85 of their height, everybody else at 0.9, but
  armadillos 0.84, withers 0.77, breezes 0.76, pufferfish 0.5, ghasts and nautiluses 0.2 and endermites at their feet. Ours had 0.85 for all; mended. Water counts to the top of its block.
- **Suffocation.** In stone, packed ice, soul sand, mud, slime, barriers, spawners, observers, TNT, glowstone: 2 damage every 10 ticks from the first tick on, **also for the mobs that breathe water**, though `/damage ... suffocation` fails on those. Not in ice, glass, leaves,
  farmland, dirt paths, honey, chests, pistons, slabs. Ours took 1, spared who breathes water, and choked in honey; mended.
- **Air.** It lasts 300 ticks (a tadpole's 160, a bee's none), then 2 damage every 10. Kelp, sea grass and waterlogged blocks are water. A fish on land takes it as `suffocation`, not `drowning`; mended.
- **Fire.** Fire and campfires hurt for 1, the soul kinds for 2, lava for 4 (1 as fire, then the 3 it has more as lava), magma for 1, every 10 ticks. A campfire's cause is `fire`, so blazes, magma cubes, striders, wither skeletons, zoglins, zombified piglins, wardens, shulkers and vexes take
  nothing; ours hurt them. Mended.
- **Powder snow.** 1 damage from tick 160 on every 40; 5 for blazes, striders and magma cubes; none for polar bears, snow golems, creakings, strays, skeletons and vexes. Endermites, silverfish, foxes and rabbits stand on its full height; all others sink 0.1176 a tick.
- **Noon.** Bogged, drowned, phantoms, skeletons, strays, zombies, zombie villagers, zombie horses and zombie nautiluses burn at once.
- **Ladders and vines** carry who has `can_climb` 0.2 a tick against the wall behind them, and hold a fall to 0.2 a tick; the others fall past them.
- **When** (`smother.json`, 180 scenes): the first hurt inside a block comes in the seventh tick there and the next every 10, whatever the mob's age, the world's clock or another hit; out of the block for two ticks, it counts anew. Drowning comes when 300 ticks of air are gone. Mended (ours came at once).

## M6. Every mob alone, beside a player and beside another

`technical.py run strolls | looks | meeting | pairs --repeat 2` (`looks` twice), then `backlog_tables.py strolls`, `looks`, `meeting`, `pairs`. Fixtures under `crates/unastar-data/data/measured/mobs/`, each read by the test of its name
(`measured_strolls.rs`, ...) in `crates/unastar/src/entity/mob/tests`. Rates and distances are compared as distributions. The machine was building meanwhile, which may slow what is drawn by the tick
([measure on a quiet machine](../solutions/tooling/measure-random-goals-on-a-quiet-machine-and-interleave-the-cases.md)); BDS kept its 20 ticks a second.

- **Strolls** (16 pens of each of 63 mobs, 1,200 ticks): 4 to 8 walks a minute for most. On the level the step of 54 mobs is 2.16 × (movement × the goal's speed)² a tick, as ours; the other nine swim, hop or draw their speed.
- **Jumps** onto a block are 0.42, then 0.333, 1.252 in all, for every walker.
- **Looks** (eight clients, four mobs of each kind a run; heads are only in a client's packets): who has `look_at_player` points at a creative player four blocks off a quarter to three quarters of the time, who has not never does. A spectator is not looked at. `random_look_around`
  turns a resting head 5 to 13 times in 30 seconds.
- **A player six blocks off** (`meetings.json`): who attacks one that stands there, who only one that hit it, with what, for how much and how often; a melee repeats every 20 ticks but for hoglins (40), ravagers (31), magma cubes and slimes (17 to 33), and wolves (31). Who holds what it likes has it at 1.8 to 2.4 blocks
  within 60 to 240 ticks. Happy ghasts, both nautiluses (on land) and tadpoles did not come.
- **Two mobs in a pen** (`pairs.json`, 1,560 pairs, 300 ticks): 65 came to blows in both runs. A zoglin strikes all but creepers; golems strike skeletons, zombies, piglins and wither skeletons; most others only whom their definition names.

## M7. Swimmers

`technical.py run pool | swim_acts --repeat 2`, then `backlog_tables.py swimmers`, `swim-acts`; read by `measured_swims.rs`. Pools of 16 by 16 blocks, 8 deep, with a shore; nobody near.

- **Speeds**: fish go 0.049 to 0.071 a tick, squids drift at 0.015 and flee at 0.088, a nautilus charges at 1.2 a tick for three.
- **Pufferfish** puff at 2 and 44 ticks after somebody comes within 2.8 blocks (3.2 is too far) and go back 63 and 104 ticks after it left; not for a cod.
- **Axolotls** play dead always below 8 health; above it one time in three, if the damage is more than a whole number drawn from 0 to 2. 200 ticks, with Regeneration I. Mended.
- **Drying out** hurts every 10 ticks from the end of the timer. A wet slab is as good as water.
- **Guardians** do not fire at 3.5 blocks or nearer; elders do. 5 and no magic damage on Normal at a squid.
- **Frogs** eat a small slime or magma cube 55 to 78 ticks after it comes; drowned, zombies and husks break a turtle egg 137 ticks after they began.
- **Not asked**: players beside swimmers, beams at players by difficulty, dolphins with boats and treasure, turtles' homes, breaching.

## M9. Wild animals

`technical.py run wilds | wilds_night | cats --repeat 2`, then `backlog_tables.py wilds` (`mobs/wilds.json`); read by `measured_wilds.rs` and `mob/ai/jump_to_block.rs`. Pens of 14 by 14 side by side, no player; goats rested a second between
rams and jumps instead of up to five minutes.

- **Goats jump** at 70 degrees (three times in four) or 80, keep their speed sideways, lose 0.08 a tick of the one upwards, and are lifted 0.26 more in the first tick; up to 11 blocks high. Mended (we had four angles and the drag of a walk).
- **Goats ram** at 1.05 to 1.08 a tick for 2; whoever stands in the way is hit in the target's place. Mended. A horn falls at stone, an oak log, packed ice and the coal, iron, copper and emerald ores (3 or 4 in 9 or 10 rams, two horns a goat), at planks, dirt and cobblestone never, as ours.
- **Rabbits** hop 0.25 up for 7 ticks or, fleeing, 0.15 for 4, two ticks apart. They bite a carrot of any stage but the first, a stage every 41 ticks, six at most, and leave the first stage. Mended (we ate ripe ones only, and the last bite took the crop).
- **Foxes** sleep by day under a roof or half a roof, never in the open; a cow beside them wakes them within 20 ticks. At night they pick ripe berries (stage 3) and no others in four tries each, and hit a chicken for 2.
- **Pandas** hop in ticks 1, 16 and 24 of a roll. Mended. They fetch bamboo and cake, one every 100 to 400 ticks, not wheat.
- **Sniffers** have dug up one seed 170 to 500 ticks after they caught the scent, torchflower seeds and pitcher pods alike.
- **Armadillos** roll up from a zombie or a skeleton 7.6 blocks off or 2.4 up, not 8.5 or 3.2; not from spiders, wolves or cows. When it leaves they relax after 4 ticks, open after 56 and are open after 85.
- **Cats** that were tamed by an event and have no owner sat on nothing in 60 pens of 6,000 ticks. **Not asked**: pets with an owner, whom a player hits, milks, feeds or opens a chest under; armadillos and players; pandas sitting and sneezing (a script cannot see it).

## K1. Packs and `server.properties`

`player_script.py scripts/packs-*.txt`, then `pack_tables.py` (`packs.json`); read by `registry/addons/tests/measured.rs`, `privilege_tests/house.rs` and `config/properties/tests.rs`.

- **Two packs with one document**: the first of the world's list counts, whole; the log names the other. A pack for game 1.99.0 is left out with an error and the world starts. A listed version that is not there is left out too, and nobody is offered another.
- **Items** are numbered in the order of their files and stand before BDS's own data-driven ones, which move up; blocks (from 10,000) and entities in the order of their names; spawn eggs last. Commands take only whole names.
- **Entities**: `bid` is the class, or a bare `minecraft:` without one; nine attributes with or without.
- **Blocks**: the first value of each state is the default, also of traits (south, down, bottom). The format version of a document counts: before 1.26.0 `geometry.full_block` is told as `full_block_v1`, before 1.21.110 a material has one bit less, before 1.21.90 the shape does not count for whether it is solid. `minecraft:cardinal_direction` is where the player looks, turned by the offset. Stone takes the place of a `minecraft:replaceable` block. No
  block of a pack is powered, `redstone_conductor: true` or not, a full cube or not: a torch below it, a lever on it, a repeater or dust against it light no lamp beside it, as they do with stone. Mended.
- **Item components**: `block_placer` with `use_on` places on those blocks alone; `throwable` with `launch_power_scale` 1 and a snowball flies at 1.5.
- **Cameras**: presets are read from `cameras/presets` and told after the vanilla ones, also with aim assist. Splines are lists in `cameras/splines`: `minecraft:camera_custom_splines: {splines: [{name, total_time, spline_type, control_points: [{position}], progress_key_frames,
  rotation_key_frames}]}`; all but `spline_type` are needed. `camera/splines` is passed over without a word. `/camera play_spline` sends the name alone, for a spline nobody has too, but not for a name without a namespace. Mended.
- **Resource packs**: chunks of 102,400 bytes. `ResourcePacksInfo` gives a folder's files' bytes, `ResourcePackDataInfo` those of the archive: they differ, and a client has to take that.
- **Seeds**: text has Java's hash; numbers up to 64 bits are kept.
- **`allow-cheats=false`**: `commands.generic.disabled`, also for a member who may not use the command anyway. The console may everything.
- **`chat-restriction`**: `Dropped` and `Disabled` alike: nobody's chat arrives, an operator's neither, and nobody is told; `/me`, `/tell`, `/say` answer `permissions.chatmute`.
- **`allow-player-joining=false`**: `Disconnect` with reason 118 and no text.
- **`force-gamemode`**: true or false, who was put into creative by `/gamemode` comes back in creative. **`player-idle-timeout=1`**: in three minutes nobody of seven was kicked, operators or members, not even who sent nothing but standing still. Both may need
  something the scripted client lacks (it is not signed in), so ours was left as it is.

## M2, second part. Saved records, what spawns draw, how often a viewer hears of a mob

`technical.py run records cadence --repeat 2` and `MANY=drawn TIMES=250 ... run records --label records_many --repeat 2`, then `census_tables.py cadence | records | drawn`.
Tests: `crates/unastar/src/entity/mob/tests/measured_records.rs`.

- **Cadence** (`mobs/cadence.json`): 107 kinds at 20 to 80 blocks, summonable or not. Each follows `floor(min(d, D) / D x M)` with the numbers of its own definition, without exception.
- **Records** (`mobs/records.json`): 242 actors, tag by tag with NBT types. The groups in `definitions` explain every attribute but these: the warden's follow range is saved as 2048, the greatest
  there is; a mob without `minecraft:movement` has 0.7; of a range of attack damage the least is saved.
- **Names we had guessed** are right for homes (`HomePos`, a list of floats, and `HomeDimensionId`), chests (`ChestItems`, `InventoryVersion`), genes, tempers and NPCs. A rider's seat is `linkID`; ours was
  `LinkID` and refused the record of every ridden mob of a BDS world (mended). `TimeStamp` is the world tick a timer runs out in.
- **`/summon` makes a mob persistent**, named or not; a script's spawn does not (mended).
- **Draws** (`mobs/draws.json`): 500 spawns of each of 60 kinds. A drawn health is a real number that is rounded: 15 and 30 come half as often as 16 to 29 (177 of 2,500 for five kinds; mended).
- What a body wears besides the four armour slots (horse, wolf and nautilus armour, a llama's carpet) is the fifth entry of `Armor`.

## M4. Names, leads and hands on a mob

`technical.py run reach leads hands conversions leftovers kept pounce wither_build touch ... --repeat 2` (`PART=names | leads | ties | eggs | breaks | pairs | lambs run touch`), then
`census_tables.py touches | hands`. Fixtures: `mobs/touches.json`, `mobs/hands.json`. Tests: `crates/unastar/src/entity/mob/tests/measured_hands.rs`, `server/game/wither/tests.rs`.

- **Reach** is one rule for clicks and blows: from the eye to the actor's feet, 6.7 blocks in survival and 12 in creative, on a rabbit as on a happy ghast, through walls. Its box does not
  count. Ours had 6 blocks to the box (mended).
- **Names:** 83 kinds take a renamed tag; the NPC and the cushion do not, an allay takes the tag itself. A mob that turns into another keeps its name, a slime and a magma cube hand it to all they split into
  (mended), a silverfish loses it in the stone. Command tags are always lost (mended).
- **Leads:** 42 of 43 kinds are led by a click and 41 of 42 hold a led cow; the sulfur cube only with a block in it. A lead breaks past 12 blocks between the feet, the dolphin's past 10, those of both nautiluses,
  the zombie horse and the happy ghast past 14, as their definitions say. Taken off in creative mode it drops too (mended).
- **What stays:** a mob a player named, fed, milked, sheared, dyed, led or tamed is never taken away. One that a script led and let go, or named, is.
- **Spawn eggs** bring a young one on every kind that has any, a tadpole on a frog; the other kinds ignore theirs.
- **Food** heals wolves by 5, sniffers and camels by 2, llamas, horses and donkeys by their items' worth; a healthy or a hurt cow is only put in love. Two fed ones have their young 60 ticks later.
  Frogs and turtles are with eggs instead, sniffers leave one, pandas want bamboo, sitting pets have none.
- **Lambs** have the dye their parents' dyes mix into (white and black grey, white and red pink, red and yellow orange), else one parent's.
- **Collars:** anybody dyes a cat's, only its owner a wolf's (mended).
- **Bones:** 68 wolves took 185, one in three.
- **Foxes** pounce 4.17 blocks high: the 0.9 of `leap_height` is added to the 0.0784 a standing mob is pressed down with (ours rose 4.9; mended). None of 21 was hurt.
- **The dead** leave their chest, saddle, armour and carpet. A pig whose saddle came off again leaves nothing at all.
- **The wither** is built of the T in all twelve ways round, whichever skull is last, of soul sand and soul soil, down to y -64, with only air beside the foot; not on Peaceful, not by `/setblock`. A dispenser puts
  its skull on a standing T alone. It comes beside the T: 1.5 blocks along x and z from the least corner of the skulls of a standing T, 3.5 and 1.5 for every other, a block lower (ours stood at the foot; mended).

## M5. Spawning and despawning

`RANGE=4 | 12 run gone --label gone_4 | gone_12 --repeat 2`, `run kept`, `PLACES=... run biomes` (34 biomes, 900 ticks at midnight and 900 at noon each, one session) and `KEEP=1 run spawning`, then
`census_tables.py despawns | biomes`. Tests: `entity/mob/tests/measured_despawns.rs`, `entity/spawning/tests/biomes.rs`.

- **Despawning** is ours: nothing goes within 32 blocks of the player; beyond, by chance, never before 30 seconds (first at tick 603); at once from 128 blocks, from 44 at simulation distance 4, fish and nautiluses from 40, zoglins
  and brutes from 54. Evokers and vindicators outside a raid stay. What a player touched stays (M4).
- **A hurt mob is not idle:** of 16 creepers 56 to 100 blocks off 15 went within 2,600 ticks; of 32 that were hurt every five seconds, half of them under full resistance, none (`HURT=1 run gone`). So squids and
  tadpoles that suffocate on land stay (ours went; mended).
- **Biomes:** 1,455 groups on floors of the biome's own block, by biome, block and time in `mobs/biomes.json`.
- **The cap:** left alone, the monsters on a platform at midnight settle at 8 around one player, 9 when a group came last; ours is 8.
- **Not asked:** spawning in water by its depth, phantoms, patrols, traders and structures' own mobs (the last three are with M13).

## M16. A piston that pushes against a block

`technical.py run piston_gap --repeat 2` (`technical/piston_gap.json`); read by `measured_gaps.rs`. 72 scenes, the same in both runs: a cow, a chicken, a villager, an item, or a cow and an item, before a piston
that pushes east, north, up or down, with stone, a slab or a fence one or two cells behind them, and with nothing, slime or honey on the head.

- **A mob** goes half the stroke in the first tick and is stopped by the block behind it; a tick later it rests against that block, inside the plate of the head if there is no room for it. The cow of 0.9 ends at 1.55 of 2.
- **An item** goes 0.125 into the stone behind it, stays there while the head is out and slides back when it goes.
- **Not asked**: south and west, players, and rows of blocks that are pulled back.
