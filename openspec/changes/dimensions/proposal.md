# Proposal: the Nether and the End

## Why

The owner decided to build the Nether and the End. A server runs the one dimension its config names, so a third of the
game is out of reach: portals do nothing, Nether and End mobs never spawn by themselves, and the Java-style generator's
finished Nether and End are never asked for. Several builders must be able to work on this at once, so the shape
comes first.

Prior work: decision [0010](../../../docs/decisions/0010-game-state-in-ecs-resources-plugins-outside-the-world.md) (state in
ECS resources), [0031](../../../docs/decisions/0031-parallel-chunk-generation-is-allowed.md),
[0034](../../../docs/decisions/0034-bound-the-java-native-session.md) and
[0053](../../../docs/decisions/0053-bedrock-terrain-uses-java-exact-noise.md) (generation),
[0038](../../../docs/decisions/0038-store-players-as-bds-player-records.md) and
[0045](../../../docs/decisions/0045-apply-client-packets-in-bds-network-and-player-passes.md); the solutions
[plugin-manager-runs-outside-the-ecs-schedule](../../../docs/solutions/server/plugin-manager-runs-outside-the-ecs-schedule.md) and
[background-unload-saves-must-hand-the-column-back](../../../docs/solutions/storage/background-unload-saves-must-hand-the-column-back.md);
the quirk "Commands / execute in". No earlier decision covers several dimensions. The unmerged integration branch (#71)
has portal frame code and two BDS recordings, no travel.

## What Changes

- One server runs the Overworld, the Nether and the End. Each is an ECS world of its own, and code that is given one
  cannot reach another ([decision 0102](../../../docs/decisions/0102-give-every-dimension-its-own-ecs-world.md)).
- Players change dimension through portals, `/tp`, `/execute in`, death and plugins. Mobs and items go through portals.
- Nether portals light, break, link and are built. End portals, the exit portal and gateways work.
- The Nether and the End are generated in both styles, their mobs spawn, and the dragon is fought.
- What depends on the dimension follows it: beds, anchors, water, lava, sky, weather, compasses, respawn.
- Worlds, player records and ticking areas keep their dimension. Existing worlds open unchanged.
- Config: `[world.nether]` and `[world.the_end]`. `world.dimension` stays for old single-dimension worlds.
- **BREAKING** for plugins: API 0.4.0 adds the dimension. Plugins built for 0.3.0 must be rebuilt.

The work is 12 lanes ([tasks.md](tasks.md)). After the first two, nine run side by side.

## Capabilities

### New Capabilities

- `dimensions`: what the server guarantees about several dimensions: isolation, server-wide state, travel, limits against
  hostile clients, idle dimensions, old worlds.

### Modified Capabilities

- `world-storage`: one provider for all dimensions; biome records by the dimension's height; the record of portals.
- `server-config`: the two new tables, the meaning of `world.dimension`, spawn rules for a player saved elsewhere.
- `worldgen-pipeline`: a generator per dimension, one pool for all.
- `plugin-host`: the 0.4.0 contract and which dimension a call without one means.

## Impact

- Crates: `unastar` (nearly all of it), `unastar-api` and `example-plugin` (0.4.0), `unastar_bedrock_codegen` (Nether rules),
  `unastar-data` (measured rules of the dimensions). `jolyne` and `valentine` have what is needed.
- Other lanes: block and actor code written for one world stays right, so open branches merge. Lane 3 waits for #145 and
  #146.
- Memory: up to three chunk sets, and three of the Java-style generator's sessions, which never forget a chunk (0034).

### Parity rows

228 open rows, by lane with their target, in [parity-rows.md](parity-rows.md). The main ones: `systems: world.dimensions`,
`mobs.end_fight`; `blocks: minecraft:portal`, `minecraft:end_portal*`, `minecraft:end_gateway`; `protocol:
ChangeDimensionPacket`, `BossEventPacket`; `worldgen: bedrock/nether/*`, `bedrock/end/*`; `entities: minecraft:ender_dragon`,
`minecraft:shulker`, `minecraft:strider` and the Nether mobs' `spawn_rules`. The `java/nether/*` and `java/end/*` rows are done
already. Most rows sit in families other lanes claim, so each lane narrows those claims first.

## Out of scope

- Custom dimensions from add-ons, ticking dimensions in parallel, maps, `/locate` in generated worlds.
- Caves, veins and plants of the Bedrock-style Nether at the very places BDS has them (its terrain and biomes are).
- Mob spawner blocks, villages, raids, the wither.
