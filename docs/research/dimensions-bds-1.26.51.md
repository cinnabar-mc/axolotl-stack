# The Nether and the End on BDS 1.26.51

Measured on 2026-12-24 and 25 on plain BDS (seed 12345) with `tools/bds-sweep/dimensions.py`: its subcommands
name the runs below. Everything is black-box: console answers, what clients were sent, and the worlds BDS
saved, read from copies with `tools/bds-sweep/saved_world.py`. Raw runs stay on the lane machine. Q1, Q2, ... are
the questions of [bds-questions.md](../../openspec/changes/dimensions/bds-questions.md).

## Q1: the exchange of a dimension change (`travel`)

`/execute in ... run tp` from the console with the setup of Q1, twice around (Overworld, Nether, End, Overworld), alike
each time. The client answered at once with `ServerboundLoadingScreen` start, `PlayerAction` `ChangeDimensionAck` and
`ServerboundLoadingScreen` end, both naming the id of the `ChangeDimension`; a run without the two screen packets got the very same
answers. (No vanilla client was recorded; that order is the public description's.) Fixture (three clients, first
round): `crates/unastar/src/dimension/travel/testdata/bds-travel.jsonl`, cut by `tools/bds-sweep/dimension_fixture.py`.

What the travelling player gets, in this order:

| Tick | Packet | Content |
|---|---|---|
| T | `RemoveActor` | one for each actor it saw |
| T | `ChangeDimension` | the new dimension; the target's **feet** (0.5, 100, 0.5); `respawn` false; loading screen id 1, 2, 3 ... |
| T | `LevelEventGeneric` 9801 | the sleeping event, with `overworldPlayerCount` as it is now (to everybody on the server) |
| T | `Text` | the command's `commands.tp.successVictim` |
| | *client* | its loading screen and `ChangeDimensionAck` |
| T+1 | `NetworkChunkPublisherUpdate` | still the **old** block position; radius 96 (6 chunks) |
| T+1 | `AddPlayer` ... | the actors at the target |
| T+1 | `PlayerAction` `ChangeDimensionAck` | from the server, face 0 |
| T+2 | `NetworkChunkPublisherUpdate` | the new position |
| T+2 on | `LevelChunk` | 6 a tick, nearest first; 153 chunks in 1.3 s |
| T+2 | `LocatorBar` | |

- When old and new position share their x and z (0.5, 0.5 here), the first six chunks come with the first
  publisher update, before `AddPlayer`.
- **Nothing is sent again**: no attributes, effects, abilities, inventory, own actor data, game rules, spawn position,
  time, rain or `PlayStatus`, although the player had a helmet, Speed II, 13 health and a spawn point and it rained. No
  `MovePlayer` follows a `/tp` either: a client that takes the position for its eyes gets one `CorrectPlayerMovePrediction`.
- The runtime and the unique id of the player stay the same.
- The loading screen ids are one counter for the whole server: the onlooker's own trip before took 0.
- **Who watched at the start** gets `RemoveActor`, `PlayerLocation` (hidden) and `LocatorBar` in tick T+1.
- **Who waits at the target** gets `AddPlayer` (feet position, velocity 0), `MobArmorEquipment`, `MobEquipment` and
  `LocatorBar` in T+1, and `MovePlayer` from T+2 on.
- Through a **portal** the same packets come, with a telemetry packet first, and the position of `ChangeDimension` is
  not the final one: the centre of the chosen portal's nearest cell, or the ideal point at eye height when a portal has
  to be built (Q5). The chunks around it are loaded first; then a `MovePlayer` with mode `Respawn` gives the
  real place and look, directly before the server's `ChangeDimensionAck`.

## Q2: chunks of the other dimensions

From the same captures (sub-chunk request mode, `subchunks_count` 0):

| | Overworld | Nether | End |
|---|---|---|---|
| biome sections in `LevelChunk` | 24 | 8 | 16 |
| `client_request_sub_chunk_limit` counts from | y -64 | y 0 | y 0 |
| a column with blocks up to the top | | 8 | 16 (a block at y 255) |
| an empty column | | | 0 |
| a floor at y 99 | | | 7 |

`SubChunk` answers count from the same y: a Nether column gives eight entries, y index 0 to 7, all `Success`, both height maps
"all too high" (its roof is the top of the dimension). In the End, entries of air are `SuccessAllAir`; where part of the chunk is
void every entry has height map data, and the second map is "all copied", as in the Overworld.

The `LevelChunk` payload is those biome sections and one byte 0. A section like the one below it is the single byte `ff` when it holds one
biome; Nether sections with several biomes are sent in full, all eight.

## Q3: clients that answer badly (`answers`)

Setup and onlookers of Q1; the client's log was checked for every order. Fixture:
`crates/unastar/src/dimension/travel/testdata/bds-travel-answers.jsonl` (the marks are the letters here).

BDS does not wait for the client: chunks, actors and its own `ChangeDimensionAck` come on the same ticks whatever it sends. What
hangs on the answer is the player itself, and the two packets do different things:

| The client | Inputs count, gets corrections, others get its `MovePlayer` | `/damage` hurts it | `NetworkChunkPublisherUpdate` |
|---|---|---|---|
| (a) sends the loading screen start only | no | no | again every tick |
| (d) sends the screen's start and end, no acknowledgement | no | **yes** | again every tick |
| (c) sends the acknowledgement, no screen | yes | yes | twice, then no more |
| sends all three | yes | yes | twice, then no more |

- **(a) Never.** Nothing gives up: 64 s, no disconnect. The others see the player stand at the target (`AddPlayer`, then no moves).
  The acknowledgement after that minute sets it free: one `CorrectPlayerMovePrediction` in the next two ticks, it is hurt and
  walks again. (That (c) is hurt was seen in a run of `travel` where such a player suffocated.)
- **A second change before the first is answered** goes out at once, and one acknowledgement at the end is enough for both.
- **(b) After 200 inputs**: as (a) until then, as an ordinary answer after.
- **(e) The old position in every input**: BDS puts the player at the target all the same and corrects the client once.
- **(f) An acknowledgement without a travel**: nothing, no answer; the player goes on as before.
- **(g) A loading screen start without a travel: disconnected** within two ticks, `Disconnect` with the reason `UnexpectedPacket` and no
  message. The same happens after a `ChangeDimension` **without** a loading screen id (a respawn after a death in another dimension, Q10)
  when the client reports a screen for it, without an id: the player is gone a tick later. So the id is the server's permission.
- **`SubChunkRequest`** naming the old dimension, another one or an unknown one (7): `WrongDimension` for the entry, no more. A column
  the player was not sent: `LevelChunkDoesntExist`.

## Q4: the `portals` record (`frames`)

The world database keeps every lit portal under the key `portals`: one little-endian NBT compound with an empty
name, in it `data`, in it the list `PortalRecords`. Each entry holds, in this order, `DimId` (int), `Span` (byte, the
width), `TpX`, `TpY`, `TpZ` (int, the lowest portal cell on the west or north side), `Xa` and `Za` (byte, 1 for the
axis). Fixture: `crates/unastar/tests/fixtures/bds_1_26_51_portals.json`. Broken portals leave the list. A `portal` block
set by a command, alone or in a complete frame, gets no entry.

## Q5: Nether portal frames (`frames`)

One frame per case on the superflat, lit by `/setblock ... fire` unless it says otherwise, and read from
the saved world a few seconds later.

| Case | BDS |
|---|---|
| inner size 2 to 21 wide and 3 to 21 high (2×3, 3×3, 4×5, 2×21, 21×3, 21×21), along x or z | lights |
| 1×3, 2×2, 3×2, 22×3, 2×22, 22×22 | fire only |
| corners missing, or of crying obsidian | lights |
| the whole frame, or one side block, of crying obsidian | fire only |
| a side block missing, a stone in the top row | fire only |
| a torch, stone or water in one inner cell | fire only |
| fire in any inner cell, also in mid-air or in the top row | lights |
| a dispenser with flint and steel facing the bottom inner cell | lights |
| in the Nether | lights |
| in the End | fire only |

