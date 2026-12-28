# What BDS still has to be asked, session by session

Parity counts as finished when it was checked against the real Bedrock Dedicated Server 1.26.51
([decision 0110](../decisions/0110-parity-first-then-speed-then-java-rules.md)). This is the list to work off: the
questions of every `provisional` text in `docs/parity`, of
[technical-behaviours-to-confirm.md](technical-behaviours-to-confirm.md), of the open pull requests up to #201 and of the
other notes in this folder, merged into **sessions**: one world, one set of players, many answers.

**Nothing here is a fact about vanilla.** The values in our rows are guesses until a session answers them.

## The numbers

`python tools/parity-backlog/backlog.py` counts, and never writes:

| Command | Prints |
|---|---|
| (none) | per domain and family: verified, done with a recording named, done with only our own tests, done with provisional values, partial, missing |
| `texts [--top N]` | every provisional text with the rows it touches and its session, most rows first |
| `sessions` | the table below |
| `session M4` | every text and row one session is asked about: **its exact work list** |
| `finish` | the finish line at the end of this page |

`--with origin/feat/horses` in front of the command counts as if that branch were merged. Which session takes which question is
in `tools/parity-backlog/sessions.toml`; `test_backlog.py` beside it fails when a new text has none (CI runs it).

The table counts `join/wave-3` at `17b59e19b` (2026-12-25), and in brackets the same with #131 and all of #169 to #201 merged.
*Closes*: no other session has to answer for the row. *Work*: 1 the harness plays it and only its items are new; 2 a new scenario
file; 3 a new order of the client or a new reader; 5 several of those. The order is closed rows for the work, open branches included.
A closed row is not `verified` yet: the recording has to be committed and a test has to compare our server with it.

