# Parity rows each lane closes

Counted with a script over `docs/parity/*.toml` at `39d8448d`. "Open" is `missing` or `partial`. Patterns are full matches
of row ids. `partial, gap gone` means that the row's text about dimensions, portals or the Nether goes, while other gaps
keep it partial. `verified` needs a committed BDS capture that a test compares with, so it depends on
[bds-questions.md](bds-questions.md).

| Lane | Domain | Rows | Open | Target |
|---|---|---|---:|---|
| 1 Worlds | - | none: the parity diff must be empty | 0 | - |
| 2 Crossing | systems | `world.dimensions` | 1 | partial |
| | protocol | `ChangeDimensionPacket`, `ServerboundLoadingScreenPacket` | 2 | done; verified with Q1 |
| | protocol | `PlayerActionPacket` | 1 | partial, gap gone |
| | commands | `execute`, `teleport` | 2 | `execute` done; `teleport` partial (its gap is a rounding) |
| 3 Saving | systems | `world.persistence` | 1 | partial, gap gone (Data3D) |
| | commands | `tickingarea` | 1 | done |
| 4 Nether portals | blocks | `minecraft:portal` | 1 | done; verified with Q5 |
| | systems, blocks | `world.fire`, `minecraft:fire` | 2 | partial, gap gone |
| 5 End portals | blocks | `minecraft:end_portal`, `minecraft:end_portal_frame`, `minecraft:end_gateway` | 3 | done |
| | entities | `minecraft:eye_of_ender_signal` | 1 | done in worlds with strongholds |
| 6 Actors across | entities | `*/dimension_bound` but the dragon's two: arrow, creaking, fireball, fishing_hook, small_fireball, thrown_trident, wither_skull, wither_skull_dangerous | 8 | done |
| 7 The Nether in play | entities | `{ghast,magma_cube,zombie_pigman,piglin,hoglin,strider,enderman,skeleton,blaze,wither_skeleton}/spawn_rules` | 10 | done |
| | entities, items | `minecraft:strider`, `minecraft:strider/*` without `spawn_rules`, `minecraft:strider_spawn_egg/spawn_egg` | 49 | done, partial where riding or breeding is another lane's |
| | systems | `mobs.natural_spawning` | 1 | partial, gap gone |
| 8 Bedrock-style generation | worldgen | `bedrock/nether/*` (30), `bedrock/end/*` (2) | 32 | done; verified with Q23 |
| | worldgen | `bedrock/feature/{crimson,warped,nether}_*` | 12 | done (#167 brings them to partial) |
| 9 The End in play | entities | `minecraft:shulker`, `minecraft:shulker_bullet` and their sub-rows | 31 | done |
| | blocks, items | `minecraft:chorus_flower`, `minecraft:shulker_spawn_egg/spawn_egg` | 2 | done |
| 10 Dragon fight | systems | `mobs.end_fight` | 1 | done; verified with Q21 |
| | systems | `interface.titles_hud` | 1 | partial, the dragon's bar gone from the gap |
| | entities | `minecraft:{ender_dragon,ender_crystal,dragon_fireball}` and their sub-rows | 48 | done |
| | items, blocks | `minecraft:ender_dragon_spawn_egg/spawn_egg`, `minecraft:dragon_egg` | 2 | done |
| | protocol, commands | `BossEventPacket`, `mobevent` | 2 | done; `mobevent` partial (patrols and traders are elsewhere) |
| 11 Rules of the dimensions | systems | `world.liquids`, `world.lighting`, `world.weather`, `player.sleeping`, `player.death_respawn` | 5 | partial, gap gone |
| | blocks | `minecraft:water`, `minecraft:bed`, `minecraft:wet_sponge`, `minecraft:respawn_anchor`, `minecraft:lodestone` | 5 | `wet_sponge`, `respawn_anchor`, `lodestone` done, others partial, gap gone |
| | items | `minecraft:water_bucket/bucket` | 1 | done |
| | protocol | `SetSpawnPositionPacket`, `PositionTrackingDBServerBroadcastPacket`, `PositionTrackingDBClientRequestPacket` | 3 | done |
| 12 Plugins | - | none; `platform.plugins` stays done | 0 | - |
| All | | | **228** | |

**The Java-style rows need nothing.** Of the 128 worldgen rows about the Nether and the End, 84 are `java/nether/*` (72) and
`java/end/*` (12), and all are `done` or `verified`, because they describe the generator. No player could reach one so far.
Only the 44 Bedrock-style rows in lane 8 are open.

**Rows that stay with others.** `mob_spawner` (fortress and bastion spawners place the block; making it spawn is a blocks
row), `player.maps`, `minecraft:happy_ghast` (flyers), piglin and hoglin behaviour (#163), `crafting.loot_tables`.

**Claims.** Most of these rows are inside families that `docs/parity/claims.toml` gives to `lane ENT`, `BLOCKS`, `LIQUIDS`,
`ITEMS`, `COMMANDS`, `SYSTEMS` and `BED`, and an overlap fails `parity check`. The first commit of each lane narrows those
claims to leave its rows out and adds its own with `change = "dimensions"`.