The fill has the frame's axis (`portal_axis` `x` for a frame wide along x) and takes the fire's cell too.
A `portal` block set by a command stays, in a complete frame or in none, until a block beside it changes.
**What else lights one** (`lights`): flint and steel or a fire charge used by a player on the frame's floor (3 of 3 each, the portal in the same tick as the sound), a dispensed fire charge that
meets a block behind the frame (3 of 3; one that flew through did nothing), and **lightning where it leaves fire**: 5 of 5 on hard, 0 of 5 on easy, where it leaves none. Soul fire does not stand on obsidian: nothing.

What a change does to a lit 2×3 portal:

| Change | BDS |
|---|---|
| a corner removed | the portal stays |
| a side, top or bottom block removed or replaced by stone or crying obsidian | every portal block goes |
| one portal block replaced by air or water | every other portal block goes |
| the middle block of the east column (2×3 along x) replaced by stone | the west column's middle block **stays**, alone (3 of 3); the other four go |
| the middle block of the west column replaced by stone | every other portal block goes (3 of 3) |
| water or stone set beside the portal, water flowing against it | it stays |
| one portal block set again with axis `z` or `unknown` | it stays, mixed |

## Q5: which portal a player comes out of (`links`, `builds`, `places`)

**The ideal point.** From the Overworld to the Nether the player's x and z are divided by 8 and cut towards zero
(8.5 to 1, -895.5 to -111, not -112); from the Nether they are multiplied by 8 ((101, 100.5) to (808, 804)). The height stays the
player's; `ChangeDimension` shows it at the eyes (feet + 1.62).

**An existing portal** is taken when one of its cells lies within 128 blocks of that point on x and on z, in both
directions: 128 is found, 129 is not, and (127, 127) is found, so the area is a square. The height does not limit it
(60 below was taken). Of several, the nearest in space wins, measured to the centre of the nearest cell of the portal's
lowest row; at equal distance the one lit first. For this the height counts from a point 3.0 to 3.5 blocks above the
player's feet (two eye heights, 3.24, would fit): a portal 25 above beats one 20 below, one 26 above does not.

| Portals, as offsets from (100, 70, 100), the player's feet at y 70 | Taken |
|---|---|
| 128 east / 129 east | it / none, a new one is built |
| -129 along x (its second cell is at -128) / -130 | it / a new one |
| 20 east and 20 west, either lit first | west (its nearest cell is 19 away) |
| 20 east and 20 south | the one lit first |
| 20 above and 20 below, either lit first; 21, 22, 23, 24 or 25 above and 20 below | above |
| 26, 27, 28, 30 or 40 above and 20 below; 40 above and 10 below; 30 above and 5 below | below |
| 20 east, and 8 east 40 above | 20 east |
| 30 east, and 20 east 20 south | the diagonal one (28.3) |

**A new portal** is always 2 x 3 with all 14 obsidian blocks. BDS looks at every column within 16 blocks of the ideal
point, from the roof down, for a spot 4 wide and 3 deep with a solid floor and 4 blocks of air, along x or along z, and takes
the nearest one in space, measured to the middle row of that box; the frame stands on one of its outer rows. Without
such a spot, one 4 wide and 1 deep will do. Height counts like any other distance, so a portal at y -60 leads to y 35 to 97.
Run on 81 places over untouched Nether terrain of seed 12345: 62 of the frames stand on an outer row of such a box, and
the rule above picks the very same frame for 46 of them; the others are mostly a few blocks from it. Not explained yet.
**Without any natural spot** (`forced`: the Nether within 21 blocks filled with rock, or with air over a lava sea) it builds at the ideal point itself, always along z, even for a portal along x: portal
cells at z and z + 1 of the ideal x, the frame's lowest row at the player's height plus 2, **no lower than 69 and no higher than 117** (feet at y 70 gave 72, at -60 gave 69, at 200 gave 117; so the lowest portal cell is the
height of the search point, feet + 3, held between 70 and 118). Besides the 14 blocks of the frame there are 4 more obsidian, one on either side of the two lowest inner blocks, and air is
cleared to 3 high above them. In open air there is netherrack round that row too: on both sides of the frame's lowest corners and of the 4 extra blocks. A floor far below, inside the 16 blocks on x and z,
still counts as a natural spot: with only air from y 1 to 121 and the player at y 110 the portal stood on the bedrock of y 0.
A ledge one block deep, 5 blocks away, was taken in one of two runs and passed over in the other; not explained.

**Where the player comes out** (17 cases, exact to the float): in the portal's lowest cells, centred across it. Along
its width the place carries over in proportion: 0.4 of 2 blocks in becomes 1.0 of 5, 4.2 of 21; 4.6 of 5 becomes
1.84 of 2. Its height in the first portal does not count. The yaw turns by +90 degrees when one portal runs along x and
the other along z, in both directions, and stays when they agree; the pitch stays. No `SetActorMotion` follows.

## Q6: waiting (`waits`)

Counted in client inputs from the `MovePlayer` that puts the player into the portal to `ChangeDimension`:

| Player | Ticks |
|---|---|
| survival, adventure, survival and sneaking | 81 to 83 (eight runs), the way to the client and back included: 80 |
| creative | 1 to 3 |
| spectator | never (6 s) |

- The game rules `playersNetherPortalDefaultDelay` and `playersNetherPortalCreativeDelay` do not exist: a syntax error.
- The wait runs down by 4 a tick outside the portal: 40 ticks inside and 5 outside left 61 to go, 2 outside 46; after
  10 or more it starts from nothing (81, tried up to 60).
- A player that stays in the portal it came out of is not sent back (30 s, creative). It must be outside for 9 or 10
  ticks first: 2 to 8 ticks out and in again did nothing in five tries, 9 and more worked at once in creative, and
  after the usual wait in survival. There is no longer cooldown (out for 100 and 300 ticks: the same).
- A player that disconnects in the portal goes on waiting there: BDS keeps it for about 10 s, it travels in that time and
  joins again in the Nether.

## Q7: which actors travel (`travellers`)

Each actor summoned into a lit 2 x 3 portal of its own in the Overworld, the Nether side loaded by a ticking area.

- **Without a portal in the Nether nothing travels** (item, armor stand, cow, minecart, 3 s; in earlier runs 45 kinds for
  20 to 30 s), and none is built: only players make BDS build one.
- **With one, almost everything goes, 1 to 3 ticks after it appears**, whether a player is online or not: dropped items,
  armor stands, all minecarts, boats, primed TNT, end crystals, snowballs, fireworks, cow, pig, wolf, cod, squid,
  chicken, iron golem, creeper, skeleton, zombie, piglin brute, blaze, hoglin, strider, bat, bee, slime, magma cube, shulker,
  allay, camel, vex, ravager, elder guardian, warden.
- **Not seen to go:** the wither and the ender dragon (6 s each; the wither had been pushed half a block aside) and an arrow that lay
  still in the portal (23 s). The ghasts were pushed out of the portal when they appeared, so they say nothing.
- The **unique id** stays. They come out like a player (Q5): from the middle of one portal to the middle of the other. Two of
  about 45, a cow and a minecart, came out at the portal's lowest corner itself, (8, 61, 5), and sank into the floor.
- **No return by themselves:** what stays in the portal is still there after 20 s. A slime that hopped out and in again
  went back; items dropped in it (by minecarts killed there) came out in the Overworld.

**What they keep** (`kept`: the saved records of travellers beside twins that stayed, 0 to 27 ticks after the arrival):

- **Kept:** unique id, name, tags, health, effects with their time left, age of a baby, worn and held items, a chest minecart's contents, the fuse of primed TNT (60 in both).
- **`PortalCooldown`** in the record is 300 on arrival and counts down by 1 a tick; 0 in the twins.
- **Lost: the scoreboard.** A sheep with 5 points had `no scores recorded` after its trip, under the same id; its twin still had 5.
- **The yaw is 0 on arrival** for the cow, sheep, zombie and baby pig, whose twins faced 90 or -89. (A player keeps the yaw, Q5.)
- **A boat with a pig in it does not go**, nor does the pig, though empty boats do.

Not measured: velocity, owner and target afterwards, leads, sitting pets.

## Q7b: ender pearls and their throwers (`pearl`)

A pearl thrown straight up from the superflat rises 45 blocks and lands on the same spot about 120 ticks later: time
to do something to its thrower first. One run per case, each control in the same session.