| # | Session | Rows it closes | of them only a recording is missing | Texts | Work | Today's harness |
|---:|---|---:|---:|---:|---:|---|
| 1 | [B1](#b1-stack-sizes) stack sizes | 1660 (1659) | 1660 (1659) | 0 (0) | 1 | yes |
| 2 | [B2](#b2-click-every-block-item) click every block item | 575 (636) | 521 (555) | 38 (45) | 1 | yes |
| 3 | [B3](#b3-break-every-block) break every block | 574 (576) | 556 (557) | 8 (9) | 1 | yes |
| | [B11](#b11-pick-every-block-bds-refuses-to-give) pick every block BDS refuses to give | 526 | 526 | 0 | 2 | sends no block pick |
| 4 | [M2](#m2-census-of-the-mobs) census of the mobs | 499 (897) | 489 (867) | 10 (41) | 2 | yes, with a new group |
| 5 | [M6](#m6-every-mob-alone-and-beside-a-player) every mob alone and beside a player | 418 (766) | 370 (674) | 31 (62) | 2 | yes, with new items |
| 6 | [M4](#m4-names-leads-and-hands-on-a-mob) names, leads, hands on a mob | 199 (462) | 79 (207) | 51 (89) | 2 | yes, with a new script |
| 7 | [M3](#m3-pushing) pushing | 81 (182) | 81 (167) | 0 (7) | 1 | yes |
| 8 | [M1](#m1-every-mob-in-water-walls-ladders-and-snow) every mob in water, walls, ladders, snow | 176 (280) | 73 (144) | 17 (25) | 2 | yes, with a new group |
| 9 | [W1](#w1-every-bedrock-feature-on-a-floor) every Bedrock feature on a floor | 283 (283) | 275 (275) | 5 (5) | 3 | lacks a reader |
| 10 | [W2](#w2-natural-chunks-of-the-missing-biomes) natural chunks of the missing biomes | 186 (186) | 186 (186) | 0 (0) | 2 | yes |
| 11 | [M7](#m7-swimmers) swimmers | 36 (102) | 0 (0) | 12 (74) | 2 | yes, with new items |
| 12 | [M5](#m5-spawning-and-despawning) spawning and despawning | 56 (95) | 47 (71) | 5 (23) | 2 | yes, with new items |
| 13 | [B6](#b6-coral-things-that-fall-fire-and-the-sky) coral, falling things, fire, the sky | 48 (52) | 0 (0) | 50 (63) | 2 | yes, with a new group |
| 14 | [B5](#b5-a-garden) a garden | 45 (49) | 0 (0) | 48 (61) | 2 | yes, with a new group |
| 15 | [P1](#p1-players-seen-by-players) players seen by players | 52 (65) | 40 (41) | 17 (45) | 3 | lacks packets |
| 16 | [B4](#b4-containers) containers | 34 (39) | 0 (0) | 27 (44) | 2 | mostly |
| 17 | [M8](#m8-monsters-with-a-plan) piglins, illagers, witches, undead | 31 (37) | 0 (0) | 42 (50) | 2 | yes, with new items |
| 18 | [M14](#m14-golems-fire-and-wind) golems, blazes, ghasts, breezes, creakings, cubes | 16 (36) | 0 (0) | 17 (49) | 2 | yes, with new items |
| 19 | [M9](#m9-pets-and-wild-animals) pets and wild animals | 12 (35) | 0 (0) | 36 (69) | 2 | yes, with new items |
| 20 | [M12](#m12-flyers) flyers | 0 (34) | 0 (0) | 0 (49) | 2 | yes, with new items |
| 21 | [C1](#c1-commands) commands | 4 (16) | 1 (1) | 11 (39) | 1 | yes |
| 22 | [M10](#m10-ridden-mounts-and-boats) ridden mounts and boats | 2 (76) | 0 (0) | 11 (83) | 5 | cannot steer |
| 23 | [M15](#m15-bosses-and-the-deep) bosses and the deep | 4 (38) | 0 (0) | 2 (84) | 3 | partly |
| 24 | [B7](#b7-blocks-with-a-screen-of-their-own) blocks with a screen of their own | 9 (36) | 0 (0) | 20 (65) | 3 | lacks packets |
| 25 | [M13](#m13-villages) villages | 2 (22) | 0 (0) | 2 (53) | 3 | partly |
| 26 | [M11](#m11-minecarts-and-armor-stands) minecarts and armor stands | 0 (13) | 0 (0) | 0 (26) | 2 | yes, with a new group |
| 27 | [I1](#i1-thrown-things) thrown things | 13 (12) | 0 (0) | 41 (41) | 2 | yes, with new scripts |
| 28 | [I3](#i3-stations-maps-and-the-crafting-grid) stations, maps, crafting grid | 8 (11) | 0 (0) | 27 (51) | 3 | lacks requests |
| 29 | [I2](#i2-blows) blows | 5 (6) | 0 (0) | 20 (24) | 2 | yes, with new items |
| 30 | [B12](#b12-shelves) shelves | 13 | 0 | 4 | 2 | lacks a click position |
| 31 | [I4](#i4-bundles) bundles | 18 | 0 | 5 | 5 | lacks dynamic containers |
| 32 | [B9](#b9-bookshelves-pots-and-brushes) bookshelves, pots, brushes | 5 | 0 | 12 | 2 | lacks a click position |
| 33 | [I5](#i5-spears-and-thrown-tridents) spears, tridents | 21 | 0 | 10 | 2 | yes, with new items |
| 34 | [B10](#b10-power-from-what-is-open-or-plays) chests, heads, jukeboxes, statues beside redstone | 3 | 0 | 3 | 2 | yes, with a new group |
| | [B5a](#b5a-blocks-that-act-on-their-own) blocks that act on their own | 31 | 0 | 44 | 2 | yes |
| | [X2, X5, X7](#sessions-that-settle-contraptions-and-glitches) portals, stops, the End's doors | 4 | 0 | 25 | 2 to 3 | mostly |
| 35 | [M16](#m16-pistons-with-a-block-in-the-way) pistons with a block in the way | 1 | 0 | 1 | 1 | yes |
| 36 | [K1](#k1-packs-and-serverproperties) packs and `server.properties` | 0 | 0 | 13 | 1 | yes, scripts and packs are there |
| 37 | [K2](#k2-where-bds-listens) where BDS listens | 0 | 0 | 4 | 1 | the ports by hand; NetherNet needs a real client |

Sessions 1 to 10 close 4,651 rows now and 5,927 with the open branches: about nine in ten of the rows that wait for BDS alone. They are mostly breadth,
"does what we do for one hold for all", and cheap. Sessions 11 to 29 hold most of the texts: guessed numbers and rules, few rows
each. They are where the server is most likely wrong.

What the script does **not** send to BDS:

| Class | Rows | What to do |
|---|---:|---|
| `java`: the Java-style generator | 444 (444) | Commit frames of Java Edition 1.21.11 and compare. BDS has no answer |
| `ungiven`: items BDS gives nobody | 0 | 13 rows say so in `no_recording`. The other 526 rows of items `/give` does not know are asked in B11 |
| `ours`: limits against hostile clients, save intervals | 0 | They stand in `limits` |
| `answered`: measured, but the text still stands | 3 (13) | Copy the value, see below |

### One recording away

Two kinds of rows need **no session**:

- 477 rows (488) are `done` and already name a recording as evidence. Either a test compares with it, and the row is `verified`, or it says what the
  recording leaves out.
- The `java` rows above: they need frames of Java Edition.

## How to run a session

- The tools are in [docs/guides/tools.md](../guides/tools.md) and `tools/bds-sweep/README.md`. "Script pack" below is
  `tools/bds-sweep/technical.py` on `parity/measure-technical` (#189): a behaviour pack that builds scenes from commands and reads
  blocks, containers and entities every tick, with a client only where a scene names one. "Client" is `bds-sweep-client`.
- Unless a session says otherwise: a new `FLAT` world of seed 12345, normal difficulty, the floor's top at y -60, noon and clear, and first
  ```text
  gamerule domobspawning false
  gamerule dodaylightcycle false
  gamerule doweathercycle false
  gamerule randomtickspeed 0
  gamerule commandblockoutput false
  tickingarea add -64 -60 -64 63 -60 63 arena true
  ```
  Ten areas of at most 100 chunks are all a world has: lay the scenes close.
- Play every scene twice, on two fresh worlds, and commit what both runs share. Whatever is random: at least 200 draws, and
  the test compares the distribution.
- Every scene has its **control**: the same without the one thing that is asked.
- A name in a scene below is a guess from our rows until BDS accepts the command. A refused command is an answer too: write it down.

## The sessions

### B1. Stack sizes

- **Set up:** `tools/bds-sweep/scripts/give.txt` as it is, one operator in survival, with an amount in `give_script.py`: `/give @s <item> 65`.
- **Do:** each of the 1,660 items BDS gives, then `/clear @s`. Six client inputs each, about ten minutes in all.
- **Record:** `InventoryContent`: the count in slot 0 is the stack size, the next slots show the rest.
- **Settles:** the registry rows of `items`. Their tests already compare the registry with a capture; their notes say that only the stack
  size is not compared.
- **Client:** can do it. `give_table.py` has to match a command with an amount.

### B2. Click every block item

- **Set up:** the `placements` job (Endstone): one survival player, a stone floor and a wall per cell.
- **Do:** for every item with a `block_placer`: on top of the floor, on each side of the wall, under a ceiling, each with four yaws, and with a
  pitch of 60 up and down for what may face up. Then the items that only some blocks hold (pointed dripstone, sulfur spikes, kelp, sea grass,
  chorus, big dripleaf, vines, spore blossoms, mushrooms) on: a full block, a top and a bottom slab, stairs, glass, leaves, mud, soul sand, honey, a
  hopper, a fence, scaffolding, farmland, sand and grass, in light 0, 12 and 13. Rails beside no rail, one, two at a corner, one a block up.
  A cactus beside a block. Scaffolding on scaffolding, looking down, level and up, six and seven out. Two spike tips meeting, also sneaking.
  A use of snowballs and a placement of cobblestone whose packet names a slot that is empty, one that holds another item, and one that holds the item in another count, each with something throwable and placeable in hand and without.
  Spawn eggs on a top, a side and in water; an egg on a grown mob of its kind. Boats, minecarts, armor stands and paintings on floor, wall, water and rail.
  Structure and command blocks as a survival player, a creative one and a creative operator.
- **Record:** the job's own: the block afterwards, the held stack, every packet both ways; for eggs and vehicles the `AddActor`.
  `pick block` on each placed block gives the picked item in the same go.
- **Settles:** `items/*/block_placer`, `entity_placer`, `spawn_egg`, and the holders of the plant blocks.
- **Client:** can do it (`use`, `use-on`, `select`). Only case lists have to be written. Pick-block is a packet it cannot send yet (row
  `GuiDataPickItemPacket` alone).

### I6. What a creative client may name

- **Set up:** a creative operator with an empty inventory, server-authoritative inventory as always.
- **Do:** the old slot transaction (`InventoryTransaction`, a creative source and a slot of window 0) with a stone, with `minecraft:element_1`, with a double slab, and with a lime shulker box that
  holds 64 diamonds; then `CraftCreative` with entry numbers 0, 1980, 1981 and 4294967295.
- **Record:** the slot afterwards, `InventoryContent`, `ItemStackResponse` with its status.
- **Settles:** whether ours is right to refuse all but listed and held stacks (`inventory/mod.rs`, `may_name`).
- **Client:** needs a raw packet, as the sessions of `docs/research/privilege-audit.md` do.

### B3. Break every block

- **Set up:** the `mining` and `drops` jobs.
- **Do:** `mining`: every block of the palette once by hand and once with its best tool, instead of today's 16 blocks. `drops` with 10,000
  samples (today 400) for: leaves with Fortune 0 to III (sticks, apples, saplings), gilded blackstone, gravel, potatoes, twisting and weeping
  vines, large fern halves. A decorated pot by axe, shovel, hoe and sword. The other half of a small dripleaf with shears. Diamond, coal, lapis,
  redstone and nether quartz ore, a spawner and sculk under `/setblock ... air destroy`, TNT and a creeper: the experience.
- **Record:** break ticks, tool wear, drops, orbs.
- **Settles:** the `blocks` rows whose break time and drops only our own tests hold.
- **Client:** can do it. A hand needs minutes for obsidian and its like: give Haste, whose factor is measured, and check two blocks without.

### B11. Pick every block BDS refuses to give

BDS refuses 415 items to `/give` and `/replaceitem`. That does not show that nobody has them: 172 drop from their block, and nobody
has asked what a creative player gets who picks the placed block. 526 item rows wait for it.

- **Set up:** one creative operator on a flat floor, an empty inventory, 3 blocks from one cell.
- **Do:** for each block whose name, or whose name after `item.`, is in `not_given` of `item_blocks.json`: `/setblock` it (with `[]` and, for
  double slabs, wall signs, crops and cakes, once in a grown or turned state), then `BlockPickRequest` without data, then with it.
  Clear the inventory between two. **Controls:** stone, an oak standing sign (known: the sign item) and an empty cell. A block BDS refuses to
  set is written down as such, not left out.
- **Record:** `GuiDataPickItem`, the slot in the next `InventoryContent`, `PlayerHotbar`; nothing within 20 ticks is an answer too.
- **Settles:** which of these items a player can hold at all. Commit the answer as a measured table; `crates/parity/src/recording.rs` then reads
  it, the items no pick gives become `ungiven`, and the others can be held and asked for their stack size and their click (B1, B2).
- **Client:** has to learn the block pick. `protocol_probe.py` sent it for the captures `protocol/pick*`.

### M2. Census of the mobs

- **Set up:** script pack, one creative player 20 blocks away for the packets, every mob BDS can summon in a glass cell of its own, each three times:
  as `/summon` makes it, as its baby event, and named.
- **Do:** at tick 0 summon; `testfor @e[family=F,c=1]` for each family its definition names, and for two it does not; at tick 100 save and
  copy the world; then kill thirty of each kind by the player's sword, thirty by `/damage @e[...] 1000 fall`, thirty by a wolf, and one each by
  `/kill`. Drop each from 4, 8, 23 and 24 blocks. Mobs with things to keep are given them first: a chested donkey, a llama with a carpet, a piglin with gold, a
  villager with bread, a trusting fox, a warden angry at a cow, a vex out of an evoker, a bee out of its hive, a zombie villager being cured, a player awake for
  three days, an NPC with a name and a button, a pig with a rider. Whether a
  stray's `minecraft:spawn_event` runs beside `minecraft:entity_spawned` needs a copy of its definition in a test pack, with a tag in each event.
- **Record:** `AddActor` and what follows it; per tick position, velocity, health; the saved records (`leveldb_read.py`, `le_nbt.py`); the loot,
  orbs and their value; the vertical fall in the first 40 ticks, which gives gravity and drag. The spawn and despawn packets' cadence at
  20, 40 and 60 blocks for the bandwidth component, one pass with the player stepping away.
- **Settles:** per mob `type_family`, `physics`, `collision_box`, `health`, `movement`, `scale`, `is_baby`, `loot`, `experience_reward`, `equipment`,
  `conditional_bandwidth_optimization`, and every "saved as ... the public description of the format" text. Also the questions M4 and M7 of the technical list.
- **Client:** can do it: it only watches and hits. The comparison is one table with a line per mob, not a test per mob.

### M6. Every mob alone and beside a player

- **Set up:** `mob_fixture.py tracked` (Endstone, every actor sampled each tick) in a pen of 24 x 24 with a step, a slab, a carpet, a fence, a closed and an open door,
  a trapdoor, a rail, a pool one deep.
- **Do:** per walking mob: 1,200 ticks with nobody near, four times; 600 with a survival player standing 6 blocks away; 600 with it hit once by
  `/damage @e[...] 1 entity_attack entity @p`; 600 with its favourite food in the player's hand; a baby with its parent; its enemies and prey, in pairs, as its
  definition names them. For mobs that hit: `melee-sight` for cave spider, endermite, hoglin, zoglin, piglins, wolf, fox, panda, dolphin, iron golem, warden; plus a
  sneaking player behind a wall 1.5 high. Spiders, cats, foxes and wolves with a player at 1, 2, 3, 4 and 5 blocks: when they leap and how fast. Zombies and drowned beside
  a chicken, a horse and a boat: when they mount. A hit by a snowball: does `on_hurt` fire? Twelve babies of each kind left alone
  for 1,200 ticks: when their `ambient.baby` comes.
- **Record:** position, yaw, head yaw, target and flags each tick; distilled to rates (how often a stroll starts, how long it lasts, how far, the walking speed on the
  level, when and at whom it looks), not to paths.
- **Settles:** `behavior.*`, `navigation.*`, `movement.*`, `jump.*`, `on_*` rows of all mobs; M9 of the technical list.
- **Client:** can do it.

### M4. Names, leads and hands on a mob

- **Set up:** script pack or `player_script.py`, a survival player and a viewer; frozen mobs (Slowness 255) in a row.
- **Do:**
  - Reach: `interact` with a name tag, a lead, wheat, shears, dye and a bucket from 3, 4, 5, 5.5, 6, 6.5 and 7 blocks, eye to box, in survival and from 10 to 13 in creative; the same
    behind glass and stone.
  - Names: a cow, a zombie, a bat and a cod, each named by tag, by `/summon` and not at all, with the player 130 blocks away for 60 s and 50 away for 10 minutes.
    Named: a zombie that drowns, a husk under water, a stray and a skeleton in powder snow, a piglin and a hoglin in the Overworld, a slime and a magma cube that split, a
    mooshroom that is sheared, a silverfish beside stone. The name, its tags and equipment afterwards.
  - Leads: lead a cow, a wolf, a camel, a fish and a happy ghast straight away at walking speed and stop; pull by `/tp` to 4, 6, 7, 8, 10, 11, 12, 13 and 16 blocks; the mob's speed each
    tick; the break, its packets and item. Click a fence with and without a led mob, with a block in hand, sneaking; click and hit a knot; shears on a led mob and on a knot; sneak
    and click a second mob; the holder dies, leaves, goes to spectator; two knots on one fence.
  - Food: heal, breed, grow with one item each while hurt, a baby, ready to breed. Dye a stranger's pet. Which coat, horse stats and colours 200 foals, cubs, pups, kits and lambs get.
  - Buckets: every fish, tadpole, axolotl and sulfur cube in survival and creative, with one slot free and none; the bucket's NBT; release it, go 130 blocks away.
  - Taming: 200 bones on wolves; 100 rides on horses by one that only sits; what a pet does in the tick it is tamed and when it is hurt.
- **Record:** all packets of both players; the entities each tick.
- **Settles:** `nameable`, `leashable`, `leashable_to`, `interact`, `healable`, `breedable`, `offspring`, `tameable`, `bucket`, and `mobs.leads`.
- **Client:** can do it: `interact-named NAME` and `attack-named NAME` find a mob by its name tag, so the unnamed ones need `interact` with the runtime id of their `AddActor`.

### M3. Pushing

- **Set up:** the `pistons` scenarios (`sweep.py scenarios`).
- **Do:** each mob, each projectile at rest, item, orb, boat, minecart, armor stand, painting, crystal and primed TNT in front of a pushing, a sideways and an upward head, and on slime. Then the same actors walked into
  by a cow and by a minecart at 0.4 a tick. A crowd: 23, 24, 25 and 30 cows in one block, 60 s (M3 of the technical list). A cow, an arrow at rest, an item and each minecart on a stone and on a wooden plate and on a button.
- **Record:** position each tick, damage events.
- **Also:** the resting projectiles are an arrow and a trident stuck in the block behind the head, and a snowball, egg, potion, small fireball, wind charge and
  llama spit summoned at rest with their lower edge a quarter block over the floor, in front of the head on the tick it moves: is each moved to half a block and then a block, or does it break?
- **Settles:** `pushable_by_block`, `pushable_by_entity`, `is_stackable`, `is_collidable`; the 17 plates and 18 projectile rows that are `partial` for it.
- **Client:** none needed.

### M1. Every mob in water, walls, ladders and snow

- **Set up:** script pack, no player. One cell per mob and surrounding, 70 kinds: a shaft of ladders with a wall behind, one of vines, scaffolding; water three deep under a ceiling; water that
  only kelp, sea grass or a waterlogged slab holds; a stone, ice, glass, farmland, a dirt path, a slab, leaves and sand at its head; powder snow two deep, with and without leather boots;
  sweet berries, a cobweb, honey, soul sand; a bubble column up and one down; dry land for what lives in water; rain, snowfall and noon under open sky; lava and fire.
- **Do:** summon, wait until it dies or 1,200 ticks. `effect @e[...] water_breathing` as the control for air. For ladders give it a target above: a villager for zombies, food for animals.
  A cow, a zombie and a blaze in a cactus, a lit and a put-out campfire of both kinds, a wither rose and standing on magma, 400 ticks each: every hurt with its amount and cause.
- **Record:** position, health and every damage event with its cause, each tick; actor data 7 (air) from one session with a player.
- **Settles:** `breathable`, `can_climb`, `block_climber`, `freezing_vulnerable`, `hurt_on_condition`, `drying_out_timer`, `environment_sensor`; M5 of the technical list.
- **Client:** only for the air a viewer is sent.

### W1. Every Bedrock feature on a floor

- **Set up:** plain BDS, no player, a ticking area. Per feature a pad: 16 x 16 of what it grows on (grass, sand, netherrack, nylium, end stone, stone with a cave), or water eight deep.
- **Do:** `place feature minecraft:<name> <x> <y> <z>` at 50 pads each, for the shipped features and the built-in ones; `place structure` for the structures and
  `place jigsaw` for camps, villages and ruins.
- **Record:** the saved sub-chunks: per feature how often it succeeds, block counts, height, width, and what touches the trunk.
- **Settles:** `bedrock/feature/*`, `bedrock/builtin_feature/*` with the search order, `auto_rotate`, the cocoa grid and the heart's sides. The same run answers what our own `/place feature` has to do.
- **Client:** none needed. `tools/bds-worldgen-controls/controls.py` drives `/place feature`; **what is missing is a reader** that turns 50 saved pads into one distribution,
  and one that does the same for our generator. Which names BDS accepts is unknown for the built-in ones: ask that first.

### W2. Natural chunks of the missing biomes

- **Set up:** plain BDS, `DEFAULT` worlds; seeds 12345, 1 and -7.
- **Do:** `locate biome <biome>` from the console for each biome the seed-12345 fixture lacks (49 of them), a ticking area of 3 x 3 chunks there, stop, read. The same with
  `locate structure` for every structure: start position, pieces, rotation.
- **Record:** the saved columns as `bds_1_26_51_seed_12345.json` holds them, before any random tick.
- **Settles:** the feature rules, and biome and surface rows that are `partial` because no test runs that biome.
- **Client:** none needed. #168's terrain fixture script does this for the Nether and the End.

### M7. Swimmers

- **Set up:** the glass pool of `tadpole` and `drowned`, 16 x 16 and 8 deep, with a shore on one side.
- **Do:** each water mob alone, 1,200 ticks, four times; ten cod, salmon and tropical fish together; a player beside, swimming and walking in; each on land until it dies. Pufferfish with a player, a cow, a spectator.
  Squids hurt. Guardians and elders with a player at 3, 8, 14 and 16 blocks, behind glass, on each difficulty, in armour; hit by hand while they swim and rest. Nautiluses tempted and hit. Dolphins with a boat, an item, a
  cod from the hand, no air. A drowned below a player on a one-block pillar at the surface, four times: a player that stays (put back every tick) and one that its hits move, the player's place each tick. Axolotls hunting, hurt below half health 100 times, in rain and in snowfall (does it keep them wet?). Turtles with a home 40 blocks away, eggs at 21,000 to 22,000 on the clock. Frogs with slimes and magma cubes, lily pads, frog spawn.
- **Record:** as `mob_fixture.py tracked`: position, pitch, velocity, flags, target; hurt events; sounds.
- **Settles:** the rows of these mobs that are provisional after Java Edition or the wiki.
- **Client:** can do it, but for riding a nautilus (M10).

### M5. Spawning and despawning

- **Set up:** `spawn_watch` of the `slime-spawn` job: a still creative player, everything new recorded and removed.
- **Do:** 20 minutes each: a platform of grass, sand, stone, snow and mycelium at noon and at midnight; the same under a roof with block light 0 and 1 and in a thunderstorm; water one, two and three deep in a river, a warm and a cold ocean; a lava lake in the
  Nether; without removal until the caps hold, in one dimension and with a player in each of two (T9). For despawning: ten of each kind at 24, 32, 33, 54, 100, 128 and 130 blocks, left alone, hurt, fed, holding a picked item,
  in a boat, at simulation distance 4 and 10. Phantoms: a player that has not slept for three days (check first whether `/time add` counts as being awake), 10 nights, one of them in creative. Building a wither: the T standing, lying, hanging, with a block in the
  corners, by `/setblock`, by a dispenser, on peaceful.
- **Record:** kind, place, time, group, light and biome of every spawn; time of every removal.
- **Settles:** `spawn_rules`, `despawn`, `mobs.natural_spawning`, `mobs.patrols_and_phantoms`, `mobs.wither_summoning`; M1 and M2 of the technical list.
- **Client:** can do it. Biomes need a `DEFAULT` world and `locate biome`.

### B6. Coral, things that fall, fire and the sky

- **Set up:** script pack, no player; a second run with a survival player for damage. `gamerule dofiretick true`, `weather thunder 100000`.
- **Do:** coral plants, fans and blocks with water beside, above, diagonal, in a slab, as ice; 100 blocks losing their water. An anvil, dripstone and a sulfur spike from 2 to 40 blocks onto a cow, a player bare and in iron, 200 anvils for
  wear. Fire on stone, wood, wool and netherrack, 200 each, dry and in rain; between planks at every distance; lava under planks. Rods: distances 0 to 130, blocks above, copper of every age beside.
  `/summon lightning_bolt` on a cow, a pig, a creeper, a villager, a mooshroom, an item, TNT and sand. Ice and snow in light 10 to 13; a snowy biome for an hour at `randomtickspeed 100`. Campfires: food over a put-out one, a cow and a player in one,
  rain, a snowball. Cactus, thorns, wither rose and magma against a standing, a sneaking and a moving player and a cow, on each difficulty. Starvation on each difficulty. A stone, a diamond, a netherite ingot, a nether star, a filled shulker box and bundle and an orb in lava, fire, soul fire, beside a cactus and 1 to 10 blocks from TNT: the tick each goes, what spills. An orb under 3 blocks of water, still and flowing. `/weather rain` in a thunderstorm; the weather's own changes over 20
  saved countdowns; a night slept through in rain; a stop while it fades.
  Daylight from the side at noon: a stone roof 40 x 40 and two high, open on one side, wheat at randomtickspeed 1000 at 1 to 16 blocks from the edge, then the same behind leaves and behind glass; a spider there, which attacks where it is dark, and beside a lamp at night.
  Frost Walker I and II boots on a player that walks 20 blocks over water, sneaks, jumps and rides over it, a cow and a boat in the way: which cells freeze in which tick; the ice left at noon, at midnight and under a torch until it is gone, every state with its tick. Soul Speed boots over 1,000 blocks of soul sand and of soul soil: their damage.
- **Record:** blocks and entities each tick, `LevelEvent`, sounds, `level.dat` after the stop.
- **Settles:** the coral, rod, anvil, dripstone and fire rows, `world.fire`, `world.weather`, `world.falling_blocks`, `world.lighting`, `world.difficulty`.
- **Client:** can do it.

### B5. A garden

- **Answered** (`verification-answers-bds-1.26.51.md`, B5): random ticks of 31 plants at noon and at midnight, bone meal on 76 plants and soils, 96 poplars.
- **Left, by bone meal:** what a rose bush, sunflower, lilac and peony give with `doTileDrops` on; other flowers beside dandelions and eyeblossoms, and grass blocks in a flower forest, a taiga and a desert; netherrack with nylium at a corner and between both kinds; bamboo of 2 to 15 blocks; four spruce and jungle saplings with 20 and with 40 free blocks around and over them; propagules beside a wall and under logs.
- **Set up:** script pack, no player, `randomtickspeed 1` or 100 by scene. 64 plots of one plant in a chunk, twice; the speed law of L6 is known, so growth per tick can be read off.
- **Do:** every sapling, stem, crop, bush, vine, kelp, bamboo, cactus, cane, mushroom, chorus flower, amethyst and propagule: at noon, at midnight and beside light 8 and 9, 2,000 ticks at speed 100. Saplings, giant ones too, under logs, leaves, water and glass one to
  ten blocks up. Bone meal by dispenser, 200 on each plant and on nylium, moss, grass and fungi. The vine, the big dripleaf (a cow, an item, an arrow, a player; ticks of each tilt), redstone ore (a click, a step, a sneak), sniffer, turtle and frog eggs
  and dried ghasts with the clock running, once with a restart and once with the chunk unloaded.
- **Record:** the state of each plot every 20 ticks; for trees the blocks of 200 grown ones per kind.
- **Settles:** the saplings, crops and climbing plants, `world.random_ticks`; its trees can replace the shapes taken from Java Edition (decision 0087).
- **Client:** one player for dripleaf, ore and egg steps, with `move`; bone meal works through dispensers.

### B5a. Blocks that act on their own

What `feat/blocks-rest` built after public references; every scene settles the `provisional` of the row it names.

- **Set up:** script pack, `randomtickspeed 0` but where a scene says otherwise, a dust line and a lamp at each part of a circuit.
- **Do:**
  - Target: arrow, trident, snowball, egg and wind charge at the middle, a quarter out and the edge of each face: the level of the dust each tick; a second hit 5 ticks after the first; dust running past it.
  - Daylight detector, plain and inverted: `/time set` each 250 ticks, clear, in rain and thunder, under glass and a roof open at the side: `redstone_signal`, in which ticks it changes; a click by a survival and an adventure player.
  - Trapped chest, single and double: one, two and three players look in; one disconnects: the dust beside, above and below each half.
  - Tripwire: string broken by hand, with shears, by a piston, by TNT; a hook broken; hooks 1, 2, 40, 41 and 42 apart; hooks side by side. Each tick of both hooks.
  - TNT with `explode_bit` broken in survival and creative, with `tntExplodes` off.
  - Dripleaf: a leaf at each tilt beside a redstone block and a lever; each projectile; a sneaking player; the sounds. Small dripleaf clicked on clay, moss, dirt, mud and stone, dry and in water.
  - Sponge: set into a pool of 7 x 7 x 7, beside one source, beside waterlogged stairs, kelp and coral, and water led to a dry one: the cells emptied, in which tick.
  - Farmland: 200 falls each from 0.6, 1, 1.5 and 2 blocks of a player, a cow, a chicken and a rabbit, `mobgriefing` on and off; slab, fence, carpet, glass and leaves put on farmland and on a path.
  - Cactus beside stone, glass, slab, fence, torch, another cactus and lava.
  - Eyeblossoms: 100 in a field from sunset to sunrise at speed 3, in thunder: which turns when, the sounds.
  - Dripstone at speed 100: water, lava and mud over one to twelve segments, cauldrons 1 to 12 below: levels, sounds, events; growth under water on dripstone and on stone, to the longest.
  - Potent sulfur under 0 to 6 blocks of water, over stone, magma, lava and flowing lava: its state each second for 5 minutes; a player, a cow, an item and a boat in the water and over it: effects and speed each tick.
  - Sea pickles whose water a bucket takes and gives back. Pale moss set 100 times beside walls one, two and three high. Scaffolding clicked on side and top, looking each way, sneaking, rows of 1 to 8. A second shelf mushroom. Cane on each soil.
  - Allow and deny: a member and an operator, survival and creative, break, place, use a bucket, a hoe and a door 0, 1, 64 and 300 above a deny block, with an allow block between; TNT and a piston there.
  - Slime under a cow that falls 2, 5 and 20 blocks. An item dropped into a cobweb and pushed over honey. An arrow through a cobweb.
  - Poplar saplings by random ticks: how often one gets ready and grows, by day and by night.
  - Oaks, birches and cherries, 1,000 each, grown beside a flower at 1, 2 and 3 blocks: nests, bees, height, side.
  - Pitcher crops of every `growth`, both halves, on farmland, stone, grass and dirt, a neighbour changed on each side in turn: BDS dropped stage 2 on stone and stage 0 on grass and kept others.
  - A dispenser of shears at a sheep, a lamb, a shorn sheep, a mooshroom, a snow golem and a bogged, two of them at once; of glowstone at an anchor of each charge; of carved and lit pumpkins, heads and skulls over each golem body, over none, at a player and an armor stand: slots, sounds, `LevelEvent`, wear.
  - A cow and a player that burn walk into powder snow one and two deep, `mobgriefing` on and off: the tick the fire ends, the blocks, the sound.
  - Large ferns and tall grass, 400 each, whose lower half water breaks, and 400 whose upper half does: the seeds of each.
  - Border blocks: a trident, a fireball, a fishing hook, a pearl, a rocket, a bat, a zombie and falling sand cross a row 3 above it, and a cow inside its column walks out; the `LevelChunk` of a chunk with none, one and three columns of them, byte for byte.
  - A geyser over magma and over lava under 1 to 6 blocks of water: the height each tick of a cow, an item, a boat and a player over it.
  - A stop while a button is pressed, coral dies, an observer pulses, a lamp goes out, a dripleaf tilts and ice frosts: which of the records 0x33 and 0x3a has them, with what time (`leveldb_read.py`).
  - A world of ours opened by BDS and by the client, whose chunks hold block actors with an id BDS does not know (`unastar:waits`) and known actors with a key it does not know, some of them beside blocks that have no actor: does it load, warn, keep or drop them, and does the block beside go on?
  - A stop of the server in the 5th tick of a wooden and a stone button, a tilting leaf, frosted ice, a struck lightning rod and a cut tripwire: when each goes on.
  - Torches clicked under a block with a wall on the north, the south and on all sides, and at a top and a side that do not hold them.
  - Spawners set by `/setblock` and from a dungeon, for a zombie, a blaze and a silverfish, a player at 15, 16 and 17 blocks, in light 0, 7 and 15: the saved block actor, each wait, how many come and where, and when it stops.
  - Soul sand and magma set under and taken from under a column of 1, 8 and 30 blocks of water: which cells are bubbles in each tick.
  - Grass and mycelium under stone, glass, leaves, a slab, water and snow at speed 100.
  - A propagule clicked under mangrove leaves; a block clicked at a structure void; a click at the old stonecutter (`/setblock`).
  - A cake eaten by a creative, a full and an adventure player, and clicked with flint and steel, a fire charge and a candle.
  - A copper door of each age clicked with an axe and honeycomb at its upper and its lower half: both halves, each `LevelEvent` with its place. A wet sponge set in the Nether: the event with place and data.
  - A player in powder snow bare and in leather, 400 ticks: each hurt with its amount and tick.
  - A straw bed clicked by day and by night, slept in to the morning, left early by the player, by a hit, by `/tp` and by leaving the server; slept in for 100 ticks with a bed's point set before; clicked in the Nether and the End: the blocks, `SetSpawnPosition`, what drops, each `LevelEvent` with place and data. A bed clicked at either half in the Nether: event 2021 with place and data.
  - A jukebox beside dust, a lamp and a comparator, a hopper over and under it: each of the 22 discs once to its end by hopper and by hand: the level of both each tick, `toggle_bit` of the hoppers, the tick the disc comes out; a stop of the server halfway.
  - A creaking heart of a tree and a placed one broken with an axe, by TNT and with silk touch: the orbs. A creaking led 1 to 34 blocks away from its heart beside a comparator, hit there, with water round the logs: the level, `LevelEventGeneric` 9816 with its fields, which cells get resin; the saved `CreakingHeart`.
  - A pot clicked with a fitting item, another one and an empty hand, a hopper over it: every `BlockActorData` with its `animation`, every `BlockEvent`.
  - Lit campfires, 20 of each kind with and without food, 2,000 ticks: each crackle. One in rain for 5 minutes, one beside a fire on netherrack for 10; `/setblock` over a filled one.
  - Fire beside one hay bale, 500 times in plains, jungle, a roofed forest and a swamp: how long until the next one burns.
  - Arrows, snowballs, tridents, eggs and fire charges in columns over soul sand and magma 10 high: the height each tick; a bucket of water on top of a column.
  - Full hives and nests over air, a slab and a chest, 2,000 ticks; one with bees blown up and one taken by `/setblock`: what the bees do.
  - `/setblock` of `flowing_lava`, `deprecated_anvil` (landing on a cow, clicked, used 30 times) and both `deprecated_purpur_block`, a restart after it: the blocks each tick and as they are saved.
  - `randomtickspeed` 4096, 100,000 and the largest number on grass and wheat: the picks a tick. Leaves cut off from their log by a chunk that is not loaded.
- **Record:** the blocks each tick, `LevelEvent`, sounds, the players' effects, positions each tick.
- **Settles:** the `provisional` texts of these blocks, of the heart, the campfires, the jukebox and the pot, and the row of the pitcher crop.
- **Client:** can do it but for the third player at the trapped chest (`--also`).

### P1. Players seen by players

- **Set up:** plain BDS, three clients in one process (`--also`), one operator, one member, one visitor.
- **Do:** hold, wear, take off and break each piece of armour and the off hand; change skins (small, 512, with a persona, twice in a second); an emote with and without its id, a list of 100; `RequestAbility` for flying in
  survival, creative and spectator; `RequestPermissions` by a member and by an operator; the settings screen's difficulty and game mode by both; 60 swings, chats and emotes in one second; a chat of 512 and 10,000 characters; a visitor with a door, a chest, a cow, an egg, a
  bottle and an item on the ground; an adventure player with and without `can_destroy`. The first player sneaks, is invisible, wears a pumpkin, is in another dimension: the locator bar. A second login of the same account (D10).
  Deaths with a `/spawnpoint` and a bed's point whose block holds a slab, a carpet, a fence, water and lava, and with the bed gone (`Respawn`, `Text` and `MovePlayer` in their order); each of the two respawn requests alone, and both the other way round.
  What earns an achievement, in a survival world made without cheats: open the inventory, mine a log, craft a table and a pickaxe, smelt iron, kill a cow and a zombie, sleep, enter the Nether: every `AwardAchievement` and `LegacyTelemetryEvent` with its content and to whom it goes.
- **Record:** what each of the other two is sent, in which tick; the result sent back to the sender.
- **Settles:** the player rows of `protocol`, `player.death_respawn`, `player.abilities_permissions`, `player.game_modes`; tells which of our limits an honest client could ever meet.
- **Client:** **lacks** orders for `PlayerSkin`, `Emote`, `EmoteList`, `RequestAbility`, `RequestPermissions`, `SetDifficulty`, `SetPlayerGameType`, `NpcRequest`, `ActorEvent`. One order that sends any packet from JSON
  would cover them all, and most of B7.

### B4. Containers

- **Do too, at a cauldron:** each kind of bottle of healing three times, another potion, water and lava on top, a glass bottle out; 10, 40 and 64 arrows at one, two and three bottles; one dye, a second, the same twice; each
  piece of leather, horse and wolf armour in dyed and in clear water; a banner of three patterns; a filled red shulker box; rain on a potion. Record level, `BlockActorData`, `LevelEvent` with its data, the hand.
- **Set up:** script pack for what a hopper or a dispenser does; a client for screens and clicks.
- **Do:** a shulker box per face, with each kind of block over its lid; filled, broken in creative, by TNT, a piston, `/setblock ... destroy`, a dispenser; washed in a cauldron. Copper chests of every pair of ages
  joined; one half waxed, scraped, aged 1,000 random ticks, by a standing and a sneaking player. A brewing stand with a hopper on each side; its ingredient taken at half; broken full; stopped at half. 1,000 shots of a dispenser with nine kinds of items (R8);
  each item it can use, with room and without; a dropper into every container, full and empty. A crafter: ticks from power to item, slots switched off, hoppers into it, two recipes that fit. Every note block instrument. A decorated pot,
  a flower pot, a jukebox, a composter (1,000 of each item class) and a bell from each side. A chest in motion and TNT (D21). Chest boats and minecarts beside hoppers and droppers.
  A furnace that smelted 20 glass into a hopper, and one with 20 glass in its output, broken by hand, by TNT and by `/setblock`: the orbs.
- **Record:** containers each tick, `BlockEvent`, sounds, `LevelEvent`, items on the ground.
- **Seeded chests:** a pack of our own with small loot tables, each in a chest with `LootTableSeed` 1 to 64, -1 and 0, set by a structure file and opened once: 100 items of weight 1 (the first draws show the generator); 1 to 27 rolls of one item that stacks to 1 (the order of the slots); a stack of 2, 16 and 64 (how it is split); then one table for each function and condition, two pools, and a table in a table. Last the vanilla `simple_dungeon`, `end_city_treasure` and `bastion_other` with seeds that stand in our world recordings. Every slot with item, count and user data.
- **Settles:** the seeded containers of `crafting.loot_tables`; shulker boxes, copper chests, brewing, dispensers, droppers, crafters.
- **Client:** clicks yes; taking an item out of an open brewing stand needs the general stack request of I3.

### M8. Monsters with a plan

- **Set up:** the `witch` arena; a Nether ticking area for piglins and hoglins, so that they do not turn.
- **Do:** 200 gold ingots to piglins, by hand and dropped; a hurt one; a player in gold, opening each kind of container, breaking gold by hand, by TNT, by piston. A fresh adult piglin beside a player without gold: does it attack within its first 120 s? Hoglins beside warped
  fungus, a portal, an anchor; two piglins against one, two and three hoglins. Crossbow mobs at 5, 10 and 15 blocks, 20 shots, with Quick Charge. Pillager captains, 200: what they wear and drop. Evokers at 2, 5, 9 and 16 blocks, on steps, with blue sheep and `mobgriefing` off.
  A fang by itself. Witches drinking, killed as they drink, throwing from 3 to 10 blocks. Every undead mob's turn into another, equipment and name included.
- **Record:** tracked mobs, equipment and actor data packets, sounds, items.
- **Settles:** the rows of these mobs. Which of our two readings of the piglin's attack cooldown is right decides whether a new piglin is harmless.
- **Client:** can do it (`interact`, `drop`, `use-on`).

### M14. Golems, fire and wind

- **Do:** a pumpkin placed by hand, dispenser, `/setblock` and shears on bodies standing, lying, upside down, with a block in the corners. Blazes and ghasts with a player at 5, 15 and 30 blocks: charge, burst, place of the shot, height; a fireball hit back from four angles. Breezes: 50 jumps with their
  arcs, 50 shots, an arrow, a trident, a snowball and an **ender pearl** thrown at one (does it still take its thrower along?), whose kill a mob is that a bounced arrow kills. A creaking heart between logs through a night: ticks, distances, resin after hits; the creaking looked at through glass and leaves.
  Sulfur cubes with each kind of block inside, dropped, kicked and hit. Copper golems with chests at one to five blocks up and down, full, double, in use by a player; statues in all poses.
- **Set up, record, client:** as M6; the player hits with `attack`.
- **Settles:** the rows of these mobs, `carved_pumpkin`, `apply_knockback_rules`.

### M9. Pets and wild animals

- **Do:** wolves, cats and parrots tamed by the player: it walks 5 to 20 blocks away, over a wall, dies, goes to spectator, swims; it hits and is hit by a cow, a creeper, a ghast, another player's pet, with `pvp` off. Rabbits: 200 hops at each speed, carrots with `mobgriefing` on and off. Goats: 20 rams with a
  mob in the way, against each kind of block, 20 jumps, 100 horns. Foxes: pounces on level ground and up a block, berries, sleep in light and shade, a trusted player hurt. Pandas of each gene: sitting, rolling, sneezing, bamboo counts for breeding. Sniffers: 50 digs, the egg. Armadillos: who scares them and from where.
- **Cats and food:** a tamed cat that stands, with a chest, a trapped chest, a barrel, a furnace, a burning furnace, a bed and a copper chest 3 to 10 blocks away, each alone and with a block on top, 12,000 ticks each:
  which it sits on, how often it looks, how long it stays, and whether a player can open the chest under it. A wild cat and a strider tempted for 600 ticks: every `tempt` sound with its tick (is `sound_interval`
  in ticks or seconds?). The spawn egg of a frog used on a frog, of a squid, mule and skeleton horse on theirs: the identifier in each `AddActor`.
- **Set up, record, client:** as M6. The goat's older sweep is only written down in
  [tadpole-and-vex-bds-1.26.51.md](tadpole-and-vex-bds-1.26.51.md): run it again and commit it.
- **Settles:** the rows of these animals.

### M12. Flyers

- **Do:** bees with a hive, flowers and crops from sunrise to night, in rain, with shears, a bottle, a dispenser, a campfire at 1 to 6 blocks below, fire beside; a full hive broken with and without Silk Touch. Phantoms above a player on the ground, under a glass and a stone roof, beside a cat. Allays with an item, a note block at 1 to 20 blocks, wool between,
  its owner at 5 to 70 blocks. Parrots on shoulders while the player jumps, falls, swims, is hurt; a cookie. All of them: the glass room, 1,200 ticks, four times, for push and drag.
- **Set up, record, client:** the `bat` and `vex` rooms.
- **Settles:** the rows of these mobs and of `bee_nest` and `beehive`.

### C1. Commands

- **Set up:** `capture.py --commands`, a flat world, `Alice` online and operator, her chunk loaded, a world pack with `demo/a` (`say 1`, `function demo/b`), `demo/b` (`say 2`) and `demo/loop` (`function demo/loop`).
- **Do:** as commands for `command-script.txt` (the first block is #193's list, shortened):
  ```text
  setblock 0 -60 0 stone_slab ["top_slot_bit"=true]
  setblock 1 -60 0 stone_block_slab ["top_slot_bit"=true]
  setblock 2 -60 0 stone_block_slab ["minecraft:vertical_half"="top"]
  setblock 3 -60 0 wool ["color"="teal"]
  setblock 3 -60 0 wool ["wood_type"="oak"]
  setblock 4 -60 0 red_wool
  testforblock 4 -60 0 wool
  fill 4 -60 0 4 -60 0 stone replace wool
  setblock 5 -60 0 big_dripleaf
  testforblock 5 -60 0 stone
  setblock 6 -60 0 suspicious_sand
  testforblock 6 -60 0 stone
  give Alice stone 1 1
  give Alice wool 1 16
  give Alice diamond 1 5
  give Alice spawn_egg 1 130
  give Alice tallgrass 1 1
  give Alice white_wool
  clear Alice wool
  give Alice white_wool
  clear Alice wool 0
  setblock 8 -60 0 water
  setblock 8 -60 0 oak_fence
  clone 9 -60 0 9 -60 0 8 -60 0
  testforblock 8 -60 0 water
  function demo/a
  function demo/loop
  schedule delay add demo/a 5
  gamerule functioncommandlimit 3
  function demo/a
  spreadplayers 0 0 40 41 @e
  scoreboard objectives add o dummy
  summon cow 0 -60 0
  scoreboard players set @e[type=cow] o 3
  kill @e[type=cow]
  scoreboard players list
  weather rain
  weather thunder
  weather rain
  testforblocks 0 0 0 100 60 100 0 100 0
  tickingarea add circle 0 0 0 -1 bad
  tickingarea add 0 0 0 159 0 159 large
  setmaxplayers 5
  ```
  And these scenes: `/clone` of a chest, a sign, a command block and a fence in water, `replace`, `filtered`, `masked` and `move`; `/ride` in each mode with a pig, a boat and riders that are taken; `/structure save` and `load` of stairs, doors, rails and vines
  in all rotations and mirrors, with a cow and a chest, integrity 50 with a seed twice; `/damage` in each piece of armour is measured, `/kill` on a player and a mob with Protection IV, Resistance V and absorption is not; `/mobevent`, `/changesetting`, `/save hold`, `query`
  and `resume` before the hold's save is done; `/gamemode default Alice`, a changed default, a rejoin; `permission set` of a signed-in player; five players without a spawn point after `/setworldspawn` with `spawnradius` 10; `/dialogue` on an
  NPC out of range.
  - `/gametest create demo:room 5 5 5` with and without a creator name.
  - `/changesetting allow-cheats false` from the console, then `/give` and `/list` as Alice; `/changesetting difficulty peaceful` with a zombie beside her: does it go, and does a new client hear of the difficulty?
  - `/summon evocation_fang` with a pig on it, and `/summon elder_guardian_ghost`: what each does and when it is gone.
  - `/structure load` of a tower `layer_by_layer` and `block_by_block` over 5 seconds, with a chest, a torch on a wall and a cow in it: which block comes when; one into chunks nobody loads, with `/tickingarea` there afterwards and with a restart before; a fence into water with `waterlogged` true and false.
  - `/loot give Alice loot` of a table with an explorer map in a flat world.
  - A ticking area over new chunks of a natural world, nobody within 200 blocks, a restart, then a visit: are the mobs of world generation there?
- **Record:** `CommandOutput` with keys and parameters, blocks, the player's packets.
- **Settles:** the provisional texts of `commands`, and 16 `partial` commands.
- **Client:** can do it, but for the signed-in player, which needs an online server.

### M10. Ridden mounts and boats

- **Set up:** plain BDS, a rider and a viewer; a track with a slope, a step of a half and of a whole block, a two-deep pool, ice, honey, lava for striders.
- **Do:** get on from 1 to 7 blocks, with a wall between; hold each key, two keys, none for 40 ticks; jump keys held 1, 3, 5, 10, 20 ticks on the ground, in the air, on a slope; look around; get off beside a wall, over a drop, under a ceiling; two riders; the mount
  falls 10 blocks; dies; is hit. Horses, donkeys, mules, camels, striders, pigs, happy ghasts, nautiluses and boats on water, land and ice, up a waterfall, in a current. Untamed horses and llamas: 200 rides. Ten llamas in a caravan, one dropped. A skeleton horse trap: the bolt, the riders.
  Each mount's screen: `ContainerOpen`, the slots, a llama's carpet and chest.
- **Record:** the mount's packets to rider and viewer, `CorrectPlayerMovePrediction`, `SetActorLink`, actor data 56 to 60; in the first run the mount's place each tick with no input from the client, as the server moves it.
- **Settles:** the horse, camel, llama, strider and boat rows, `mobs.riding`; the seats of mobs are measured, a player's is not.
- **Client:** **cannot steer.** It needs `mount`, `dismount`, `vehicle` inputs (the predicted vehicle, its rotation, the paddles), a simulation of the mount, and reading its own link. The largest piece of tool work here, and the one with the most risk of correcting honest players.
  A recording of a real client on a horse and in a boat (`tools/client-diff`) would settle what a client reports.

### M15. Bosses and the deep

- **Set up:** script pack; `dimensions.py dragon` for the dragon; stone and wool rooms for sculk.
- **Do:** withers on each difficulty: growth, burst, health, hover, skull times, half health, blocks around it beside allow, deny and border blocks; bars. What #168 left of the dragon: arrow and sword on head, body and wing, crystals broken as it heals, a bottle beside a cloud, `mobgriefing` off, the experience of a
  first and a later one, a restart in each phase, four crystals on the portal, on the middle and the corner of each side, one of them broken during the respawn, a chest where the portal and a tower come back, everybody leaving the End meanwhile. Shulkers on slab, fence, glass, mud; their holder broken; a hit shut and open; 50 bullets at one alone and with five around. Crystals: every kind of hit, a chain of 20. Sensors: every event at 1 to 17 blocks, wool on one to six lines,
  a calibrated one at each input; shriekers, four warnings, and when they fade; a catalyst with each experience value; the warden from its rise to its dig, noises, smells, booms through walls.
- **Record:** tracked actors, `LevelEventGeneric` 2027 and 2035, the packets of one player, block power each tick.
- **Settles:** the rows of these mobs, the sculk blocks, `mobs.game_events`.
- **Client:** hits and shots yes. Long fights need many respawns: `effect ... instant_health` each second instead.

### B7. Blocks with a screen of their own

- **Do:** a lectern: put a book, turn pages 0 to the last and past it, two readers, a comparator on every page, a hit, from 1 to 10 blocks. Frames: put, turn eight times, hit in creative, a map, a comparator. Banners and looms: every pattern. Paintings on walls of 1 x 1 to 4 x 4, 200 each; the wall broken, an arrow, TNT, the saved record. Lodestones with
  one and 16 compasses, broken, asked for after a restart. Command blocks: every mode, delay and condition, a chain of 20, two due in one tick; where `~ ~ ~` is; `Version` in the saved block. Structure blocks: button and power, saved again after a restart. A crafter's switches. Statues with an axe, honeycomb and an empty hand. Copper doors with an axe, sneaking.
  A beacon on 1 to 4 layers, one corner missing, under glass, leaves, a slab, water, bedrock and stone: open it (`ContainerOpen`, the slots), pay with each item for each power, without destroying the item, with two, for a power the level has not; the player 19 to 52 blocks away on each side, below and 100 blocks above: every
  `MobEffect` with its duration, each sound, the block actor before and after, then take a layer, and break it. A conduit in water with 15, 16, 21, 28, 41 and 42 ring blocks: players in the water, in rain and dry at every 16 blocks, a zombie, a drowned and a cow within 8 and 9 blocks: `MobEffect`, hurts, sounds, the block actor.
- **Set up:** plain BDS, two players, one of them an operator.
- **Do too:** a plain trident, one with Loyalty III and an arrow at a painting: does the painting fall, and where is the trident or the arrow after 100 ticks.
- **Record:** `BlockActorData`, `LevelEvent`, sounds, the answers, the saved blocks.
- **Settles:** the rows of these blocks and their packets.
- **Client:** clicks yes; **lacks** `LecternUpdate`, `CommandBlockUpdate`, `StructureBlockUpdate`, `PositionTrackingDBClientRequest`, `PlayerToggleCrafterSlotRequest`: see the one order proposed in P1.

### M13. Villages

- **Set up:** `technical.py` groups `villages`, `village_player`, `night`, `cure` and `trading` are there; the player must stay within 128 blocks, or nobody takes a job.
- **Do:** a villager with a bed and a job site 15, 16, 17, 33 and 49 blocks away and 3 to 6 up or down; a job site without a bed; two villagers and one bed; a bed behind a wall. A village of two beds, then a third 32 and 33 blocks outside its bounds, and beds at 65, 80, 96 and 97: the saved `VILLAGE` records after each. 20 beds and 10 villagers: when and where golems come, with 7 and 8 working, one homeless.
  A player who hits a villager 14 and 15 times. Two villagers with bread and 2, 3, 4 beds. A farmer's day. `UpdateTrade` when fresh, after 1, 8 and 16 uses, a restock, a cure, with Hero of the Village I and V; each refused trade. Generated villages: who lives there; a trader and its llamas.
  Cats: 4, 8, 20 and 24 owned beds, how many come, where and how often, with a tamed one in the village; a black cat at midnight. A tamed cat 5 and 14 blocks from its sleeping owner: its place, flags and yaw, through a skipped night and an owner that gets up early, 30 mornings for the present. A villager without work for a day; a librarian with a bookshelf 2 and 4 blocks away; one in the open at dusk and in rain; two children for a day; a golem's night among three places; a fox 20 blocks outside a village at night: positions each tick. Which sound each job site makes at work. Two villages that grow until their bounds meet, and the `VILLAGE` records then. A cure with traders 8, 16, 32 and 64 blocks away: their `UpdateTrade`. A villager's way across grass beside a path, and over or round one block.
- **Record:** entities each tick, `UpdateTrade`, the village records.
- **Do too:** a wandering trader (`minecraft:scheduled`) whose first llama a player tamed by riding it on its lead and gave a chest with 10 stone, the second as it came; `minecraft:start_despawn`, the player 30 blocks away: is the tamed one still there, on a lead or off it, does its chest or a lead drop; then the player 60 blocks away.
- **Raid records:** `raid_restart` with a `between` and an `after` hook that print every record whose key begins with `VILLAGE_`, key and all, through `le_nbt.flat` (which names the tag types; `village_life.villages` drops both): the server stopped while the first wave gathers, during wave 2 and 100 ticks after the victory. The same hook for a village with a golem
  it made, a cat and a claimed bell: in which list each is, and what the bell's instance holds.
- **A world of ours in BDS:** played once with `village_world.py`: BDS keeps a village whose people name it in `DwellingUniqueID`, and takes one apart whose people do not. Both are written since. Again with a world of ours made after that: do both villages, every bed, job site, the bell, `last_worked`, the standings and the offers stay as they are without a patch?
  (Its cats go when the only player is 105 blocks away, as those BDS made itself do, and the village makes another.) Then `ours` on BDS's copy. Open: what the third, fourth and fifth trade tier give (the second gives 1), what the librarian's, leatherworker's and weaponsmith's job site weigh in `POI`, what the death of a golem of the village costs, and by which rule BDS moves the bounds of a village it has loaded.
- **The same villager twice:** a player with a standing of -5 in a village; one of its villagers is infected by a zombie and cured, twice: `S`, and the villager's `DwellingUniqueID` and `RewardPlayersOnFirstFounding`, after each turn. Ours counts the cured one as a newcomer (5 more each time, 10 at most).
- **An old flat world of ours in BDS:** a flat world whose saved chunks have their bedrock at y 0 and whose `FlatWorldLayers` begins with 64 layers of `minecraft:air` (ours writes it so, `LevelDat::raise_flat_layers`): start BDS on it, walk to new chunks and read their blocks from y -64 to 4 with `/testforblock`; the text again after the stop. Does the air raise the others, and does BDS keep it?
- **Sent by the world:** a world whose `schedulerWT` is written with a tick just ahead and 3 days, 40 times over: how often a trader comes, where, and what the record holds after each look; again with nobody online. A world older than 100 minutes (`currentTick` 130,000): when a patrol comes, how many it has, how it moves in its first five minutes, and whether one comes on Peaceful.
- **Around them:** an evoker behind a closed door; a vex in water, on a ladder and beside a player it does not fight (its head); an evoker's vex saved and loaded (whose it is in its record); a golem and its poppy (the actor events); a cat and a fish (how often `tempt` is heard); an outpost and a swamp hut at night for 20 minutes: what spawns, where, in which
  groups; zombie villager children with `find_mount` beside a chicken.
- **Settles:** `villager_v2`, `iron_golem`, `mobs.villages`, `mobs.raids`, `mobs.patrols_and_phantoms`, `crafting.trading`, evokers, vexes and outposts; M8 of the technical list.
- **Client:** watches and hits; taking a trade needs the stack request of I3.

### M11. Minecarts and armor stands

- **Do:** a cart, empty and with a pig, on slopes up and down, bends, unpowered golden rails, a detector rail with a comparator; two carts meeting at each speed; off the rails on ground and in air. A TNT minecart: lit by rail, fire, fall from 2 to 5 blocks, hit; its power at each speed; unloaded with its fuse lit. A hopper minecart's reach for items. What gets into a cart
  and a boat, what gets out, when (M10 of the technical list). An armor stand: clicks at eight heights with armour, a shield, a block, an empty hand; two hits 1 to 10 ticks apart; an arrow; redstone 0 to 15 for its pose; a dispenser.
  A cushion of each colour: clicked on top of, on the side of and under a block, on a slab, a fence and water, looking eight ways (yaw, variant, sounds); sat on, by a mob too; its block taken away; hit by a fist, an arrow, an explosion, fire, lava and `/kill` (what falls); fired from a dispenser.
- **Set up, record:** script pack, each tick. **Client:** `use` on an actor at a height: `interact` sends no click position yet.
- **Settles:** the minecart, rail and armor stand rows of #172 and #184.

### I1. Thrown things

- **Do:** a lingering cloud with a cow, a player and an undead beside, inside, above; six bottles; with Instant Health; with no effect. Pearls against a wall, a ceiling, into a hole one high. Wind charges at the feet, at a wall, near doors, buttons, candles, bells, a flying creative player; a fall afterwards from 5, 10 and 20 blocks. Rockets of flight 1 to 3, 200 each; with stars beside a
  cow at 1 to 6 blocks; under a roof; two in a glide. Eyes of ender, 100: way, life, shattering. Bows with every enchantment at three draws; tipped arrows on a player. Fishing: 200 casts with Lure 0 to III, under a roof, in rain; a bite's length; a hook in a cow, an item, a player, four and ten blocks deep, 30 to 40 blocks away, its owner asleep, changing the held item; the hook's exact height in every tick for 200 ticks after it lands, in still water one, two and three deep and in flowing water, without its movement thresholds (the scripted world reads it), and the angler's flags in the ticks around a cast.
  Each projectile at a chorus flower, a decorated pot with sherds and a dripstone (tridents at three draws), by a survival, an adventure and no player, with `projectilesCanBreakBlocks` and `mobGriefing` on and off: what breaks, what drops, where the arrow ends.
- **Set up, client:** `script.py` as in `throwables*.txt` and `fishing_fixture.py`: can do it.
  Each cart and a boat pushed into a cactus, a lit campfire and onto magma for 200 ticks: whether it is hurt or breaks (here none of them does anything to a vehicle).
- **Record:** projectiles each tick, effects, sounds, `LevelEvent`, rod wear.
- **Settles:** `player.fishing`, `area_effect_cloud`, `fireworks_rocket`, `wind_charge_projectile`, `eye_of_ender_signal`, bows and crossbows.

### I2. Blows

- **Do:** the `pvp` job and `/damage`: each melee enchantment at each level against a player, a cow, an undead, a spider and a cod, dry, wet and in snowfall; Fire Aspect and Flame ticks; Thorns 500 hits per level; Breach and Density; Protection of each kind at levels I to IV on one piece (measured only at the cap); Mending with five damaged pieces; Wind Burst heights; mace falls of 1 to 30 blocks, through a cobweb, honey, berries, a bubble column, water, lava,
  a ladder, a teleport, under Slow Falling; critical hits, Strength and Weakness on a mob; a hit that absorption takes whole; `SetLastHurtBy` for hits of mobs and arrows. An enchanted book as a weapon.
- **Client:** can do it: `pvp_items.py` needs the items.
- **Do too:** a mace smash of 2 and of 8 blocks with a pig 1, 2, 3 and 4 blocks beside the target and a tamed wolf there: position each tick, particles.
- **Settles:** `crafting.enchantments`, `player.combat`, `player.damage_sources`, `mace`.

### I3. Stations, maps and the crafting grid

- **Do:** anvil: work of 35 to 45 levels, each material on each tier, 200 uses for wear, books of each weight, a name of 30, 31 and 50 characters, creative. Grindstone: 100 grinds per enchantment, a curse, a book, two halves. Enchanting table: every position of 15 shelves, a carpet and a torch between; the sword left inside on closing, leaving, dying and stopping. Loom, cartography table, smithing trims. Copying a book, a banner and a map in the grid.
  Repair of two halves, enchanted and not. Fireworks with every shape and dye. A craft that takes only part of what it made (D15), and one that asks for all of it onto a stack with too little room (4 planks onto 62): refused, or the rest gone, and is the log used up; the same from the book, a stonecutter and a trade. Items on the cursor and in a grid when the server closes the window (the table broken, the mount gone, spectator), at a death without `keepInventory`, a change of dimension and a rejoin; crafts that make two things; a recipe-book craft of one and of 64. Maps: draw one of a flat patchwork of every block, on a slope, over water; two players on it; zoom it; the saved record.
- **Client:** **lacks a general `ItemStackRequest`** (`take`, `place`, `swap`, `drop`, `consume`, `craft`, `grind`, `rename`, `loom`, by container and slot) and memory of the open window's slots. #181's list format defines exactly this; it also serves B4, M13 and the comparison below.
- **Record:** requests and answers, the stacks with NBT, `ClientboundMapItemData`.
- **Settles:** the `crafting.*` systems and `player.maps`.

### I4. Bundles

- **Set up:** a creative operator A and a survival player B beside a chest; A gives B two bundles, 64 stone, 16 ender pearls, a diamond sword, a red shulker box and red dye.
- **Do:** B opens its inventory with the first bundle in slot 0; puts 20 stone into it from the cursor, then from a slot; 16 pearls into one that has 1 stone in it; the sword and the
  box into it; the bundle into itself; the second bundle, with 40 stone in it, into the first; takes the item that went in first, then the last; closes. Dyes the full bundle.
  Uses it in the air once, then holds the button for 60 ticks. Puts it in the chest, where A takes a stone out while B looks. Throws it; picks it up; dies with it; joins again with it.
  A throws one with 20 stone into lava, onto a cactus and beside a primed TNT.
- **Record:** every `InventoryContent`, `InventorySlot`, `ItemStackRequest`, `ItemStackResponse` and `ContainerRegistryCleanup` with container names, dynamic ids and the bundle's NBT: when does an
  item first carry an id, is the id the same after a move, a drop and a join, which slot does the client name for a new stack, and does the item that others are sent show what is in it. The saved
  player record. What lies on the ground after lava, cactus and blast.
- **Settles:** the four guesses in every `*bundle/bundle` row, `ContainerRegistryCleanupPacket`, and [decision 0143](../decisions/0143-name-a-bundles-container-by-its-stack-id.md).
- **Client:** cannot name a dynamic container yet. The unmodified game through the relay can.

### B15. A chest set between two others

- **Set up:** two chests two blocks apart that face north, east, south and west, along the side they can join on; the same with trapped and copper chests.
- **Do:** place a third of the kind in the gap, looking so that it faces their way, standing and sneaking.
- **Record:** `pairx`, `pairz` and `pairlead` of all three.
- **Settles:** which neighbour it joins. Known for north: the one to the east. Ours takes the one clockwise for the other three, as Java Edition does.
- **Client:** can do it.

### B14. Clicks: repeaters, comparators, and what deny and border blocks stop

- **Set up:** a repeater and a comparator on stone, each once in the open, once over a deny block and once inside a border; a jukebox with a disc.
  A frame with an item, a composter, a door, a chest and a dragon egg, each once over a deny block and once above a border block; a world spawn with `spawnRadius` 5 and a wall of border blocks two blocks beside it.
- **Do:** click each with an empty hand, with a stone and sneaking with a stone, the composter with seeds: in survival, in adventure mode, as a visitor and as an operator in creative. Click the jukebox with a stone. Kill the survival player 40 times and join with ten new ones at the walled spawn.
- **Record:** `repeater_delay` and `output_subtract_bit`, the sounds by name, whether the stone is placed, what the client is sent when it is refused.
- **Settles:** the comparator's click (ours is the public reference), and who may turn either where nobody may build (`block_use.rs`: ours asks for doors and switches alone); which clicks a deny or border block
  stops at all (`nature/zones.rs`), where the egg goes, and whether anybody spawns beyond a border.
- **Client:** can do it.

### B13. Vaults

- **Set up:** a vault and an ominous one on a floor, nobody within 20 blocks. Beside them a trial spawner with a blaze from a spawn egg, and an ominous one; one of each state 0 to 5 set by command, and one of a trial chamber (`/locate structure trial_chambers`).
- **Do:** walk a survival player up to each in steps of a quarter block and away again, from the side and from above; the same as spectator, in creative and dead; then use a trial key, a second one, and an
  ominous key on the wrong vault.
- **Record:** `vault_state` tick by tick with the player's place, `BlockActorData`, sounds, what comes out.
- **And:** beat the trial spawner alone and with a second player, watching `trial_spawner_state`, every mob with its tick and place, `BlockActorData`, what comes out and when it starts again. Stop the server before the first player comes, in the middle of a fight, while it pays and while it rests, and read each spawner's saved block actor: every tag with its name and type.
- **Omens:** a player with Bad Omen I and III, and one with Trial Omen, comes to a spawner that waits, fights with two mobs out, rests, and is ominous already: `ominous`, the effect with its time, the mobs that were there, `MobEffect`, `LevelSoundEvent`, and what it is after the next rest. In the ominous fight every ominous item spawner: its `AddActor` and all that is sent of it (how it shows its item), where it hangs, how long, what comes out and how fast, with a roof two and four blocks up.
- **An ominous fight** of zombies, one of skeletons: what each wears and drops, `LevelEvent` 3611 to 3616 and 9811 to 9813 with place and data.
- **Settles:** from where and how fast a vault wakes and sleeps (`block_update/vault.rs`: 4 and 4.5 blocks, once a second), what keys do, and under which names BDS keeps a trial spawner's mob, players and rest (`block_update/trial_spawner.rs` leaves such a record alone); the omens of `player.status_effects`.
- **Client:** can do it.

### B12. Shelves

- **Set up:** the `placements` job: an oak shelf in each of the four directions, a hopper above and one below another; five shelves in a row with a lever behind each; a comparator behind one.
- **Do:** with 5 stone in the hand click the front at 0.1, 0.3, 0.34, 0.5, 0.66, 0.7 and 0.9 across and at 0.2, 0.26, 0.5, 0.74 and 0.8 up; with 3 stone on a third that has 5; with an empty hand; sneaking; in
  creative on an empty and on a full third. Nine kinds in the hotbar, then click with one, two adjacent, three, four and five levers on, thrown from the left, from the right and from the middle
  out; take the middle lever off; break the middle shelf. Stone in the upper hopper.
- **Record:** the hotbar, `BlockActorData` (`Items` with empty places?), the three states of each shelf, sounds by name, the comparator's output, the hoppers.
- **Settles:** the 13 `*_shelf` rows.
- **Client:** can do it: `use-on` with a click position is the only new order.

### B9. Bookshelves, pots and brushes

- **Set up:** the `placements` job. A chiseled bookshelf in each direction with a comparator behind; three decorated pots, one placed from an item with `sherds`, with a comparator, a hopper above and one below;
  suspicious sand and gravel, some by `/setblock`, some in a desert well and a trail ruin found with `/locate`.
- **Do too:** four sherds and bricks in the grid, a different one in each cell: the NBT of the pot and of its block. A composter with a hopper above, beside and below.
- **Do:** a book, an enchanted and a written one into each of the six places, then out again with an empty hand and with a book in it. Stone into a pot 1, 2 and 64 times; a diamond on top; an empty hand;
  a hopper with stone above it; break one with each kind of tool, by an arrow and by a wind charge. Brush: hold the button on one block for 200 ticks; single clicks 5, 10 and 20 ticks apart; three
  strokes and then nothing for 100 ticks; break and undermine a half-brushed one. Then 50 blocks to the end with one brush.
- **Record:** `books_stored` and the comparator for each place; `BlockActorData` with its keys; the pot's `animation`; `brushed_progress` tick by tick, how often the client sends a click while the button is
  held, sounds, the brush's wear and where the find falls.
- **Settles:** `chiseled_bookshelf`, `decorated_pot`, `suspicious_*`, `brush/brush` and `brush/durability`.
- **Client:** needs a click position (as B12); holding a button on a block has to be seen from the unmodified game.

### I5. Spears and thrown tridents

- **Set up:** the `pvp` job on a flat stone field: a survival player with an iron and a netherite spear, a plain trident and one each with Loyalty I to III, Riptide I to III, Channeling and Impaling V; cows at 5, 10 and 20
  blocks; a pool; `/weather thunder`. For the mobs: a husk, a zombie, a piglin, a zombie pigman and a zombie villager, each given a spear by `/replaceitem`, 12 blocks from a player who stands still.
- **Do:** hold the spear out and run at a cow walking, sprinting, on a horse and in an elytra glide, and stand still while the cow is pushed onto it; run through three cows in a row; hold it for 20 s; Lunge I to III with 6 and
  with 7 food points, in water, riding and at a player. Draw a trident for 5, 9, 10 and 40 ticks and let go; hit a cow, a wall, two cows in a row; pick it up; throw one with a single point of durability left; with Loyalty
  hit, miss and throw into the void, then die or leave while it is out; Riptide in water, in rain and dry, past a cow; Channeling at a cow and at a lightning rod in the storm, under a roof and in rain. A thrown trident, then a server stop.
- **Record:** damage, motion and position each tick, the held stack's `Damage`, food, `ActorEvent`, `LevelSoundEvent`, actor flags while charging and spinning; each mob's position and flags for 400 ticks.
- **Settles:** the `*_spear/kinetic_weapon`, `*_spear/durability` and `trident/*` rows, five `behavior.use_kinetic_weapon` rows and the tridents' part of `crafting.enchantments`.
- **Client:** can hold an item and let go; what the unmodified game sends for a jab that pierces, and while a Riptide carries it, has to be seen through the relay.

### B10. Power from what is open or plays

- **Set up:** a trapped chest, single and double, with dust on each side, a lamp under the stone below and a comparator; a dragon and a piglin head beside a lever, on the floor and on a wall; a jukebox with dust beside it, a
  comparator behind, a hopper above and one below; four copper golem statues with a comparator behind.
- **Do:** one player, then two, open each half of the chest and close it; the lever on and off; each disc once to its end, into the jukebox by hand and by the hopper; a statue turned through its four poses, then broken by hand, by a
  pickaxe and by TNT and placed again, one of them made by a real golem with a name; lightning on a weathered one.
- **Record:** the power of the dust each tick, `BlockActorData` of the heads, the jukebox and the statues, the comparators, the ticks each disc plays, the NBT of the dropped statue.
- **Settles:** `trapped_chest`, `dragon_head`, `piglin_head`, `jukebox` and the 8 `*copper_golem_statue` rows.
- **Client:** none needed but two players who click.

### M16. Pistons with a block in the way

- **Set up:** the `pistons` scenarios. A piston facing east, one facing north, one facing up and one facing down, each with one free cell in front of its head and a stone block behind that cell.
- **Do:** in the free cell a cow (no AI, `/summon`), a chicken, a player and a dropped item, one at a time and a cow with an item; power the piston, wait 20 ticks, take the power away. Again with the stone one block farther, with a
  slab and a fence in place of the stone, with a slime block on the head, and with a plain block that the piston pushes into the cell. The downward one also over a mob that stands on the ground.
- **Record:** position and motion of the actor and the item each tick, damage, `on_ground`, and where each ends when the head goes back.
- **Settles:** the provisional text and the unmeasured directions of `systems:world.pistons`.
- **Client:** none needed.

### K1. Packs and `server.properties`

- **Set up:** nothing. `tools/bds-sweep/packs/` has the packs and `tools/bds-sweep/scripts/packs-*.txt` the scenes; `player_script.py` puts the packs into a new world, lists them and plays the scene:
  `python tools/bds-sweep/player_script.py tools/bds-sweep/scripts/packs-order.txt --label packs-order`. Each file's head says what to read.
- **Do:**
  1. `packs-order`: two packs with the same loot table, recipe, item and entity, and a third pack for game 1.99.0. Which of the first two counts, and does the third stop the world?
  2. `packs-new`: a pack with new items, entities and blocks. Their network numbers and the order they are given in, the base identifier and spawn eggs of entities, component data, the names `/give`, `/summon` and `/setblock`
     take, groups in the creative menu, attributes of an entity without a class, how a block with states, permutations and traits is announced and numbered, a vanilla item replaced with and without a document of its own.
  3. `packs-version`: the world lists 1.0.0 of a resource pack that is 1.1.0, and 9.0.0 of a behaviour pack that is 1.0.0.
  4. `packs-seed-hello`, `-glacier`, `-large`: `RandomSeed` in `level.dat`.
  5. `packs-idle`: seven players, each with one kind of activity, and a timeout of a minute.
  6. `packs-cameras`: a camera with aim assist of its own, a spline in each of the two folders, spawn rules, and items and blocks with `block_placer`, `throwable`, `replaceable` and `redstone_conductivity`. What the join and
     `play_spline` send, which folder counts, and what the content log says of the documents. A real client then switches between the cameras: its `ClientCameraAimAssist`, the answer, `/aimassist set` before and after,
     and whether `CameraAimAssistActorPriority` comes when an entity of the preset's categories is near.
  7. Without packs, one start each: `allow-cheats=false` (an operator's `/give`, `/list` and `/kick`, a command block with `/say`), `chat-restriction=Dropped` and `=Disabled` (chat, `/me`, `/tell` and `/say` of an operator and of a member),
     `force-gamemode=true` (a rejoin after `/gamemode`), `allow-player-joining=false` (the packet the client gets).
- **Record:** the captures, `bds.log`, `phases.json` and `level.dat` of the output folder.
- **Settles:** the provisional texts of `systems:platform.addons`, `platform.resource_packs`, `interface.camera`, `commands:aimassist` and the camera packets, and those of `platform.server_config`.
- **Not in the scenes:** the same pack in two folders, files whose name starts with a dot, and a key that is in `server.properties` twice. They are cheap by hand.
- **Client:** can do it: every order is one it has, but for the cameras of `packs-cameras`, which it does not report. Those need a real client.

### K2. Where BDS listens

- **Set up:** two BDS folders on one machine with IPv6. No packs, no world of note.
- **Do:**
  1. `transport=raknet`, `server-port=19140`, `server-portv6=19141`, `enable-lan-visibility=true`. Ping all of 19140, 19141, 19132 and 19133: the two ports and the GUID in each pong. Then join at 19132 and at 19133: is the player let in, or is
     the port only for finding the server? The same with a full server and with a player who is banned or not on the allow list.
  2. The same with `enable-lan-visibility=false`: 19132 and 19133 must be silent.
  3. Start a second BDS (`server-port=19150`) beside the first, both with `enable-lan-visibility=true`; then one whose own `server-port` is taken. What the log says, and whether each goes on.
  4. The same start on a machine with IPv6 turned off.
  5. BDS 1.26.71 with `enable-lan-visibility=true`: what it answers at UDP port 7551 (the two flags for sign-ins and the nonce), and whether `online-mode=true` takes an offer from there that has no identity.
     The ports and `GET /v1/join` are measured (`nethernet-bds-1.26.71.md`).
  6. Minecraft itself against our server, by address and from the list of the local network, with `online_mode` on and off. Cinnabar's dialer connects.
- **Record:** the pongs as bytes, `bds.log`, the list of open ports.
- **Settles:** the provisional texts of `systems:platform.server_config` about listeners.
- **Client:** any for 1 to 4; 6 needs the game.

### N1. Packets nobody has triggered

- **Play it** (this is the one place that says how; both runs take one BDS slot, about 15 minutes with `BDS_RUNTIME` and `BDS_PORT` of that slot set, and
  the runtime's venv as `python`; they remove the harness's own world `bds-extractor-1.26.51` first and at the end):
  ```sh
  cargo build -p bds-extractor                                        # target/debug/bds-extractor.exe, which the probe starts
  python tools/bds-sweep/protocol_probe.py open-rows OUT              # about 11 minutes, OUT must not exist
  python tools/bds-sweep/protocol_probe.py book OUT2 book             # about 2 minutes: when a book sends six block updates
  python tools/bds-sweep/commit_protocol_fixtures.py --no-client-data --answers \
      open-rows=OUT/cheats open-rows-no-cheats=OUT/no-cheats book-blocks=OUT2
  ```
- **What it does:** a world with cheats, in which an operator and a member stand beside each other and each sends every packet nobody has sent BDS yet,
  one question at a time; the member leaves and joins again under a score; the console starts `/wsserver` against a listener of ours. Then a world
  without cheats and the member alone. The questions are the lines `# ...` of `tools/bds-sweep/scripts/open-rows-host.txt` and
  `open-rows-guest.txt`; a test of `bds-extractor` reads every packet in them.
- **Good output:** `OUT/cheats/` has `host`, `guest` and `guest-back`, `OUT/no-cheats/` has `guest`, each with `packets.jsonl` and, when its script came to its
  end, `steps.json`. The last line is `extractor exits {...}`, all 0; **`cheats/host` may be 1**, as its last question may get it disconnected. In
  `cheats/host/packets.jsonl` a `RemoveActorPacket` and later a second `AddPlayerPacket` show that the member left and came back. `cheats/console.json` has three
  `wsserver` lines; an empty `cheats/websocket.json` is an answer (BDS connects to nobody). **A session without `steps.json` stopped early:** its
  `extractor.log` names the line; if BDS refused a packet (`PacketViolationWarning` or a `Disconnect` right after it) that is an answer: keep the run, take
  the line out of the script and play it once more.
- **Fixtures:** the last command writes `crates/bds-extractor/captures/1.26.51/protocol/{open-rows,open-rows-no-cheats,book-blocks}/<session>/`:
  every packet after the join both ways but chunks, movement and clocks, `timeline.json`, `steps.json`, and beside the sessions the scripts,
  `console.json` and `websocket.json`. Commit them as they are; the lane of the protocol rows reads them from there.
- **It asks:** `SimpleEvent` 1, 2 and 3; `UpdateClientOptions` with each graphics mode and with the filter on, then a line with a word it catches;
  the start of an item use; a sound, a bite, hearts and a death of the client's own; `MapCreateLockedCopy` of a map nobody has; a pack's setting;
  inventory tabs of 2 and of 99; another player made an operator; survival picks of a cow 2 to 16 blocks away; an NPC looked at and opened; `/ride`
  in each mode; `/replaceitem` on a horse, a donkey and a llama; a player with a score that leaves and comes back (`SetScoreboardIdentity`); 60
  swings and 60 lines in a second; a disc that a hopper puts into a jukebox beside a player (`RecordStarted`); the name of the structure beside and in the pieces of an outpost and of trial chambers; `/wsserver` from the console
  against a listener of ours; a loading screen nobody asked for.
- **Settles:** the `provisional` texts of 14 rows of `protocol` and of `ride`, `replaceitem` and `wsserver`, and three open rows (`BookEdit`,
  `SetScoreboardIdentity`, `LegacyTelemetryEvent` in part).
- **Not in it:** `ClientMovementPredictionSync` (its bytes are a whole body's attributes: from a recorded vanilla client), `SubClientLogin` (a second
  signed login: `protocol_probe.py split-screen`), a point that a bed set, preloading areas joined at once.
- **Client:** can do it.

### N2. What the packet rows still ask

None of 1,622 recordings has a `Transfer` but `/transfer`'s, or a `MovementEffect` but a firework's.

- **Answered** (`protocol/rows-3`, `rows-3-score`, `rows-3-renamed`): `reload` and `reload all` make nobody join again; a player with a score who comes back, under its old name or a
  new one, keeps the score and its entry number, and nobody is sent a `SetScoreboardIdentity`.
- **Dolphins** (`MovementEffectPacket`, needs `tools/movement-diff`, as a player that stands is not pushed): a pool 8 deep and 40 long, a player that sprint-swims straight on for
  200 inputs, once alone, once with a dolphin summoned 2 blocks beside it, once 9 and once 12 blocks away, once with depth strider III; then one that only walks through the water
  beside it. Read: the packet with its duration and tick, the speed each input, how long it goes on after the dolphin is gone.
- **Geysers** (`MovementEffectPacket`): a player that stands, one that swims and one that glides over a geyser over magma under 1, 3 and 6 blocks of water, through a whole burst: the
  packet, its duration, the height each input. Beside the cow, the item and the boat of B5a.
- **Cauldrons** (`LegacyTelemetryEventPacket`): one use at a time with a second between: water in and out by bucket and by bottle, lava, powder snow, each of three dyes, a leather
  piece dyed and washed, a banner washed, a potion in and out, an arrow tipped. Read: the event of each, whose numbers are not understood.
- **Settles:** the rows named, but for the achievements (P1).
- **Client:** can do the first; the pool and the geyser through the movement tool.

## Sessions that settle contraptions and glitches

They close few rows (`world.redstone`, `world.dimensions` and `world.explosions` are `partial` for other reasons too), but they are part of the
finish line: every line of the technical list `measured`.

| Session | Questions | Scenes | Harness |
|---|---|---|---|
| X1 Redstone | R2, R3, R4, R6, R7, R8 | Pistons with containers, 12 and 13 blocks on slime and honey, pulses of 1 to 4 ticks; observers on portals, water, crops, cauldrons, note blocks; every position beside and above a piston, powered one at a time; a comparator behind every container and block with a level; water, rails, torches and beds pushed; the order of the chunks in a tick with a player and a ticking area at once (sand let go in both in one tick, 200 times: one random order or one after the other); a piston whose move ends in the tick a hopper beside it takes from what it lands, 200 times: always first or in the random order; powered TNT and a powered dropper that another block takes the place of in the tick between; what the order of command blocks due in one tick hangs on, how many the chunk holds or where they stand: two impulse blocks due together alone in a chunk and beside 10, 30 and 56 that never run, and two to nine repeating blocks at other places than in `order_commands_few`; a ring of repeaters and a clock of observers over a restart, tick by tick; a circuit half in a chunk that is not loaded; the columns a client is sent at radius 4 to 12 (one client, ten joins each) | script pack; no client |
| X2 Portals | T1 to T4, T8, T9, T11 to T13, P5 | What #168 left of Q7: riders, leads, sitting pets, a crowd of 30, health, effects, name, speed and owner afterwards; each projectile through a Nether portal, an End portal and a gateway; portals of 2 x 3 and 21 x 21 at `randomtickspeed` 1 and 1000 per difficulty; how long an arrival keeps chunks loaded; sand, a dragon egg and concrete powder into an End portal; beds and anchors in each dimension, two players dead at once on an anchor of one charge and one that leaves while dead, with `respawnblocksexplode` on and off; a player's bucket, cauldron and broken ice in the Nether; `is_brightness` and `is_daytime` of a mob in each; spawns in a fortress | `dimensions.py travellers` and the script pack |
| X7 The End's doors | - | A ring of twelve frames with one, then two, turned away, and one filled last from each side; a frame of an open ring taken away by a player in creative, by `/setblock` and by TNT; a boat with a cow, a ridden pig and a minecart into an End portal and into a gateway; a cow, an item and a minecart into the exit portal; the way home with a bed, with a bed that is gone and with an anchor as the spawn point; the player killed, or walking out of the portal, while the credits run; two cows and five items into one gateway in one tick; arrows, snowballs and tridents at a gateway's side; a cow at the edge of a portal and of a gateway, with its box in and its feet out; the first gateway used, left for a minute and used again on ground that slopes, for the block its exit moves by; a gateway set by a command; a chest with items where the next platform, and where the way back's frame, will be | `dimensions.py end` and `gateway` |
| X8 Eyes of ender | - | At seed 12345, thrown 1,000, 200, 20 and 5 blocks from a stronghold: `AddActor` and every move, when it ends, how many of 100 shatter, with what event and sound; in the Nether, the End and a flat world | one client |
| X3 Cannons and items | P6, P7, P8, M6 | Four pearls in one tick; pearls, arrows and items beside one to 20 TNT, wind bursts and pistons, their speed each tick; arrows on buttons and strings; tridents with Loyalty and Channeling; items that merge, are taken by a hopper, a mob and a player in one tick; five minutes in a chunk that ticks and one that does not | script pack, one client |
| X4 Doubling | D1 to D9, D12, D14 to D16, D18 to D20 | The step lists of [the comparison](#the-same-random-steps-on-both-servers), then one scene for each that shows a difference | needs the client of I3 |
| X5 Stops and kills | D8, D11, D13, D17 | A world with everything in flight (items, orbs, sand, TNT, arrows, a trident, a moved chest, a brew, a queued function): `stop`, a kill of the process at 0, 5 and 30 s, an unload; how often BDS writes a running world, and in which order; `tools/bds-sweep/old_chunks.py` in a natural world: what comes below y 0 of a chunk from before 1.18 | `restart` group; a kill needs `bds_runtime.py` to allow it |
| X6 Movement | #131 and "Not measured" in the movement notes | Riptide, dolphins, standing on boats and shulkers, freezing in powder snow. A pitch of 120 and -320: what a second client is told of it, and a snowball thrown at each; a walk at yaw 1000 and 1e9, and a head yaw of 1000 and 1e9 as the second client is told it | `tools/movement-diff` |

## Answered already: do not ask again

| Where | What |
|---|---|
| [gameplay-values](gameplay-values-bds-1.26.51.md) (#171; copied by #187) | What zombies, spiders, silverfish and wither skeletons hit through; enderman teleports; infested blocks; concrete powder; creeper damage; growing light; locked recipes; enchanting requests; armour by cause; equip sounds |
| `dimensions-bds-1.26.51.md` on `parity/measure-dimensions` (#168) | The exchange, chunks, bad answers, frames, linking, waiting (T2, T5 to T7), most travellers (T1 in part), pearls and stasis chambers (P1 to P4), water, death and beds, clock and weather, lava, sleep, selectors, Nether spawning, idle dimensions, the End's platform (T10), pillars, gateways, the dragon's course, bar, perches, breath and egg |
| `technical-bds-1.26.51.md` on `parity/measure-technical` (#189) | The order of a tick, the edge of the simulation distance, saving and loading, ticking areas, random ticks (L1 to L6); two pistons and one gap (R1); hoppers and hopper minecarts (R5); how high mobs sit; a villager's night; the 128 blocks of a village's player; blocks that close on a player; straight rails |
| `player-movement-measurements-bds-1.26.51.md` on `parity/measure-movement` | Sprints, swimming, the surface, currents, bubble columns, falls on beds, slime, hay and honey, crawling |

Texts that still stand in rows although one of these answered them: `backlog.py session answered`.

## When is parity finished

When `python tools/parity-backlog/backlog.py finish` prints the right column, on `main`:

| Number | Now | Finished |
|---|---:|---:|
| rows that apply | 11199 | |
| **checked**: the next two lines | 1856 | all of them |
| verified | 1843 | all but the next line |
| done, shown to need no recording | 13 | the rest |
| done, recording named but not verified | 512 | 0 |
| done, only our own tests | 6474 | 0 |
| of them the Java generator, without frames of Java Edition | 444 | 0 |
| rows with provisional values | 1586 | 0 |
| limits of ours still in provisional, for `settle.py` to move | 0 | 0 |
| partial | 797 | 0 |
| missing | 108 | 0 |
| provisional texts for BDS | 1575 | 0 |
| provisional texts answered on a branch, not copied | 8 | 0 |
| questions without a session | 0 | 0 |

The number of texts goes **up** as features land: that is honest, and not a step back. And two numbers the script does not know:

- every line of [technical-behaviours-to-confirm.md](technical-behaviours-to-confirm.md) is `ours`: measured, and a test of ours does the same;
- the comparison below runs 1,000 lists of 400 steps with no difference that BDS's own runs do not show among themselves.

**Shown to need no recording.** A `done` row says so with the field `no_recording`, one of two reasons that `parity check`
proves, and limits of ours have the field `limits`: see [the README](../parity/README.md#when-is-a-row-finished) and
[decision 0138](../decisions/0138-count-a-row-as-finished-only-when-it-was-checked.md). After merging lanes that wrote rows
the old way, run `python tools/parity-backlog/settle.py`, read its list, and run it again with `--write`.

### What no recording of a server can show

A server's packets say what it sent, not what a player sees. These stay open even at zero in every line above, and need a person
with the real client, or a recording of one:

- what the client draws from our packets: screens (villager, horse, lectern, loom, NPC, maps), boss bars, particles, animations, a rider's place on its mount, skins and capes;
- how it feels: rubber-banding, the first ticks on a boat or a horse, block breaking at 100 ms, hits on a moving player, the loading screen between dimensions;
- what a real client sends that ours only imitates: the three move vectors with two keys, the predicted vehicle, the answers to `ChangeDimension`, copies in the crafting grid, touch and controller input;
- sounds the client plays by itself, so that ours would be heard twice.

Proposal: a walk of about an hour per release, the same list of about 60 steps on BDS and on our server, filmed side by side, and
recorded through `tools/client-diff` so that what the client sent becomes a fixture.

### The same random steps on both servers

[Decision 0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md) wants the same random step list played on both servers. The first half exists on
`security/item-conservation` (#181, `docs/research/item-conservation-audit.md`): `steps.rs` turns a seed into plain text, one `TICK WHO ACTION` a line, that knows none of our types;
our driver plays it through packets and writes the end state as a table. BDS's half is not built. In this order:

1. **Player for BDS.** Teach `bds-sweep-client` the missing actions of that format: `open`, `request`, `trade`, `respawn`, `leave` and `join` in one process, and `--script` with several players. I3, B4 and M13 need `request`
   anyway. Ask BDS first whether a click counts a tick after a `/tp`, and a request in the tick of its `open`.
2. **One end state.** Stop BDS, read its world (`leveldb_read.py`, `le_nbt.py`), and write the same lines as ours: items by place, mobs by kind and health, blocks of the room, each player's health, food, experience, effects.
3. **Noise first.** Play each list three times on BDS. What differs among those is chance and is masked; what is left is compared with ours. So a difference is a lead, and a shorter list that still shows it is the finding.
4. **Shorten by machine.** Drop halves of the list while the difference stays. The rest becomes a scene in a session above, or a test of ours when BDS is right, or an entry in the register of
   [decision 0114](../decisions/0114-choose-rules-and-protection-not-single-switches.md) when it is a glitch.
5. **More than items.** The same generator with other vocabularies, each with its own room: *redstone* (levers, pistons, observers, hoppers; the blocks each tick, by script pack, no client), *blocks* (place, break, water, bone meal), *mobs* (feed, hit, lead, ride; counts and
   health only, as their ways are random), *commands* (the captured grammar with random arguments; outputs word by word) and *movement*, which `tools/movement-diff` already does.

Redstone and commands come first: both servers are deterministic there but for the orders L1 and R1 name, neither needs new client orders, and a night of 1,000 lists asks more questions
than anybody can write down.

## What the tools need, once

| Piece | Sessions it opens |
|---|---|
| Nothing more: the client sends any packet (`!packet HEX`, with ids and places filled in) | P1, B7, N1 |
| A general `ItemStackRequest`, and memory of the open window's slots | I3, B4, M13, X4, the comparison |
| A reader that turns N saved pads into a distribution, for BDS and for our generator | W1, W2, B5's trees |
| Steering: `mount`, `dismount`, a predicted vehicle, a simulated mount | M10, the nautilus of M7 |
| `interact` with a click height | M11 |
| Enchanted gear in the movement harness | X6 |
