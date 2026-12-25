# What the open rows of `systems.toml` still lack, all branches counted

Read on 2026-12-25 from `docs/parity/systems.toml` of `feat/systems-round-4` and of the 27 open feature
branches (`git show origin/<branch>:docs/parity/systems.toml`, each against its merge base): 57 rows are not
`done`. The first table says what is missing once every branch is in; the second has the text a row should
have then, for whoever joins them. Branches changed a row's text from an older base, so taking either side of
a conflict loses something in the rows of the second table.

## What is really missing

"Measure" is work for BDS (`verification-backlog.md`), "build" is code nobody has.

| Row | Closed by | Left on top |
|---|---|---|
| crafting.anvil | | Measure: enchantment slots of shears, shields, flint and steel |
| crafting.enchanting | | Measure: the item left in the table on leaving, dying and saving |
| crafting.enchantments | this PR (frost walker, soul speed wear) | Build: players throwing tridents (only the drowned do), with riptide, loyalty and channeling; lunge; seven small interactions the row lists |
| crafting.loot_tables | #194, #207 | Build: BDS's draw order and slot scatter of seeded chests |
| crafting.stonecutter_loom_cartography | #194, #207 | Measure: a real client's request for a filled map |
| crafting.trading | #175, #190, #204 | Build: old trade tables; measure: no trade is captured |
| interface.camera | | Build: splines; aim assist is the client's |
| interface.chat | | Measure: the format of plain chat |
| interface.player_list | #196 (locator bar) | Measure: a skin changed during play |
| interface.sounds_particles | | Measure only: footsteps, creative landings, relayed sounds |
| interface.titles_hud | #188, #196, #199 | Measure: the wither's boss bar. Nothing to build |
| mobs.end_fight | #188, #199 | See the row of #199: starting, respawning and saving a fight |
| mobs.game_events | #201 | Build: the eight events its row lists |
| mobs.leads | | Build: fliers and swimmers follow, quad-damped spring, rotation, sounds |
| mobs.natural_spawning | #192, #204, this PR (daylight from the side) | Build: `delay_filter`, `mob_event_filter`, `player_in_village_filter`, biome filters |
| mobs.pathfinding | | Build: amphibious paths, targets in a door's cell, looking for ladders |
| mobs.patrols_and_phantoms | #179, #204 | Measure only |
| mobs.raids | #204 (ravagers: their own lane) | Build: saving a raid, bells, hiding and celebrating villagers |
| mobs.riding | #169, #172, #174, #183, #184, #186 | Parrots ride players on #186. Measure: seats of mobs |
| mobs.villages | #175, #190, #204 | Build: villagers, cats and golems of generated villages, merging, BDS's records |
| performance.chunk_streaming, generation_speed | | Another lane; a committed comparison with BDS |
| platform.addons, resource_packs, server_config | | Other lanes; `server.properties` keys are nobody's |
| player.abilities_permissions | #203 in part | Build: default permission level, custom abilities saved, clear line to a block |
| player.achievements | | Measure first: see below |
| player.block_breaking, block_placing | | Measure; the blocks' own rows |
| player.combat | | Build: thrown tridents, strict facing; measure: critical hits on ladders, in water, riding |
| player.damage_sources | | Build: freezing players slowed (movement lane); measure: lava's burn time |
| player.death_respawn | #208 (anchors), this PR (spread) | Build: spread of the first join, a dead player's rejoin at a lost bed |
| player.experience | #175 (trades), this PR (broken furnaces) | Measure: breeding's amount. Nothing to build |
| player.fishing | | Three small copies the row lists |
| player.game_modes | | Build: order of the mode's packets, can-place-on for buckets used in the air |
| player.inventory | #175 (trades), this PR (beacons) | Nothing: `done` once both are in |
| player.maps | #194, #207 | Build: a map carried but not held, one in another's hand |
| player.movement | #131 | The movement lane |
| player.sleeping | | Measure only |
| player.status_effects | this PR (beacons, conduits) | Client-side effects: nothing a server does with them is known |
| world.block_updates | this PR (scheduler) | Build: saving the ticks that wait (persistence lane) |
| world.chunk_ticking | #146 | Build: the disk centred on the block position |
| world.dimensions | #178, #185, #199, #208 | Portals and gateways, by those lanes |
| world.explosions | | Build: a TNT nobody lit as the attacker of its explosion, a source inside a solid block, block changes with the next tick; measure the rest |
| world.falling_blocks | | Build: suspicious sand and gravel break; measure: an anvil's landing |
| world.fire | | Build: humid biomes, campfires; portals by the Nether's lane |
| world.game_rules | #197, this PR | Measure: rules switched off. Nothing to build |
| world.lighting | #199 (dimensions), this PR (from the side) | Build: daylight detectors (redstone); measure: how light spreads |
| world.liquids | #208 (evaporation) | Build: BDS's order of ticks due together, settling of new terrain |
| world.persistence | #145, #205 | The persistence lane |
| world.pistons | | Build: players pushed; measure: other axes |
| world.random_ticks | this PR (light) | Build: poplar saplings; rates to measure |
| world.redstone | #201 (sculk sensors) | Build: target blocks, daylight detectors, circuits of loaded chunks |
| world.structure_blocks | #197 | Build: corner detection; export is the client's |
| world.structures_hardcoded, world_border | | Other lanes |
| world.weather | #174, #204 | Build: snow that thins out, strikes on dropped items |