| The thrower meanwhile | When the pearl lands |
|---|---|
| stands still; 20, 300 or 700 blocks away | is pulled to it (`MovePlayer`, mode `Teleport`; the pearl's `RemoveActor` a tick later) |
| switches to creative or to spectator | is pulled |
| dies and respawns at once | is pulled |
| goes to the Nether; or throws in the Nether and goes to the Overworld | stays there; the pearl is gone |
| goes to the Nether and comes back, at once or after 2.5 s | is pulled |
| leaves the server | the pearl is gone; the player joins again where it left |

- A pearl flies without drag: its velocity changes by 0.025 down a tick and by nothing else, in air and in water.
  It starts at 1.5 blocks a tick from the thrower's eye.
- **Water does not act on it, bubbles do** (`bubbles`; dropped straight down 40 blocks at 1.5 a tick, twice each, the columns checked
  with `/testforblock` before; both throws alike):
  - still water: the same 0.025 a tick faster as in air, down to the floor;
  - a column over soul sand: 0.05 a tick **upwards** in all, so it turns after about 32 ticks and 27 blocks and rises with at most
    0.7. It leaves the surface, falls back and goes on bobbing there: **a stasis chamber works**;
  - a whirlpool over magma: braked at once to a steady 0.3 a tick downwards.
  - The soul sand has to be placed under water that is already there: water filled in over it makes no column.
- **It is saved** with its chunk like any actor: `Pos`, `Motion`, `OwnerNew` and `OwnerID` (both the thrower's unique id),
  `HasLeftOwner`, `PortalCooldown` 0. After a restart with only the other player online it flew on from there and
  landed (the thrower is not pulled then: case (e) below).
- `/summon ender_pearl` is a syntax error.

**The stasis chamber** (`stasis`): a pool 3 x 3 and 41 deep of bubbles over soul sand, a pearl dropped in at full speed, trapdoors over the
surface. The pearl bobs between about 3 blocks under the surface and 9 over it for as long as it was watched (30 s and more). The
trapdoors close (`/fill`), one run each:

| Case | The pearl | The thrower |
|---|---|---|
| (a) 20 blocks away, after 30 s | gone | **on the trapdoor** |
| (b) 300 blocks away, another player at the chamber | gone | on the trapdoor |
| (c) both players 700 blocks away for 20 s, then one back | had gone on bobbing all the time | on the trapdoor |
| (d) left the server and joined again; the pearl floats on meanwhile | gone | on the trapdoor |
| (e) after a restart of the server, the pearl back in its place and moving | gone | **stays where it is** |
| (f) died and respawned | gone | on the trapdoor |
| (g) in the Nether | gone | stays in the Nether |
| (h) in the Nether and back | gone | on the trapdoor |

**A pearl ticks with nobody near** (`pearl-chunk`): with every player 700 blocks away for two minutes, and for 90 s more with its thrower
offline, the pearl went on bobbing, while a cow 7 blocks from it stood still to the thousandth and walked on when a player came back.
So the pearl moves, and pulls, where nothing else does. **Commands still take its chunk for unloaded**: all that time `/testforblock` in the
pearl's own chunk answered `Cannot test for block outside of the world`, as it did 80 blocks away and as it does there without a pearl, while
the bubble column went on carrying the pearl up and down. After the thrower had left the game it bobbed on for the 60 s watched.

(e) is not a matter of ids: the saved pearl's `OwnerNew` and the player's unique id are the same number before and after the restart.

## Q7b: a pearl and a breeze (`breeze`)

**A pearl a breeze threw back still pulls its thrower.** Thrown at a breeze from 7 blocks away, the thrower moved to (30.5, -60, 30.5) at once:

- The breeze takes no hit; sound `reflect`, and the pearl's motion turns round at half its speed ((0.117, -0.09, -0.743) for one that came in at about 1.5 a tick).
- **While the breeze stands where it was, the pearl hangs in its edge**, at (8.5, -59.032, 8.1) every time: it does not move, only its motion keeps gaining gravity, and it
  neither lands nor pulls anybody (12 of 12 with a breeze that cannot move, watched for 4 s).
- A breeze left its legs let go of it within 4 s in two of seven throws; both pulled the thrower, to (8.4, 7.6) and (8.6, 7.6). The others still hung.
- With the breeze teleported away after 0.6 s the pearl goes on at once, back towards the thrower's side, lands about 3 blocks from where the breeze stood, and the thrower
  is pulled to it: 6 of 6, to (7.8 to 8.9, 5.1 to 5.8). Without a breeze the same throw pulls to (8.5, 13.9).

So nothing about its owner changes. The hanging is odd, and is BDS's own: the pearl is caught inside the breeze's box.

## Q8: water in the Nether (`rules`, `water`, `buckets`)

On a stone floor in open air, the same in each dimension:

| | Overworld, End | Nether |
|---|---|---|
| `/setblock water` or `flowing_water` | stays, and flows once woken | **the same** |
| a dispenser with a water bucket | water in front | none, `fizz` in the middle of that cell |
| a dispenser with a cod bucket | water and a cod | the cod alone, `fizz`; it flops |
| the bucket afterwards | empty, in the dispenser | the same |
| ice beside glowstone, random ticks on | water | air |
| ice under `/setblock air destroy` | water | air |
| a wet sponge set by `/setblock` | stays wet | a dry sponge at once, `LevelEvent` 3501 |

The dispenser's own packets (`LevelEvent` 2000, `block.click`) are the same; the `fizz` comes between them. Ice from a dispenser drops
as an item everywhere.

A player in the Nether, in survival: a **water bucket** on stone comes out empty, no water appears, `fizz` at the middle of the cell it would have filled, a tick after the
click's own block updates; no particle event. In creative the bucket stays full, `fizz` all the same. A **cod bucket** the same, and the cod is there. A **cauldron fills** as elsewhere (`LevelEvent`
3506). A **wet sponge** placed is dry from the first block update on, with `LevelEvent` 3501 and the plain `place` sound. **Ice** broken with a pickaxe leaves air, in the Overworld water.
Not measured: ice with Silk Touch (the client never finished that dig).

## Q9: beds and respawn anchors (`beds`)

Clicked with an empty hand, night, easy difficulty; the player 3 blocks away.

| | `respawnBlocksExplode` on | off |
|---|---|---|
| bed, Nether and End | explodes | nothing: no text, no spawn point |
| anchor with 1 charge, End | explodes | nothing |

- **The explosion** is the same for both and in both dimensions: first a bed goes (`LevelEvent` 2021 at the half that was not clicked, both blocks), then `LevelEvent` 2025 with data 5 at the middle of the
  clicked block, sound `explode` a tick later, air and **fire** in one change, stone dropped as items. The player beside it died, an
  observer 8.5 blocks away was only hurt. The death text is **`death.attack.explosion.by.bed` for the anchor too**, with the player's name as its only parameter.
- **An anchor in the Nether** with 1 charge: `SetSpawnPosition` (player respawn, dimension 1, block position the cell the player will stand in, (8, 71, 5), and as the spawn
  block the anchor, (8, 71, 8)), a grey `tile.respawn_anchor.respawnSet` as a raw text, sound `respawn_anchor.set_spawn`. Clicked again: nothing but the usual block
  updates; the same for the same anchor with 2, 3 or 4 charges later on. With 0 charges: nothing.
- **Glowstone** adds a charge at each click up to 4: `UpdateBlock` (flags 2) and `respawn_anchor.charge`. At 4 charges the click does nothing, not
  even set the spawn point again (it was set already).
- The player who died in the End came back at the anchor in the Nether, `ChangeDimension` straight to dimension 1, which used one charge (4 to 3).

## Q10: death and respawn (`deaths`)

`/kill` in the Nether and the End, `keepInventory` on; the client answers each `Respawn` (searching) with `Respawn` (ready) and
`PlayerAction` `Respawn`. Fixture: `crates/unastar/src/dimension/travel/testdata/bds-deaths.jsonl`.

| Tick | Packets |
|---|---|
| T | `ActorEvent` death, `DeathInfo`, `Text` with the death message |
| T+1 | `Respawn` searching, the place of death |
| | *client*: `Respawn` ready, `PlayerAction` `Respawn` |
| T+2 | (spawn point gone: `SetSpawnPosition`, see below) `ChangeDimension`, `PlayerAction` `ChangeDimensionAck` |
| T+3 | `Respawn` searching with the same position, `Respawn` ready with the real place (eyes) |
| T+4 | `ActorEvent` spawn alive, `SetHealth` 20 (spawn point gone: `Text`) |

- **`ChangeDimension` has `respawn` false and no loading screen id**: a client that reports a screen for it is disconnected (Q3). Its
  position is (0, 32767, 0) without a spawn point, else the spawn point's block corner.
- `doImmediateRespawn` changes none of this: the server sends the same and the client answers sooner.

| Spawn point | Where the player comes back |
|---|---|
| none, died in the Nether or the End | near the world spawn, on a block's middle |
| a bed in the Overworld | where it stood when it clicked the bed: `ChangeDimension` (0, -60, 0), then (0.5, -60, 0.5) |
| an anchor with 2 or 1 charges | in the Nether where it stood when it clicked the anchor, **without `ChangeDimension`**; an `UpdateBlock` takes one charge a tick later |
| an anchor with 0 charges, or broken | near the world spawn. `SetSpawnPosition` (player respawn) with dimension 3 and every coordinate -2147483648 clears the spawn point, and a message `tile.respawn_anchor.notValid` follows. An earlier bed does not come back |

`SetSpawnPosition` when an anchor is clicked: dimension 1, the player's block (8, 71, 6), the anchor's block (8, 71, 8). A player's
saved record names dimensions in `DimensionId`, `SpawnDimension` (3 without a spawn point) and `DeathDimension`.

## Q11: undead by day and the light filters (`rules`, `filters`)

Summoned in the open at noon in clear weather, normal difficulty: after 40 s and more the zombie, the skeleton and the phantom
were gone in the Overworld and all three alive in the End. In the Nether skeleton and phantom lived; the zombie was
missing, with fires of the test a few blocks from it: not counted.

**The filters** (`filters`: a test actor from a behaviour pack that tags itself with what they say; closed cells with a light block of each level, and the open sky):

- **`is_daytime`** is true in the Overworld by day only; **in the Nether and the End it is false at any time**.
- **`is_brightness`** by light level l, with f = l / 15: **f / (4 - 3f) in the Overworld and the End; the same plus 0.1, held at 1, in the Nether.** To the hundredth, cut down:

| l | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Overworld, End | 0 | .01 | .03 | .05 | .08 | .11 | .14 | .17 | .22 | .27 | .33 | .40 | .50 | .61 | .77 | 1 |
| Nether | .10 | .11 | .13 | .15 | .18 | .21 | .24 | .27 | .32 | .37 | .43 | .50 | .60 | .71 | .87 | 1 |

- In the open: Overworld 1 at noon and 0.08 at midnight (level 4), the End 0 at both.
- The light a mob spawns in is data, in the vanilla spawn rules: zombified piglins 0 to 11, endermen 0 to 7 but without a limit in the End and the warped forest.

## Q12: clock and weather elsewhere (`elsewhere`)

A player in the Overworld and one in the Nether get the same packets in the same tick, all of them:

| Event | Packets to both |
|---|---|
| rain starts / thunder starts / both end | `LevelEvent` 3001 / 3002, data 65535 / 3003 and 3004, data 0; position (0, 0, 0) |
| `/time set`, `/time add` | `SyncWorldClocks` at once |
| every 256 ticks | `SyncWorldClocks` |
| `doDayLightCycle`, `/difficulty` | `GameRulesChanged`, `SetDifficulty` |

Going to the other dimension and back, in rain or in clear weather, brings none of them. There is one clock and one weather for the
world: `/weather query` and `/time query` answer the same through `/execute in` any dimension.

## Q13: compasses (`compass`)

- **A lodestone clicked with one compass**: the item in the hand turns into another item, `lodestone_compass`, with `trackingHandle` (int) 1 in its data; `PositionTrackingDbServerBroadcast` `Update` with id 1
  and the compound `dim` int, `id` string `0x00000001`, `pos` list of 3 ints, `status` byte 0, `version` byte 1; a tick later the sound `lodestone_compass.link_compass_to_lodestone` at the block's middle.
- **With sixteen**: fifteen compasses stay in the slot, one `lodestone_compass` goes to the next free slot. The same lodestone keeps its handle 1, and `Update` is not sent again.
- **In another dimension nothing is sent**, neither on the way out nor back: the client knows `dim` from the first message.
- **The lodestone broken**: `Destroy` with the same compound but `status` 2, in the tick of the block's `LevelEvent` 2001. The item keeps its handle. A new lodestone at the same place revives nothing by itself.
- **The recovery compass** has no packet of its own. A death sets the player's actor data 127 (the block of the death, at the eyes: (8, 72, 8) for feet at 71), 128 (its dimension) and 129 (1);
  before the first death they are (0, 0, 0), 0 and 0.

## Q14: lava and fire in the End (`rules`)

| | Overworld | Nether | End |
|---|---|---|---|
| lava, ticks a step | 30 | 10 | 30 |
| lava, blocks far on a floor | 3 | 7 | 3 |
| fire after 40 s and more on netherrack, magma | burns | burns | burns |
| on stone, bedrock, end stone | out | out | **still burns** |
| on soul sand | soul fire | soul fire | soul fire |

Each fire was set by `/setblock` with random ticks at 0. In the End every one of the six was still there.

## Q15: sleep (`elsewhere`)

`playersSleepingPercentage` 100, night, one player clicks a bed:

| The other player | `overworldPlayerCount`, `sleepingPlayerCount` | Morning |
|---|---|---|
| in the Nether | 1, 1 | after 99 inputs, clock 24000 |
| awake in the Overworld | 2, 1 | no, 180 inputs waited |

So only players in the Overworld count. The sleeping event (`LevelEventGeneric` 9801) also goes to everybody whenever somebody changes
dimension.

## Q16: selectors, `/tp` and `/execute in` (`rules`)

One cow in each dimension at (8, -60, 8), (8, 71, 8) and (1008, 71, 1008), loaded by ticking areas; the player in the
Overworld. The same from the console, `as` the player and `in` any dimension:

- **`@e[type=cow]` finds all three**, in every dimension. `@a` and `@p` find the player from everywhere.
- `c=1` takes the nearest by coordinates alone, whatever the dimension: from (0, 0, 0) in the Nether it is the Overworld's
  cow, from (8, 71, 8) the Nether's.
- **`r=`, and `x=`, `y=`, `z=` with `r=`, look only in the dimension the command runs in**: `r=100` finds the Overworld's cow from
  the console, the Nether's after `execute in nether run`.
- `/tp` to an actor goes to its dimension; an actor from elsewhere comes to the player with `/tp @e[...] <player>`. `/tp` to
  coordinates goes to the dimension the command runs in: from the console `tp A 8 -60 8` brings a player home from the Nether.
- **`/execute in` scales relative coordinates.** At (80.5, -60, 160.5), `execute at @s in nether run tp @s ~ ~130 ~` leads to
  (10.06, 70, 20.06), and back again to (80.5, -60, 160.5). The height is not scaled.

## Q17: the Nether of a flat world

The same as that of a default world with the seed. 200 chunks that both the superflat worlds of `builds` and the default world
of `terrain` had saved: every biome alike, and no block different but for the portals built there and 13 blocks of lava
they pushed out.

## Q18: spawning in the Nether (`spawning`, part)

Normal difficulty, five creative players at once, each in a glass cell in another biome, view distance 6, tick distance 4. Fixture:
`crates/unastar/src/entity/spawning/testdata/bds-nether-spawns.json`. New actors in the first four minutes with nothing removed /
in 307 s of 17 s pieces with every mob removed between them:

| Biome | Left alone, 240 s | Removed, 307 s |
|---|---|---|
| nether wastes (`hell`) | 34 zombified piglins, 3 piglins, 3 striders, 1 enderman, 1 ghast | 120, 98, 7, 4, 3 |
| crimson forest | 10 piglins, 5 hoglins, 2 zombified piglins, 1 strider | 30, 51, 4, 54 |
| warped forest | 57 endermen, 4 striders | 120, 75 |
| soul sand valley | 73 skeletons, 6 striders, 5 ghasts, 1 enderman | 183, 83, 14, 11 |
| basalt deltas | 41 magma cubes, 13 striders | not counted, 58, 1 ghast |

- **Groups** (one kind within 70 ms and 14 blocks): hoglins 4 at a time (12 of 19, never 3); piglins up to 4 (24 of 48); striders 1 to 5,
  mostly 2; zombified piglins, endermen and skeletons mostly alone, 2 now and then, never more than 3; ghasts always alone.
- **Distance** from the player, level: 11 to 44 blocks for those that do not teleport; none was seen farther out.
- The rates between removals are higher than those left alone: the population limits work in the Nether as well.

Fortresses, portals and the spawn limit follow below.

## Q18: spawning in a fortress and out of portals (`fortress`, `piglins`)

**A fortress** in a soul sand valley (`/locate` says (64, 816)), one creative player in a glass cell on its bricks at (41, 70, 826), normal difficulty: three minutes left alone, then ten times 17 s with every
mob removed before. The block is the first one under the mob as it appears:

| | On nether brick, left alone / removed | Beside it, left alone / removed |
|---|---|---|
| wither skeleton | 5 / 16 | 0 / 3 |
| blaze | 5 / 16 | 3 / 0 |
| skeleton | 9 / 19 | 36 / 105 |
| zombified piglin | 7 / 9 | 2 / 2 |
| magma cube (with the parts of split ones) | 3 / 9 | 1 / 26 |
| ghast, enderman, strider | 1 / 0 | 23 / 45 |

So the fortress's own mobs come on its bricks and very nearly only there, next to the biome's. They came in groups of 1 to 3 (wither skeletons, blazes), zombified piglins alone, **all 32 to 42 blocks away** on the level,
though about 110 of the 510 open brick floor blocks within 44 lay nearer; skeletons, ghasts and endermen of the biome came from 8 blocks on. Not explained: the near floor is a bridge's top at y 69 to 73, most of the far
one lies at y 66 and 67. The fortress's blaze spawner was 70 blocks away and played no part.

**Zombified piglins out of portals: none.** Sixteen lit portals of 21 x 21 in the Overworld, a player 30 blocks above them, `doMobSpawning` on, daylight: on hard 40 s at `randomTickSpeed` 1000 (about 1.4 million random ticks on
portal blocks) and 40 s at 1, the same on easy and peaceful at 1000, then every portal put out and lit again 25 times. Farm animals and slimes appeared, not one piglin; all
sixteen were still lit at the end. So a random tick of a portal block does nothing here. What makes them come on Bedrock, if anything does on BDS, is not known.

## Q18: one spawn limit for all dimensions (`caps`)

A creative player on a superflat Overworld at noon, another in a glass cell in the soul sand valley; husks summoned round the first, then 75 s with spawning on. Before and after each, with no husks, the Nether filled up
to its usual 13 or 14 skeletons and 4 striders.

| Husks in the Overworld | New mobs |
|---|---|
| 104 (crimson forest instead) | striders and piglins in the Nether as before |
| 180 | from the first second on, in both dimensions, up to 207 mobs in all: 180 and the usual 27 |
| 200, and 7 slimes | **none in either dimension for 43 s**, then 4 striders, 2 pigs, a cow and a sheep, up to 214 |
| 224 | **none in either dimension**, animals included |

**So mobs of one dimension do take room from the others**, and the limit is one for the whole server, somewhere about 200. It is not a plain count of every mob there is: spawning went on at 200 to 207 in the second run. What it
leaves out was not found.

## Q19: dimensions without players (`idle`)

A ticking area in each dimension with a cow and two hoppers over a chest, 64 dirt in the upper one, the only player in the
Overworld. All three run alike: the cows walked in each, and 61 to 63 dirt had arrived when the server stopped after about 25 s.
Started again with **nobody online**, the areas loaded within the first seconds in every dimension: the cows went on
walking and all 64 dirt were in the chests. Not tried: a repeater clock.

## Q20: into the End (`end`)

- **The last eye.** A survival player clicks a ring's last frame with an ender eye: in the same tick `UpdateBlock` of the frame, the
  portal's nine blocks, `LevelSoundEvent` `block.end_portal.spawn` in the middle of the ring one block up ((20.5, -59, 0.5) for a
  ring at y -60), then `block.end_portal_frame.fill` over the frame, both with data -1; one eye less. (The ring's 11 other frames
  were set by command, facing inwards.)
