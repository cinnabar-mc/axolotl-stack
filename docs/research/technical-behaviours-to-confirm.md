# Technical behaviours to confirm on BDS

Contraptions players build depend on details no feature list mentions. This is the list of those details, so that each
one is measured on BDS 1.26.51 and then copied ([decision 0110](../decisions/0110-parity-first-then-speed-then-java-rules.md)).

**Nothing here is a fact.** Each line is a question that players' contraptions raise. Editions differ, versions differ, and
public descriptions are often about Java or an old release. `Status` is `open`, `measured` (with the fixture), or `ours`
(measured, and our server does the same, with the test). Add a line whenever a contraption comes up; one line per question.

How to measure: `tools/bds-sweep`, one scenario per question, twice, as in
[docs/guides/tools.md](../guides/tools.md). A contraption is built from commands, so that its state is known.
Which questions share a world and a run: [verification-backlog.md](verification-backlog.md).

## Pearls and projectiles

| # | Question | Used by | Status |
|---|---|---|---|
| P1 | A pearl floats in a bubble column: height, period, how long | stasis chambers | open |
| P2 | A trapdoor or piston ends the float: tick of the teleport, place, damage | stasis chambers | open |
| P3 | The same with the thrower far away, the chunk unloaded and loaded, after a rejoin, a restart, a death | long-range recall | open |
| P4 | The same with the thrower in another dimension | recall from the Nether | open |
| P5 | Which projectiles pass Nether portals, End portals and gateways, with which speed and thrower | pearl cannons, item transport | open |
| P6 | Several pearls landing in one tick | recall banks | open |
| P7 | Pearls and arrows pushed by TNT, wind bursts and pistons; speed limit; chunks crossed in one tick | cannons | open |
| P8 | Arrows on wooden buttons and tripwires, tridents with Loyalty and Channeling through portals | trident killers | open |

## Portals

| # | Question | Used by | Status |
|---|---|---|---|
| T1 | Who passes: items, orbs, mobs with riders, on leads, sitting pets, boats and minecarts with cargo, falling blocks, primed TNT, armour stands | sorting, mob and villager transport | open |
| T2 | The wait of each, the cooldown after arrival, what happens to one that stays inside | portal farms | open |
| T3 | Two actors entering in one tick, a crowd larger than the portal, pushing out of the portal block | portal farms | open |
| T4 | Zombified piglins from portal blocks: rate by difficulty and random tick speed, size of the portal, cooldown of the spawned mob | gold farms | open |
| T5 | Which portal is chosen: search range on both sides, height, equal distance, a broken target, several near each other | portal networks | open |
| T6 | Where in the target portal one comes out, with which rotation and speed | launchers | open |
| T7 | What breaks a portal: water, pistons, explosions, a removed frame block; block updates and light it causes | portal switches | open |
| T8 | Whether an arrival loads chunks and for how long | chunk loaders | open |
| T9 | Mob caps: per dimension or shared; mobs left behind in the other dimension | farms with a portal floor | open |
| T10 | The End platform: rebuilt at each arrival, what it deletes, whether its obsidian drops | obsidian farms | open |
| T11 | Sand, gravel, concrete powder and the dragon egg falling into an End portal | gravity block machines | open |
| T12 | Withers, wardens and golems at a portal; building a wither at an exit portal | wither cages | open |
| T13 | A bed or respawn anchor used beside a portal in each dimension | bed mining | open |

## Ticking, loading and saving