## Texts for the join

| Row | `gaps` with all branches in |
|---|---|
| crafting.enchantments | the base's, with "missing: riptide, loyalty and channeling, lunge" and "frost walker acts on players only, not on mobs that wear it" |
| player.inventory | status `done`, no gaps (after #175); its `tests` need a trade |
| protocol: ItemStackRequestPacket | "beacon" goes from the refused list with this PR, "trade" with #175 |
| player.experience | drop "no experience from trading" (#175) and keep the furnace's provisional |
| player.death_respawn | keep "a player that joins for the first time stands at the world spawn itself" and #208's anchor sentence; drop "BDS spreads world-spawn respawns ..., unastar uses the spawn itself" from #208 |
| world.game_rules | #197's list of read rules plus doMobLoot, doEntityDrops, doFireTick, doWeatherCycle, doInsomnia, spawnRadius and projectilesCanBreakBlocks; no rule is left unread. #197's "doMobLoot is kept but no drop asks for it" is out of date |
| world.lighting | block light is stored and updated; sky light is read from the block column and searched for from the side (decision 0140); daylight detectors do not read light |
| mobs.natural_spawning | drop the clause on sky light from every side; #204 closes `spawn_event`, #192 does not |
| world.random_ticks | drop the clause on sky light from every side |
| world.redstone | #201's, less "lightning rods": a struck rod gives its pulse (blocks: minecraft:lightning_rod) |
| world.weather | missing: snow that melts or thins out after a snowfall, strikes on dropped items, the weather filters (weather, weather_at_position) |
| world.liquids | #208's |
| interface.titles_hud | #199's |
| mobs.riding | mobs ride mobs, minecarts and boats, and players ride saddled pigs, striders, camels, llamas, nautiluses, minecarts, boats, harnessed happy ghasts and the horse family, which they tame, equip, steer, jump and dash with; then #186's text from "a player that gets off onto a happy ghast" on |
| mobs.patrols_and_phantoms | #204's |

## Achievements: what a dedicated server sends

The protocol has a packet of its own, `AwardAchievement`, that names one of 78 achievements to a client, and
the older telemetry event, whose types include an achievement. So a server can award them. Whether BDS does,
for which of them, and to whom, is not known here: every committed session has cheats or commands in it or
does nothing that earns one, and the 514 telemetry packets of the protocol probes were counted and not kept.
Building it from the names alone would be guessing. One recording of the first minutes of a survival world
without cheats settles it; the scene is in session P1 of the [backlog](verification-backlog.md).