- **The change** comes about 5 ticks after a player appears a block over the portal, falling into it: no wait, in survival.
  `ChangeDimension` with (100, 50, 0), then `MovePlayer` `Respawn` to the same place, **not centred**: x 100.0, z 0.0. The
  yaw stays, the pitch becomes 0. A cow arrives at the same spot.
- **The platform**: 5 x 5 obsidian at y 49, x 98 to 102, z -2 to 2, air above it. **Every arrival makes it new**: a stone and a
  chest put into the obsidian were obsidian again, a stone 2 and one 3 blocks over it were gone; a block of dirt below it stayed.
- **The exit portal, the first time**: `ShowCredits` (state 0) in the tick after the player stands in it, and nothing else. It stays in
  the portal until the client answers `ShowCredits` with state 1 (12 s waited, three times). **Every later time there are no
  credits**: the way home starts in that same tick.
- **The way home**, the same in both cases:

| Tick | Packet | Content |
|---|---|---|
| T (3 to 4 ticks after the answer) | `Respawn` | searching, the player's last respawn place in the Overworld |
| T | `ChangeDimension` | dimension 0, `respawn` **true**, a loading screen id, position (0, 32767, 0), or the spawn point's feet place |
| T | `AddPlayer` ..., `PlayerAction` `ChangeDimensionAck` | already in this tick |
| T+1 | `Respawn` twice | searching with that same position, then ready with the real one (eyes) |
| T+1 | `SetHealth`, `MovePlayer` (mode `Respawn`) | health is **kept** (16 stayed 16), the look too |