| # | Question | Used by | Status |
|---|---|---|---|
| L1 | Order of a tick: block ticks, redstone, block actors, mobs, players' inputs | everything timed | measured: [L1](technical-bds-1.26.51.md#l1-the-order-of-a-tick), `technical/order*.json`, `chunks*.json`, `entities.json` |
| L2 | What freezes at the edge of the simulation distance and what does not | farms at a distance | measured: [L2](technical-bds-1.26.51.md#l2-the-edge-of-the-simulation-distance), `technical/distance.json`, `shape.json`, `away.json` |
| L3 | A hopper line, a minecart or a flying machine crossing into chunks that do not tick, or unload | transport lines | measured: [L3](technical-bds-1.26.51.md#l3-across-the-border), `technical/border.json` |
| L4 | A clock, a pushed piston and a scheduled tick across save and load | redstone after a restart | measured: [L4](technical-bds-1.26.51.md#l4-saving-and-loading), `technical/restart.json` |
| L5 | What a ticking area keeps alive in each dimension without players | chunk loaders | measured: [L5](technical-bds-1.26.51.md#l5-ticking-areas-without-players), `technical/areas.json` |
| L6 | Random ticks: which chunks, how the random tick speed spreads them | crop farms | measured: [L6](technical-bds-1.26.51.md#l6-random-ticks), `technical/random_ticks.json` |

## Redstone

| # | Question | Used by | Status |
|---|---|---|---|
| R1 | Order in which pistons, observers and dust answer one change in one tick; what is random in it | flying machines, doors | measured: [R1](technical-bds-1.26.51.md#r1-two-pistons-one-gap), `technical/races.json`, `order_redstone.json` |
| R2 | Pistons moving containers, slime and honey with 12 blocks, retracting sticky pistons with short pulses | flying machines | measured, by committed captures: `pistons/pistons_push.json` (0 to 14 blocks), `pistons_slime.json`, `pistons_blocks.json` (every block, containers too), `pistons_timing.json` (pulses of 1 to 6 ticks), `pistons_chains.json`; machines: `technical/flyers.json` |
| R3 | Observers seeing portal, water, crop, cauldron and note block changes | detectors | open |
| R4 | Quasi-powered positions: none, or which | piston circuits | measured, by a committed capture: `pistons/pistons_power.json` (`qc`: above and two above, none works) |
| R5 | Hoppers: pull and push order, cooldown, two hoppers on one chest, locked by power, minecarts above | sorters | measured: [R5](technical-bds-1.26.51.md#r5-hoppers), `technical/hoppers.json` |
| R6 | Comparators on every container and block with a level, their delay and order | storage systems | measured, by a committed capture, for chests, barrels, furnaces, hoppers, dispensers, droppers and every block with a level: `redstone/redstone_comparators.json`; open: brewing stands, crafters, jukeboxes, lecterns, shulker boxes, minecarts on detector rails |
| R7 | Water, lava, rails, torches and beds moved or broken by pistons | item elevators, harvesters | measured, by committed captures: `pistons/pistons_blocks.json` (each block pushed and pulled), `pistons_entities.json`, `pistons_riding.json` |
| R8 | Dispenser and dropper order of slots, several fired in one tick | ammo machines | open |
| R9 | Crops, cactus, sugar cane and kelp when the block under them is moved away and back within a tick or two: whether they grow, and how much | zero-tick farms | open |

## Mobs and items

| # | Question | Used by | Status |
|---|---|---|---|
| M1 | Spawn cycle: where a pack starts, how high a column is tried, spacing, light, caps by surface and cave | mob farms | open |
| M2 | Despawn distances and times, and what makes a mob stay | mob farms | open |
| M3 | Cramming: number, damage, which mobs | cramming farms | open |
| M4 | Fall damage by height for each farm mob, one-hit heights, damage from pointed dripstone and magma | droppers | open |
| M5 | Mobs and items in bubble columns, water streams and on honey, ice and soul sand; item speed limits | transport | open |
| M6 | Item merging, pickup by hoppers, mobs and players in one tick; the five-minute life | sorters | open |
| M7 | Loot and experience by what killed the mob: player, trident, piston, fall, tamed wolf, TNT | experience farms | open |
| M8 | Iron golems: villagers, beds, work, distance, time between two; several villages near each other | iron farms | open |
| M9 | Mobs over trapdoors, carpets, buttons, rails and path edges: where they think they can walk | farm floors | open |
| M10 | Minecarts and boats as cells: who boards, who gets out | mob storage, villager halls | open |

## Duplications and other glitches

What BDS 1.26.51 really duplicates, so that each one can be left out knowingly or offered as a switch
([decision 0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md)). None of these is measured yet.

| # | Question | Status |
|---|---|---|
| D1 | Blocks pushed by pistons in the tick they break or fall: rails, carpets, sand, TNT, coral fans | open |
| D2 | Falling blocks through End and Nether portals | open |
| D3 | Items picked up, dropped or moved in the tick a player leaves, dies or changes dimension | open |
| D4 | Containers broken, exploded, pushed or unloaded with a window open; two players on one container | open |
| D5 | Hoppers, hopper minecarts and droppers acting on one stack in one tick | open |
| D6 | Animals and chest carriers (donkeys, llamas, chest boats) that die, unload or travel with their inventory open | open |
| D7 | Saddles, armour, wool, bowls and buckets taken twice by two clicks or two players | open |
| D8 | Crash or kill of the server between saving players and saving chunks | open |
| D9 | Books, maps, bundles and shulker boxes copied with their content by crafting, loom or cartography requests | open; measured: a crafter that dyes two or three bundles one right behind the other gives each its own contents, `technical/dupes_dyes.json` |
| D10 | A second login of an account that is playing, or that left in the same second: which session ends, with which reason, and what the newcomer carries | open |
| D11 | A stop, a kill and a chunk that unloads with items and experience on the ground, falling blocks, primed TNT, arrows and tridents: what is there again, and whether its time ran on | open |
| D12 | A player that drops or hands over items and leaves at once, then a kill of the server: who has them after the start | open |
| D13 | A container window while the player walks away: at which distance it closes, and what a request into it does after the chunk unloaded | open |
| D14 | A potion of harming that kills its drinker: whether the potion, a bottle or nothing drops | open |
| D15 | A craft request that takes only a part of what it made, or nothing: refused, or the rest gone | measured: the rest is gone, [D15](technical-bds-1.26.51.md#asking-for-a-craft-d15), `technical/crafts.json` |
| D16 | What a flower pot, a jukebox, a campfire and a full composter give when a hand, an explosion, water, a piston and `/setblock` in each mode break them | open |
| D17 | A block with an inventory that a piston moves while the server stops or the chunk unloads | open |
| D18 | A saddled pig struck by lightning, and a mob with picked-up equipment that turns into another one: what drops, what goes along | open |
| D19 | Two endermen and one block, two mobs and one item, a mob that dies in the tick it picks something up | open |
| D20 | What stays of a furnace's stored experience and of a brewing stand's fuel when they break, and whether brewing with dragon's breath leaves a bottle | open |
| D21 | A chest that a piston is moving when an explosion reaches it: whether the chest or what it holds is left, and where | open |
| D22 | Where the items of a player fall that dies in a boat or minecart, and what is left of the lead of a boat that breaks | open |
| D23 | A thrown trident that hits a mob standing right before a wall: where it is in the ticks after the hit, and where it comes to rest | open |
| D24 | A wandering trader that appears in a boat or minecart, and a chicken that lays in one: where the llamas and the egg appear | open |
| D25 | A player sent by `/tp` to a mob that sits in a boat or minecart: at which height it stands | open |
| D26 | Items on the ground beside TNT, a creeper and a TNT minecart that explode: which are gone, at which distance, and whether the drops of the same explosion are spared. Our server destroys what takes 5 damage and spares the drops of the same explosion | open |
| D27 | Bundles and droppers: a duplication players know, which nobody here could describe | measured: [a dropper that passes a bundle on](technical-bds-1.26.51.md#bundles-and-droppers-d27), `bundle_dropper_duplication`; open: what the screen of the real client lets a player do after the shot |
| D28 | A dispenser with shears at the border of the chunks that tick (reported by the Helix project's public issues, measured here on 1.26.51) | measured: [shears across the border](technical-bds-1.26.51.md#shears-across-the-border-d28), `border_shearing`; open: milk, honey, brushes, food and dye by a player's hand there |
| D29 | `/clone ... move` of a campfire or decorated pot that holds something (reported by the Helix project's public issues, measured here on 1.26.51) | measured: [it drops and stays](technical-bds-1.26.51.md#moving-what-holds-something-d29), `clone_duplication` |

## Finding and placing generated things

| # | Question | Used by | Status |
|---|---|---|---|
| L1 | `/locate structure` in generated terrain from a place with two starts nearly as far: which one, and which block of it is named | `/locate`, eyes of ender, explorer maps | open |
| L2 | `/locate biome` where the first candidate (32 blocks west and north) has another biome: the next candidates in order, the farthest one, a cave biome | `/locate` | open |
| L3 | `/locate structure <name> true` beside a structure whose chunks are saved but not loaded | `/locate` | open |
| L4 | A treasure map from a chest: its NBT, when the place is chosen (chest filled, opened, map taken), scale and first pixels, and what a second map from beside it leads to | explorer maps | open |
| L5 | `/place feature` in the air, at the edge of the loaded chunks and above the world: the answers, and whether a part of it is built | `/place` | answered: it does not fit, and nothing is built; open is why a geode in the air of the last loaded chunk answers that it succeeded (`tools/bds-sweep/place.py`, `crates/unastar/src/command/exec/testdata/bds-place.json`) |
| L6 | A filled map with paper, empty maps and a compass in the crafting grid, and a name typed at the cartography table: the requests a client sends and the item it gets | maps | open |

## Known differences that are ours on purpose

Limits against hostile clients (docs in [server-authority](../../openspec/specs/server-authority/spec.md)). If one of them stops
a contraption that works on BDS, the limit is wrong. Glitches are decided one by one (decision 0111).