- Without a spawn point the player lands near the world spawn like a new one ((1.5, 4.5), then (1.5, 5.5)); with
  `/spawnpoint 8 -60 8` at (8.0, -60, 8.0), **not centred**, unlike a respawn after death (10.5 for 10, Q10).

## Q21, Q22: the fight's fixed parts (`end`, `pillars`)

Fixture: `crates/unastar/tests/fixtures/bds_1_26_51_end_fight.json`.

- **Pillars.** Ten places, i = 0 to 9, at angle i x 36 degrees on a circle of 42, each coordinate cut towards zero: (42, 0), (33, 24),
  (12, 39), (-12, 39), (-33, 24), (-42, 0) ... Top obsidian at y 75 + 3k, radius 2 + k / 3 (integer division), k = 0 to 9; iron bars
  on k = 1 and 2. **Which k stands where** is a shuffle by the 32-bit Mersenne Twister (MT19937) seeded with the low 32 bits of the
  world seed: a list 0 to 9, and for i = 1 to 9 it swaps entries i and `next() % (i + 1)`. Right for all four seeds tried
  (12345, 1, -7, 8589934597). Java's own shuffle gives another order.
- **The low half of the seed also makes the terrain.** In the 81 chunks around the island's middle, columns without a pillar, 3 of
  558,196 blocks of end stone are wrong with it at seed -7 and 2 of 834,903 at 8589934597; with both halves mixed by exclusive or 211,443
  and 153,229. Six chunks of each: `crates/unastar/tests/fixtures/bds_1_26_51_seed_-7_end.json`, `bds_1_26_51_seed_8589934597_end.json`.
- **Gateways.** The same shuffle of 0 to 19 with a generator seeded afresh; the last entry is used first. At seed 12345 the first
  gateway is number 19: (91, 75, -29), on a circle of 96 at 18 degrees a step, cut towards zero again. The world database keeps the
  other 19 in this order.
- **The dragon** is there from the first arrival, whoever comes: `AddActor` at (0, 128, 0) in the tick before the server's
  `ChangeDimensionAck`. `BossEvent` `Add` (purple, `entity.ender_dragon.name`, health 1.0) comes 23 ticks after the change and
  again about every 21 ticks.
- **After its death** (by `/kill`, seen 25 s later): the exit portal round (0, 66, 0), lit, with the dragon egg on its pillar at
  y 70; the first gateway open; the record `TheEnd` with `DragonKilled` and `PreviouslyKilled` 1.
- **A gateway pair.** The first gateway had an exit at (992, 62, -315) and a partner stood there, at (992, 71, -315), with its own
  exit back at (96, 57, -26).

## Q21: the dragon (`dragon`, `dragon-far`)

One fight watched for five minutes from 23 to 60 blocks away, normal difficulty; ticks are the player's inputs. Without crystals (see
below). For the questions of #188:

- **Yaw.** `AddActor`: position (0, 128, 0), yaw 0. From then on the yaw points **against the course**: 180 degrees off, up to about 40 to
  either side in turns, where it lags behind.
- **`BossEvent`.** Only `Add`, again every 20 to 21 ticks; **no update when the health changes**: the next `Add` carries it. Its
  `health_percent` is the health rounded **up** to a whole point, over 200 (197.04 gives 0.99, 194.5 gives 0.975). `ActorEvent` `Hurt` comes in the tick of
  the hit, `UpdateAttributes` with the health a tick later.
- **`/damage` on the dragon needs a player as its source**: `Could not apply damage to Ender Dragon` without one, for `entity_attack`.
- **A perch without anybody near** (five, 100 to 102 ticks): actor flag `SITTING` set on landing (body at y 71.2); about 100 ticks on it finds a
  target (actor data 6), one tick later `mob.warning` 5 blocks towards it and `mad` at itself, and in the same tick the target and `SITTING`
  are cleared and it takes off.
- **A perch with its breath** (one): landing at T; target at T+26; `mob.warning` and `mad` at T+27, then `mad` nearly every tick for 40 ticks;
  `ActorEvent` `Puke` (data 0) at T+67; the cloud at T+76; the target cleared at T+266, 199 ticks after `Puke`; takeoff after 100 more ticks, as above.
- **A fireball**: the target is set, a tick later `mob.warning`; 18 to 26 ticks after that `AddActor` of the fireball and `shoot`, the
  target cleared. The sounds `disappeared` and `reappeared` come with every such shot, as with the enderman's teleport.
- **Clouds** (`minecraft:area_effect_cloud`, no owner, never moving, their radius never sent again):

| | from a fireball | from the breath |
|---|---|---|
| appears | a tick after `LevelEvent` 2002 (data -5675670) at the hit, in the middle of a block | 9 ticks after `Puke`, on the ground 7 to 8 blocks before the dragon |
| radius (61), lifetime (95) | 6.0, 2400 ticks | 5.0, 200 ticks |
| colour (8) | -5675670 | 14418159 |
| particle (63); radius per tick (97), on a bottle (98) | 49; -0.0, -0.5 | the same |

**What a dragon circles** (`dragon-far`). Summoned at (400, -20, 400) in the Overworld and at (1008, 110, 1008) in the End it flies **straight to
(0, 0)** of that dimension, about 17 blocks a second on the level, down to the ground there in the Overworld (y -60), climbing to 250 on the way in
the End. In the Overworld it was at (0, 0) after 35 s and stayed there, landing and taking off again. So the place it appears at does not matter.

**The dragon egg** (`egg`), on a superflat, at (8, -60, 8):

- A click (survival 100 of 100, creative 90 of 90) moves it at once. **On x and z** by the difference of two rolls of 0 to 15: up to 15 both ways (241 moves, chi-square 37.5 at 30
  degrees of freedom for both axes together). **On y never down**, not even from a lone block 30 blocks up in open air (80 clicks): 0 in 158 of the 241, then 21, 20, 12, 9, 13, 4 and 4 times 1 to 7
  up. The difference of two rolls of 0 to 7 with everything below 0 taken as 0 comes near (136 zeros expected, chi-square 11.9 at 7), with more zeros than it should have. An egg that comes out in the air falls.
- One block change each for the new and the old place, and a tick before them `LevelEvent` 2010 at the old block's corner. Its data is
  `signs << 24 | |dx| << 16 | |dy| << 8 | |dz|`, with sign bits 1, 2 and 4 for a positive x, y and z (checked on 55 of 56).
- A hit in survival moves it too, at the start of the dig (50 of 50, with the crack's `LevelEvent` 3600 in the same tick). **A hit in creative destroys it** (5 of 5): `LevelEvent` 2001, no item.

## Q21, Q22: the saved record of the fight (`fight-record`)

Nothing of the fight is in `level.dat`: between these stages only its clocks, weather, `BiomeOverride` and `worldStartCount` changed. The record is in the world database under the
key `TheEnd` (six ASCII bytes): one little-endian NBT compound without a name, holding `data`, which holds `DragonFight` and `LimboEntities`
(an empty list of end tags in all five). Five stages of one world, each after a clean stop:

| `DragonFight` | type | before | during | dying | after | respawning |
|---|---|---|---|---|---|---|
| `DragonFightVersion` | byte | 0 | 1 | 1 | 1 | 1 |
| `DragonKilled` | byte | 0 | 0 | 0 | 1 | 1 |
| `DragonSpawned` | byte | 0 | 1 | 1 | 1 | 1 |
| `DragonUUID` | long | -1 | the dragon's | the same | the same | the same |
| `ExitPortalLocation` | list of 3 ints | absent | 0, 66, 0 | the same | the same | the same |
| `Gateways` | list of ints | 20 | 20 | 20 | 19 | 19 |
| `IsRespawning` | byte | 0 | 0 | 0 | 0 | 1 |
| `PreviouslyKilled` | byte | 0 | 0 | 0 | 1 | 1 |

- *Before*: the End was generated by a ticking area, nobody had been there; no exit portal stands yet. *During*: 18 s after the first arrival, the
  dragon hurt. *Dying*: 3 s after `/kill`. *After*: that world started again. *Respawning*: 8 s after the fourth crystal.
- `DragonUUID` is the dragon's unique actor id, as `AddActor` sends it (-8589934590 here), and it stays after the death. The dragon itself is
  saved like any actor and is there again after a restart.
- `Gateways` is the shuffled list of Q22; the first gateway to open is its **last** entry, which is then gone.
- **`DragonKilled` is not set by the blow but at the end of the dying.** A server stopped in the middle of it goes on with it after the restart: 20 s later the
  dragon was gone, the exit portal lit, the egg on it and the first gateway spent.
- A world that never stopped between the arrival and the death (`end`) had `DragonFightVersion` 0 all the same, with `DragonKilled` 1.
  So 1 seems to come from loading the record; not looked into further.
- While it respawns, `DragonKilled` stays 1, the exit portal's blocks are gone, and the egg stays.

Fixture, the record's bytes and its values at each stage: `crates/unastar/tests/fixtures/bds_1_26_51_dragon_record.json`.

## Q21: crystals, damage and the dragon's death (`crystals`)

- **The crystals come with the island**, one on each pillar, at pillar top + 2 in the middle of the block ((42.5, 92, 0.5) ...), with a random yaw. **With
  `doMobSpawning` off while the island generates there are none** at all, and none come later. (That is why the runs above had none.) The dragon comes either way.
- **Damage.** `/damage` of 60, 100, 5, 10 and 7 (`entity_attack`, source a player) cost it 16, 26, 2.25, 3.5 and 2.75: a **quarter, plus 1**. Three full-draw arrows not
  at the head cost 2.955, 2.523 and 2.666, which fits the same rule. `/damage` without a player as its source is refused for every cause tried
  (`entity_attack`, `fall`, `magic`, `void`, `override`, `entity_explosion`): `Could not apply damage to Ender Dragon`.
- **Healing.** 1 point every 10 ticks while a crystal is near: none on the perch, where the nearest was 40 blocks away; it had stopped at 34 to 37 blocks and
  went on at 24 to 33. Nothing about the healing is sent but the health itself (no beam target). Measured closer on BDS 1.26.71 it
  is 32 blocks from the dragon's feet (`dragon-bds-1.26.71.md`, End crystals).
- **A crystal** hit for 1 blows up: `LevelEvent` 2025 with data 6 at its position, sound `explode`, the blocks round it broken, `RemoveActor`.
  TNT near it does the same a tick after its own blast. One taken with `/kill` just goes.
- **The death**, ticks from the last blow:

| tick | |
|---|---|
| 0 | `ActorEvent` `Death` (twice), then health **1.0**, not 0: the bar shows 0.005. It targets the player, `mob.warning`, and flies to the middle |
| 53 | near the middle, (-9, 68, 1) here: `ActorEvent` `DragonStartDeathAnim`, sound `death`; from here on the bar shows 0.0 |
| 206, then every 5 ticks to 252 | experience, 960 each time, ten times: orbs of 617, 307, 17, 17, 1 and 1 |
| 252 | 2400 more, `RemoveActor` of the dragon, the exit portal's blocks and the egg in the same tick; no more `BossEvent` |
| 265 | the first gateway with its block data |

  That is **12000 points** for the first dragon. The tick of `DragonStartDeathAnim` depends on how far it has to fly; the rest is counted from it (153 and 199 ticks).

## Q21: the dragon summoned again (`respawn`)

An end crystal on each side of the exit portal, by a player's click, the world being one with the first dragon dead. Tick 0 is the tick after the fourth crystal's `AddActor`.

| tick | |
|---|---|
| -1 | the crystal is there; all four get the beam target (actor data 47) (0, 128, 0); **the exit portal's blocks turn to air** in the same tick, the frame and the egg stay. Fire on each crystal's block one tick later |
| 0, 50, 51, 52, 95 to 99 | sound `mad` at (0, 128, 0), actor `minecraft:ender_dragon`, once a tick |
| 101 | the beams turn to the first pillar's crystal, (42, 92, 0) |
| 139 | that pillar goes up: `LevelEvent` 2025 with data 5 at (42.5, 91, 0.5), `LevelEventGeneric` 2026 with radius 5; its blocks are air a tick later |
| 140 | a new crystal on it; beams back to (0, 128, 0) |
| 141 | the pillar's blocks are back, iron bars too; beams to the second pillar, and so on **every 40 ticks**, in the order of the places (i = 0 to 9); the tenth goes up at 499 |
| 503 to 506 | `mad` again |
| 582 to 601 | `mad` every tick |
| 602 | the four crystals blow up, all in one tick (`LevelEvent` 2025, data 6); the dragon at (0, 128, 0) with 200 health and sound `spawn`; `BossEvent` `Add` 3 ticks later |

**The second death** goes like the first one but for: **500 points** (ten times 40, orbs of 37 and 3, then 100), **no egg** (the old one had been taken away),
and the next gateway of the list, number 11, at (-91, 75, -29), 5 ticks after the dragon was gone (13 the first time).

**A server stopped in the middle of it** (stopped with the fourth pillar up, `IsRespawning` 1 and nothing else new in the record) **starts again from tick 0** as soon as the End is
loaded: the four crystals on the exit portal are there, growls, then all ten pillars from the first one on, and the dragon 602 ticks later. A pillar crystal that
was already there is replaced.

## Q21: a crystal lost near the dragon (`crystal-loss`)

Nine crystals destroyed by `/damage ... 1` as the dragon came within 20 blocks of them, its health rising from the crystal at the time. **There is no fixed loss for the crystal that
heals it**: the dragon is hurt by the blast alone, by its distance, through the same quarter plus 1, whoever is named as the source (a player's blow, a player's
projectile, nobody). `ActorEvent` `Hurt` comes in the tick of the blast, the health a tick later.

| Dragon's middle to the crystal | Lost |
|---|---|
| 3.3 blocks | about 21 |
| 11.6 | about 6 |
| 12.1 | about 2.5 |
| 12.8, 13.9, 16.0 | about 1.25, the least there is (1 point of blast) |
| 14.9, 19.5, 45.8 | nothing, no `Hurt` |

"About", because the health before the blow is known from the boss bar only, to a whole point.

## Q21: the perched dragon in reach of a player (`perch`)

- **Arrows do nothing to it while it perches.** Fifteen at full draw from 23 blocks, three each at both its ends, its middle and its wings: `bow.hit`, the arrow
  bounces off, no `Hurt` and no change of health (200 to the end), the head included.
- **With a player near it breathes four times in one landing**, then flies: `ActorEvent` `Puke` four times, 2 ticks apart, the cloud 9 ticks after the first of them; it is gone
  after 202 ticks; 16 ticks later `mob.warning` and `mad` again, `Puke` 40 ticks after those. From one breath to the next 267 ticks (three such landings: 1119, 1386, 1653,
  1920 and so on). Every cloud of a landing is in the same place, on the ground, 8 blocks before the dragon.
- Landings without anybody near alternated with these; there it shot no arrow back and took off after 102 ticks as above.

## Q21: a bottle in a dragon's cloud (`bottles`)

- **Only a click on a block fills a bottle**: the floor inside the cloud, with the player in it or 9 blocks from its middle (the block 5 from the middle). Used in the air, looking down or level from the middle, the
  bottle stays empty and BDS answers nothing. A block 7 from the middle, outside the radius of 6, gives nothing.
- **A fireball's cloud gives twelve**: every bottle counts actor data 99 up by one, at once, and takes 0.5 (data 98) from the radius of 6; with the twelfth the cloud is gone. So the client has to work out the
  radius itself; it is never sent again. The player gets one `dragon_breath` and loses one bottle in the inventory resent for the click; no sound of its own.
- With 0.5 a bottle, a breath's cloud (radius 5) should give ten; not tried.

## Q22: through a gateway (`gateway`)

In the world of `end`, whose first gateway (91, 75, -29) already had its exit and its partner (992, 71, -315).

- **A player in the gateway's cell** is taken in the tick after: `SetActorMotion` 0, `BlockEvent` (type 1, value 0) at the gateway, then its `UpdateBlock` (flags 19) and `BlockActorData`; the new
  place by `MovePlayer`, no `ChangeDimension`. The yaw is kept. Standing in the exit does nothing.
- **The exit moves a little after the first use**, as if it were looked up again:

| Use | `ExitPortal` the gateway then sends | Feet come out at |
|---|---|---|
| first gateway, 1st | (992, 62, -315), as saved | (992.5, 62, -314.5) |
| the same, 2nd and every one after | (993, 61, -314) | (993.5, 62, -313.5) |
| the partner, back, 1st | (96, 56, -27); saved before was (96, 57, -26) | (96.5, 57, -26.5) |

  So the first use takes the saved cell itself, the later ones stand on the block they name.
- **A cow** set into it goes the same way, comes out at the same place and keeps its unique actor id.
- **An ender pearl** (3 of 3): it does **not** go through. It hits the gateway's side like any block, pulls its thrower to that point ((91.0, 75.25, -28.5), with the usual `LevelEvent` 2013 and 1032), and there the
  gateway takes the thrower a tick later. A pearl a little higher hits the bedrock above the gateway and only pulls.

## Q22: a shulker (`shulker`)

Summoned on a floor in the End, normal difficulty, a player 7 blocks away.

- **Peek** is actor data 64: 0 shut, 30 a look round when it has no target (19 to 65 ticks), 100 while it has one, with the sounds `shulker.open` and `shulker.close` a tick later. A new target also gives `mob.warning`.
- **Bullets**: the first 45 ticks after it opened, then one every 43 ticks (2,150 ms, twelve in a row at this distance). They appear a block towards the player, 0.69 above the shulker's feet, with sound `shoot`. A hit costs
  4 and gives Levitation I for 200 ticks, renewed by the next (`MobEffect` `Update`).
- **Shut it has armour, open it has none**: 2 damage cost 0.48 while it was shut (what 20 points of armour leave) and 2.0 while it was open.
- **It teleports when hurt**, seen three times in thirty hits at 8 to 12 of its 30 health (six hits at 19.5 to 29.5: never). In the tick of the hit: sound `teleport` at the old place, its new block in actor data 67, shut (64 is 0), the
  move; it opens again 8 to 20 ticks later. To (-3, 0, -6), (-5, -2, -1) and (+2, 0, +8) from where it was; the second under the platform, hanging from it, with actor data 65 (the side it sits on) 1 instead of 0.
- **Colour**: events `minecraft:turn_<colour>`; it is the actor's variant (data 2), 15 for white down to 0 for black (red 1, blue 4, purple 5, lime 10), 16 without a colour.
- **Drop**: the loot table gave a shell 21 times in 40.

## Q23: structures (`locate`)

`/locate structure` asked at y 64, seed 12345, from 137 points: every 250 blocks out to 1,000 and every 500 blocks out to 2,000 from (0, 0). It named **36 fortresses, 51 bastion
remnants, 92 ruined portals of the Nether and 33 end cities**. Every question with its answer: `crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_structures.json`
(each answer's own distance checked against its question).

- The answer is a chunk's corner for a fortress ((-480, -864)) and its **middle** for the others ((-1688, -1432) is 8 mod 16 on both axes). The distance is level, cut down to a whole number.
- **It is not always the nearest one**: for 16, 62, 22 and 62 of the 137 points another of those found was nearer. The list is
  therefore what the command says, not proof that nothing else stands there.
- **How it searches**: in square rings of cells of the structure's grid (30, 25 and 20 chunks) around the cell it is asked in, each
  ring by x and then by z, and the first start is the answer. A fortress is searched for in the same way by chunks. All 548 answers
  come out so (`locate_answers_as_bds`), with a bastion only where the biome at the corner of its chunk allows one.
- The answer names the place as `is at block -480, (y?), -864 (537 blocks away)`.
- A structure of another dimension is not looked for: `No valid structure found within a reasonable distance` for a fortress asked for in the Overworld or the End, and
  for a village or a stronghold in the Nether.
- `/locate biome` wants the full name: `minecraft:warped_forest` works, `warped_forest` is a syntax error. It does give a height ((32, 127, -672) from (0, 0) in the Nether, 672 blocks away). A biome
  of another dimension: `Could not find a biome of type minecraft:plains within a reasonable distance`.

## Q23: more generated terrain (for #198)

All with random ticks at 0 and fire not ticking, block states and block entities included, by `dimensions.py terrain` or `regions` and `region_fixture.py`. The same files over whole
regions lie on the lane machine in `C:/Users/jvigu/bds/runtime-1.26.51/captures/terrain-raw/`, the saved worlds beside that folder.

1. **The Nether, seed 12345, chunks -8..7 x -8..7** (256 chunks): `bds_1_26_51_seed_12345_nether_square.json` holds the 176 that
   `bds_1_26_51_seed_12345_nether.json` does not; raw `seed_12345_nether_-8_-8_7_7.json` has all 256. No block entity in them and no
   chunk with a second block layer. One ruined portal stands in it, without a chest, at (28 to 32, 84 to 91, 11 to 16): the one `/locate` names (40, 24), the middle of its chunk. No other structure.
2. **The Nether, seeds 0 and 1**, the same 16 x 16 chunks: raw `seed_0_nether_-8_-8_7_7.json` and `seed_1_nether_-8_-8_7_7.json`; the 64 chunks -4..3 x -4..3 of each are
   in the repository, `bds_1_26_51_seed_0_nether.json` and `bds_1_26_51_seed_1_nether.json`. BDS takes a `level-seed` of 0 as 0 (`level.dat` says so). No block entities.
3. **Positions**: the `/locate` section above.
4. **Buildings, seed 12345.** The kind of a bastion is told by the loot tables of its chests (`bastion_treasure`, `bastion_hoglin_stable`, `bastion_bridge`; housing has `bastion_other` only). Block
   entities hold the chests' `LootTable` and `LootTableSeed` and the spawners' settings. In the repository: every chunk with a part of the building and a rim of one, `bds_1_26_51_seed_12345_bastion_<kind>.json`;
   raw: 12 x 12 chunks, `seed_12345_bastion_<kind>_12x12.json`.

   | | `/locate` says | chunks it stands in | block entities |
   |---|---|---|---|
   | treasure | (-312, -424) | -23..-20 x -30..-25 | 9 chests, a magma cube spawner |
   | hoglin stable | (392, 968) | 22..25 x 57..60 | 10 chests |
   | bridge | (-360, -1096) | -25..-22 x -70..-67 | 7 chests |
   | housing | (-552, 24) | -35..-32 x -2..2 | 11 chests |

   | fortress | (288, -240) | 12..24 x -23..-8 | 2 blaze spawners at (267, 70, -276) and (314, 70, -172), 3 chests |
   | end city with a ship | (1032, 1400) | 60..66 x 85..90 | 8 chests, 2 ender chests, 16 banners; in the ship the brewing stand with two Instant Health II potions, the elytra's frame at (1063, 149, 1394), the dragon head |

   Both reach past the 12 x 12 and 8 x 8 chunks asked for, so they were generated with more round them: `bds_1_26_51_seed_12345_fortress.json` has the 83 chunks with a part of the
   fortress (raw `seed_12345_fortress_20x20.json`), `bds_1_26_51_seed_12345_end_city.json` 9 x 8 chunks (raw `seed_12345_end_city_14x14.json`). The city's chests hold loot tables and
   seeds like the bastions'. Of 21 end cities looked at, this one alone showed a dragon head and an elytra; four more showed a brewing stand, so their ships may have been cut off by the 8 x 8 chunks looked at. No mobs are in the files.
5. **The End, seed 12345**, both areas whole in `bds_1_26_51_seed_12345_end_outer.json`: `chorus`, chunks 68..75 x 10..17 (2,129 chorus plants, 273 flowers, all of them `age` 5), and
   `islands`, chunks 72..79 x -10..-3, where only 3,828 end stone blocks stand; 53 of the 128 chunks are empty.

## The structures BDS saves with a chunk (tag 119)

Read from copies of 72 worlds plain BDS 1.26.51 saved. None has a record of tag 57,
the spawn areas of older versions. Some chunks with a structure have one of tag 119
instead; saving an edited chunk of a flat world deletes that key. The layout is in
[bds_structures.rs](../../crates/unastar/src/storage/bds_structures.rs), and every
one of about two thousand records fitted it.

- Listed: `minecraft:fortress`, `minecraft:pillager_outpost`, `minecraft:trail_ruins`,
  `minecraft:trial_chambers` and the abandoned camps. Later, kind by kind
  (`crates/unastar-data/data/measured/structure_records.json`): also `minecraft:monument`,
  `minecraft:swamp_hut`, `minecraft:desert_pyramid`, `minecraft:jungle_pyramid` and
  `minecraft:igloo`, and none for villages, mansions, mineshafts, strongholds, ancient
  cities, shipwrecks, ocean ruins, buried treasure, ruined portals, bastions and end cities.
- A record has the box around the structure and the boxes of its pieces, all cut to the
  chunk. A chunk that only the box around it reaches has a record without pieces.
- 24 boxes are inside out (the greatest corner below the least) and hold nothing.

**BDS spawns by the record**, not by the seed (`structure_record` of the technical sweep). A record written by hand onto a
plain floor of nether brick brought the fortress's five kinds, where there were none before, and BDS kept it. Records deleted
from a real fortress were there again after the next session. So the server writes the record for its own chunks too.

**To a saved chunk without a record BDS adds what its own seed has there**, whoever made the chunk. An empty record is deleted
at the next save; a name with one box that is inside out stays. So a chunk of ours without any of these kinds gets that
record, 88 bytes, once. It is not left out for the Bedrock-style generator, as its placement was never compared with BDS's.
The End gets none: no record was seen there. Played once: without a record 4 of 25 chunks got a fortress of the other seed and
6 of 25 its trial chambers, with the box 0 of 24 and 0 of 24, and the box stayed. Monuments, outposts, trail ruins, swamp huts
and camps came to no saved chunk, with or without it (one place each). BDS turns the order of the boxes round at every save,
so records are compared by what they say.

## Where a fortress's mobs come

From the same recordings, normal difficulty, every mob taken away as it came: a real fortress of seed 12345 with a player at
(41, 70, 826), and a floor of 97 x 97 with a netherrack roof whose chunks each got a record of one piece.

- **In the middle of a piece.** On the floor every herd stood on one of two blocks of its chunk, the middle of the floor and
  of the roof's top. In the fortress 212 of 214 blazes and wither skeletons stood in the middle of a piece as the record cuts
  it to the chunk, on a floor inside it; two stood a block beside. The middle of the box around the fortress saw none.
  Fixture: `crates/unastar/src/entity/spawning/testdata/bds-fortress-spots.json` (the chunks whose record we have).
- **No brick needed**: soul soil, soul sand and netherrack did as well when they were in the middle of a piece. Q18's "very
  nearly only on its bricks" and its "none nearer than 32 blocks" come from where those few places are.
- **Not nearer than 24 blocks**, like other mobs.
- **How often**: chunks with one piece had 11 to 14 herds in 2,400 ticks, where the rate of a chunk's turn (11 in 2,000 a
  tick) gives 13. Chunks with two pieces had 8 to 14 and one with five 11 and 16, so a turn is for one piece. Now and then two
  pieces of a chunk had a herd in the same tick (12 of 186 times), which is not copied.
- **Which kind** (herds on the floor, both runs): blaze 239, wither skeleton 232, magma cube 253, skeleton 289 and zombified
  piglin 372, of which the biome brings some of the last two. On the brick alone 209, 215, 231, 241 and 239: as frequent as one
  another. In the fortress magma cubes came less often, 52 times against 139 blazes: perhaps for want of room.
- **Herds**: zombified piglins alone, the others 2 (678) or 3 (315).
