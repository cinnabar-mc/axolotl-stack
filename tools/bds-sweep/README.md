# BDS extraction lane (T1 captures, T2 sweeps)

Measures BDS 1.26.51 on loopback so unastar can copy it (decisions D3/D4):
packet captures with `bds-extractor` (T1) and built-in facts with an Endstone
sweep harness (T2). Everything here needs a BDS runtime: the shared one
(`C:/Users/jvigu/orca/bds-runtime`, one session at a time) or a parallel slot
(see [Parallel slots](#parallel-slots)). Never launches the Minecraft client.

| File | Role |
|---|---|
| `bds_runtime.py` | Starts/stops the BDS of one runtime, `BDS_RUNTIME` on `BDS_PORT` (plain or under Endstone): refuses when a `bedrock_server` from that runtime's `server/` runs or the port is bound, backs up and restores `server.properties`, harness-owned world names only, graceful `stop` |
| `capture.py` | T1: two `bds-extractor --capture-dir` sessions on plain BDS (member join; operator join + `/summon` of every summonable identifier) into `<runtime>/captures/1.26.51/<UTC>/`; `--commands FILE` runs one operator session of scripted commands instead (`operator-commands/command-outputs.json`, plus `console-outputs.json`: BDS's console lines by step, typed for `!console` steps; `allowlist.json`, `permissions.json` and `keys/` are restored afterwards) |
| `command-script.txt` | The vanilla command feedback script for `capture.py --commands` (`# segment: NAME` groups lines that unastar's tests replay together; every segment leaves the world as it found it; `!console COMMAND` runs on the server console, `!join NAME` / `!leave NAME` bring a second player in and out) |
| `capture.py --pair FILE` | Two or more overlapping operator sessions on one fresh world: `host/` runs FILE, guests join and leave during it (`--guests N`, one after the other or `--guest-gap S` seconds apart and online together); for what BDS sends online players when others join and leave |
| `illager_fixture.py` | Makes unastar's tables of evokers, vexes, pillagers, ravagers, witches and raids (`mob/ai/testdata/bds-1.26.71-*.json`, `mob/raid/testdata/`) out of runs of the `technical.py` groups `evokers`, `wololo`, `pillagers`, `holding`, `patrols`, `witches`, `roars` and `raid_rings`, and of `hurts` of [bds-gametest](../bds-gametest/README.md) ([findings](../../docs/research/illagers-bds-1.26.71.md)) |
| `roster_probe.py` | Player-colour reuse probe: a guest leaves before the next one joins (schedule in its docstring) |
| `commit_roster_fixtures.py` | Copies the roster packets of `--pair`/probe runs into `crates/bds-extractor/captures/1.26.51/roster/` |
| `capture.py --guest-commands/--guest-client-data/--client-data/--blob-cache` | `--pair` guests run a script (commands and `!` client actions) or log in with ClientData fields (a skin); the host or `--commands` session can too, or claim a blob cache |
| `protocol_probe.py` | Protocol probes (`relay`, `abilities`, `cache`, `cache-miss`, `skins`, `ddui`, `book`, `pick`, `pick-actors`, `pick-reach`, `pick-data`, `size`, `open-rows`): players with custom skins and client-packet scripts, server-console permission and game mode changes on a timeline, one short session per login or close reason, packets grown until BDS refuses one (docstring). `open-rows` is session N1 of [the backlog](../../docs/research/verification-backlog.md), which says how to play it and what good output is |
| `commit_protocol_fixtures.py` | Copies the relay, ability, skin and refusal packets and each session's packet timeline into `crates/bds-extractor/captures/1.26.51/protocol/`; `--sent-sizes` keeps only the sizes of the client's packets (the `size` probe), `--answers` every packet after the join (the `open-rows` probe) |
| `command_digest.py` | `command-outputs.json` to a readable per-command `digest.md` (CommandOutput fields, key fields of every other packet) |
| `commit_fixtures.py` | Copies the committed subset of a capture into `crates/bds-extractor/captures/1.26.51/` (see the crate README); `--commands CAPTURE` commits a command session's `feedback.json` |
| `scripts/command-order.txt` | A `bds-sweep-client --script` script: block commands sent right before (or one input before) the input that starts breaking the block, on plain BDS (flat world, survival, operator) |
| `command_order_fixture.py` | Cuts a capture of `scripts/command-order.txt` into `crates/unastar/src/server/game/testdata/bds-command-order.jsonl` (commands, inputs and crack starts of four scenarios) |
| `pvp_race.py` | Packet-order and PvP race captures: `script CASE` writes a script for `order_probe` (cases in `pvp_race_scripts.py`), `run SCRIPT [--join-order BAC] [--property KEY=VALUE]` plays it on plain BDS (new flat survival world, everyone operator) and keeps `events.jsonl` in `<runtime>/captures/1.26.51/pvp-race-<UTC>/` |
| `pvp_race_scripts.py` | The race matrix: held attacks (`queue`, `model`), mutual hits, victim input, sprint and sneak, crits, reach, bursts, lag, hurt window, kills, pairs of players at one health (`pairs`, `both-low`), teleports |
| `pvp_race_summary.py` | Groups an `events.jsonl` by trial: hurt, health, knockback, crits, corrections, actor flags, sounds, with input-tick stamps made relative; prints each variant's outcome distribution and the output-burst timing; marks trials that span a BDS stall |
| `packet_order_table.py` | What came of each packet order of batch 8 (`switch-hit`, `switch-other`, `silent`, `step=PLAYER_EDGE:COW_EDGE`): one line an outcome, in the server's order, over all captures given; `--raw` with ticks and bursts |
| `pvp_race_fixture.py` | Cuts captures into `crates/unastar/src/server/game/testdata/pvp-race-*.jsonl` (header with outcome distributions, then one trial per variant) |
| `technical.py`, `technical/` | Contraptions on plain BDS, tick by tick: a script pack (`technical/main.js`) builds the scenarios of one group (`technical/scenarios/GROUP.js`, with the command blocks, functions, players or a server restart its `GROUP.py` asks for) from commands and prints every change of the blocks, containers and entities it watches. `run GROUP --repeat 2`, `show FILE`, `fixture GROUP` (into `crates/unastar-data/data/measured/technical/`). No client unless a group names players. Findings: `docs/research/technical-bds-1.26.51.md` |
| `technical/scenarios/wither_fight.js`, `wither_half.js`, `technical/wither_cases.js`, `wither_table.py` | The wither ([what it does](../../docs/research/wither-bds-1.26.71.md)): one for each of up to ten players, brought to a share of its health (`SHARES`, `BESIDE`, `HOWS`, `DIFFICULTY`), or among blocks, mobs and blows (`SET=blocks`, `half`, `harms`, ...); the table unastar's tests read |
| `census_tables.py` | The census of the mobs out of `technical.py` runs: how often a viewer hears of each (`cadence`), the records BDS saves (`records`), what spawns draw (`drawn`), to `measured/mobs/` |
| `technical_wire.py`, `backlog_tables.py` | What BDS sent the client in a `technical.py` run (seats, trade screens, actor data, vehicle corrections) as cases of that run; compact tables out of the runs that answer `docs/research/verification-backlog.md`, with the rows that differ from our data |
| `level_data.py` | Where BDS saves level data: `measure` gives every value of a new flat world a non-default setting from the console and an operator player (`bds-extractor --uuid`), stops, reloads and queries it (and a second player lists the scores while the first is offline); `clocks` checks which clock BDS loads; `import WORLD` opens a world unastar wrote and asks the same queries; `daylock` measures `/daylock`; `dump WORLD` prints `level.dat` and the level records; `fixture` writes `crates/unastar/tests/fixtures/bds_1_26_51_level_data.json`. Reads world copies with `leveldb_read.py`; snapshots stay in OUT |
| `dimensions.py` | How BDS handles the Nether and the End, on plain BDS with `bds-sweep-client` players: dimension changes and clients that answer them badly (`travel`, `answers`), portals (`frames`, `links`, `places`, `builds`, `forced`, `waits`), what goes through them (`travellers`, `kept`), ender pearls (`pearl`, `bubbles`, `stasis`, `pearl-chunk`, `breeze`), rules per dimension (`rules`, `water`, `buckets`, `lights`, `elsewhere`, `idle`, `beds`, `deaths`, `compass`), spawning (`spawning`, `piglins`), the End (`end`, `pillars`, `crystals`, `crystal-loss`, `dragon`, `perch`, `dragon-far`, `egg`, `fight-record`, `respawn`, `gateway`, `shulker`) and the generated terrain (`terrain`, `regions`, `locate`); `exchange CAPTURE` prints a capture between its marks. Findings: `docs/research/dimensions-bds-1.26.51.md`. Set `BDS_SWEEP_BIN` to a copy of the client's folder to rebuild while it runs |
| `old_chunks.py` | What BDS makes of chunks with the names of 1.18.30 and 1.17 and of chunks without its own metadata: a scene BDS saved, changed on disk, opened and saved again; `--fixture` writes `crates/unastar/src/server/game/testdata/bds-old-chunks.json` |
| `saved_world.py` | Blocks, biomes, block actors and nether portal records of a saved world, read from a copy; `box` prints a region |
| `region_fixture.py` | Any rectangle of chunks of a saved Nether or End as a fixture: block states, block entities, biomes; `terrain_fixture.py` uses it for the first two |
| `terrain_fixture.py`, `dimension_fixture.py`, `spawning_fixture.py`, `end_fixture.py`, `fight_record_fixture.py`, `locate_fixture.py` | Write the fixtures of those runs: `crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_{nether,end,structures}.json` `bds_1_26_51_end_fight.json` and `bds_1_26_51_dragon_record.json`, `crates/unastar/src/dimension/travel/testdata/bds-*.jsonl`, `crates/unastar/src/entity/spawning/testdata/bds-nether-spawns.json` |
| `place.py` | What `/place` answers and builds: features, feature rules, jigsaw structures and pools, each on a pad of its own in a flat world; `fixture` writes `bds-place.json` |
| `command_probe.py` | Console and operator-player answers for commands `command-script.txt` does not cover (`reloadconfig`, `reloadpacketlimitconfig`, `wsserver`, `script`, `place`, `locate`, `ride`, `packstack`, `/give` refusals, malformed `/tellraw` JSON, syntax-error tokens) on a new flat world; `depth` runs long `/execute` chains on the console, starting BDS again after each one it exits on (a player's CommandRequest over 550 bytes is refused with a packet violation); `fixture` writes `crates/unastar/src/command/exec/testdata/bds-command-probe.json` (local paths redacted) |
| `hidden_commands.py` | The commands the server runs but does not advertise (`codebuilder_actorinfo`, `querytarget`, `listd`, `gettopsolidblock`, `agent`, `clearrealmevents`): six scripted players (operator, members, visitor) and the console type them with cheats on and off and feedback off, an operator, a member and a visitor send them through `bds-extractor` with other command origins, request ids, UUIDs, player ids and versions (`origins`, `data`, `types`), and some hundred names public lists have are tried one by one. `run OUT [--only SESSION]` twice, then `fixture OUT OUT2` writes what both runs share to `crates/unastar/src/command/exec/testdata/bds-hidden-commands.json`. Recorded with `BDS_VERSION=1.26.71`; needs `bds-sweep-client` and `bds-extractor` in `--client-dir` |
| `le_nbt.py` | Little-endian NBT reader and writer (types and compound order kept) for `level.dat` and level records, independent of unastar |
| `player_script.py` | Plain-BDS scripted player captures: a timed script of console commands and client orders with every client's packets recorded (see [Movement](#movement)) |
| `packs/`, `scripts/packs-*.txt` | Small packs and the scenes that ask BDS about packs and `server.properties` (session K1 of [the backlog](../../docs/research/verification-backlog.md)); `player_script.py` installs the packs a script names |
| `player_fixture.py` | Distils `player_script.py` captures into a value-only test fixture: per phase the subject's inputs, the packets one client got about the subject, the subject's attributes before the phase, and the teleports and corrections BDS sent it |
| `authority_fixture.py` | Distils movement-authority probes (a subject misreporting its position on purpose, and a viewer) into a compact value-only fixture: per phase the subject's inputs, BDS's own copy of it from the viewer's `MovePlayer` relays, and the corrections and teleports BDS sent; `crates/unastar/src/entity/player_life/testdata/bds-1.26.51-authority.json` |
| `dragon_fixture.py` | Distils the dragon's runs of `dimensions.py` (`end`, `pillars`, `fight-record`, `crystals`, `crystal-loss`, `perch`, `respawn`), all from one folder of captures, into `crates/unastar/src/entity/dragon/testdata/` and `crates/unastar/src/entity/mob/testdata/bds-1.26.51-dragon-death.json` |
| `block_names.py` | `script OUT` writes a `/testforblock` script over every palette block; `table CAPTURE` turns its capture into `crates/unastar-data/data/measured/block_name_keys.json` |
| `sweep.py` | T2: one sweep job under Endstone with `bds-sweep-client` as the player; output in `<runtime>/sweeps/1.26.51/<kind>-<UTC>/` |
| `endstone-sweep/` | The Endstone Python plugin that runs jobs server-side (inert unless `BDS_SWEEP_JOB` is set) |
| `summarize.py` | Raw sweep results to `crates/unastar-data/data/measured/` + `manifest.json` |
| `knockback_fixture.py` | `knockback` sweeps (run with `--client-capture`) to the committed knockback fixture `crates/unastar/src/entity/mob/combat/testdata/bds-1.26.51-knockback.json`: per-tick mob positions, knockback events, and the mob's position and motion packets |
| `replication_fixture.py` | `knockback --items cadence` / `cadence2` / `cadence3` sweeps (run with `--observer --client-capture`) to the committed replication fixture `crates/unastar/src/entity/mob/net/testdata/bds-1.26.51-replication.json`: per-tick actor state, where each viewer stood, and each viewer's `AddActor`, `MoveActorDelta` and `SetActorMotion` about the actor (a vehicle's deltas matched with its wire offset) |
| `range_fixture.py` | `range` sweeps (one per view / simulation distance) to `crates/unastar/src/entity/testdata/bds-1.26.51-send-range.json`: each marker's kind and position, the observer's steps, and the step and tick of every add and remove it got |
| `player_relay_fixture.py` | `walk` sweeps to `crates/unastar/src/server/testdata/bds-1.26.51-player-relay.json`: for every input of the sweep player, the input it sent and the `MovePlayer` the observer got for it |
| `pvp_items.py` | The `pvp` job's items: three lockstep clients (A attacker, B victim, C second attacker) and what each sends tick by tick (`numbers`, `reach`, `hurt`, `extra`) |
| `pvp_fixture.py` | `pvp` sweeps (with `--client-capture`) to `crates/unastar/src/entity/player_life/testdata/bds-1.26.51-pvp.json`: per trial the setup, every attack in the tick and order BDS applied it with both players' state, the hits, and the packets about each player and the hit feedback (needs `bds-sweep-dump` built) |
| `spawn_bonus_fixture.py` | `bonus` sweeps (with `--keep-world`; their actor records dumped by `cargo run -p unastar --example bds_actor_records`) to `crates/unastar/src/entity/mob/persistence/testdata/bds-1.26.51-spawn-bonus.json`: per kind, how many were saved and every `RandomSpawnBonus` amount |
| `effects_fixture.py` | `effects` sweeps (run with `--client-capture`) to the committed effects fixture `crates/unastar/src/entity/effects/testdata/bds-1.26.51-effects.json`: per item the commands and their ticks, every damage event, the mob's position and health per tick and every `MobEffect`, effect actor data, `UpdateAttributes` and `ActorEvent` about the mob or the player, each on the tick of the `bds-sweep:mark` before it (decoded with `bds-extractor --decode`) |
| `mooshroom_fixture.py` | `mooshroom` sweeps (`--items basic` and `--items geometry`, run with `--client-capture`) to `crates/unastar/src/entity/mob/interaction/testdata/bds-1.26.51-mooshroom.json`: per item the mooshroom's feet, facing and events, and per interaction BDS let through the player's eyes and held item, the particle level event, the held slot afterwards, the sounds, the mark variant, the dropped items and the actor it turned into, each with its tick |
| `script.py` | Plays a `bds-sweep-client --script` scenario against plain BDS (no Endstone) and records the client's packets; the same script runs against unastar with `bds-sweep-client --addr <unastar> --script ...` |
| `scripts/breaking.txt` | Survival block breaking scenarios: by hand, tools, instant, abort, a frozen client, Haste, a block above, client predictions on time and early, `StopDestroyBlock`, blocks put back where a break goes on, a burst of inputs |
| `breaking_fixture.py` | Cuts the committed breaking fixtures (`crates/unastar/src/server/game/blocks/testdata/bds-breaking*.jsonl`) out of a `script.py` capture of `scripts/breaking.txt` (or other windows, `--windows`), with a second player's packets moved onto the first player's clock (`--observer`) |
| `scripts/breaking-2.txt`, `scripts/breaking-observer.txt` | Breaking seen by a second player (run with `script.py --observer scripts/breaking-observer.txt`), creative breaking (a start, a start and prediction in one input, a sword) and a `CreativeDestroyBlock` action, which ends the session |
| `scripts/breaking-3.txt` | Other blocks put where a break goes on: obsidian or coarse dirt on the air of a dirt break, a block swapped and a tool selected mid-break, a released break, obsidian and dirt on the air of obsidian broken with a diamond pickaxe |
| `scripts/unbreaking.txt`, `scripts/unbreaking-events.txt`, `unbreaking_script.py`, `unbreaking_table.py` | Wear with Unbreaking 0-III: a pickaxe breaking stone every input, four armour pieces taking `/damage`, flint and steel lighting netherrack (`unbreaking.txt`); a pickaxe and an iron spear hitting pigs, a sword breaking cobweb, an elytra gliding, and a pickaxe and a helmet worn from one short of their durability (`unbreaking-events.txt`, `--kinds attack,spear,sword,elytra,threshold`); the table counts samples and points worn per wear event (`crates/unastar/src/server/game/durability/testdata/bds-unbreaking.json`) |
| `scripts/creative-break-items.txt` | A creative start on stone with each sword, the trident, the mace, each spear and other items held: which break nothing |
| `scripts/spears.txt` | Spear scenarios with named pigs: plain hits and the attack cooldown (its last input, its category, three hits in one input), jabs without a target for every tier (also packed into the input), missed swings, holding a spear, a sword's reach |
| `scripts/enchant-spears.txt` | `/enchant` with every enchantment (and Lunge III/IV) on a fresh spear of every tier |
| `scripts/use-items.txt` | The spyglass, goat horns 0-7, potions 0-46 and ominous bottles 0-4 drunk to the end, and an elytra (see `scripts/elytra.txt`) |
| `scripts/records.txt` | All 22 music discs into a jukebox and out, a disc on a playing jukebox, creative, breaking a playing jukebox, disc 11 to its end |
| `scripts/elytra.txt`, `scripts/elytra-2.txt`, `scripts/elytra-3.txt` | Gliding with and without an elytra; potions drunk facing south, north and down (where the drink sound plays); which jump inputs start a glide; seven glides with the elytra's damage read back (an item use makes BDS resend the inventory, armour included) |
| `scripts/ore-xp.txt`, `scripts/ore-xp-2.txt` | Experience from breaking ores, sculk blocks and the spawner: 30 breaks each with an Efficiency V netherite pickaxe, Silk Touch, then the hoe, a wooden pickaxe and the hand |
| `experience_table.py` | Experience orbs per break of an `ore-xp` capture (`bds-sweep-dump ... --input-tick --name AddActor` piped in) as the committed table `crates/unastar/src/server/game/block_drops/testdata/bds-block-experience*.json` |
| `scripts/foods.txt`, `scripts/foods-2.txt`, `food_script.py` | Every vanilla food eaten once (suspicious stew per data value) at easy difficulty, each after a Hunger drain sized so its nutrition fits; then the chance foods again, dried kelp and the Saturation effect at food 10. `food_script.py` prints them |
| `food_table.py` | Per food of a `foods` capture: the food level, saturation and exhaustion before and after the eat, the effects added and removed, `CompletedUsingItem`, slot 0 and sounds, as the committed tables `crates/unastar/src/server/game/item_use/testdata/bds-foods*.json` |
| `scripts/containers-flint.txt` | Every container block placed by a survival click (which BDS announces with actor data), then flint and steel on an unlit candle, netherrack, an unlit campfire and stone |
| `scripts/tool-use.txt`, `tool_use_script.py`, `tool_use_fixture.py` | Hoes, shovels, axes, honeycomb and shears clicked once on every block they convert or refuse (faces, a block above, from below, creative), then wear with Unbreaking 0 and III (an axe stripping logs, a hoe tilling dirt, a shovel flattening grass, shears shearing named sheep with `interact-named`) and husks given an iron spear killed by the player; `tool_use_fixture.py cases` cuts the click windows (`crates/unastar/src/server/game/item_use/testdata/bds-tool-use.jsonl`, `-cases.json`), `table` counts the wear and the dropped spears (`bds-tool-use-wear.json`) |
| `scripts/items-6-food.txt`, `items-6-shield.txt`, `items-6-totem.txt`, `items6_script.py`, `items6_table.py` | Raw chicken, rotten flesh and poisonous potato eaten 150 times each (`items6_table.py food`: how often the effect landed, `item_use/testdata/bds-food-chances.json`); a sneaking player with a shield hit by `/damage ... entity` a pig in front or behind, at easy difficulty, and attacked by a vindicator; totems of undying in each hand, a pop with effects held, void damage and `/kill` (`items6_table.py cases shield|totem`: replay fixtures `item_use/testdata/bds-shield*`, `bds-totem*`). `combat_fixture.cut` keeps client commands with `also_c2s` |
| `scripts/throwables.txt` | Snowballs, eggs, ender pearls (and their cooldown), experience bottles, wind charges, splash and lingering potions thrown ahead and straight down, survival and creative |
| `scripts/throwables-2.txt`, `scripts/throwables-2-observer.txt` | Poison splashed at the thrower's feet with a second player (`--observer`) 1 to 4.5 blocks away, water splashed beside fire, then every potion data value 0-46 |
| `scripts/buckets-eggs.txt` | Water, lava and powder snow buckets placed and taken (a one-block pit keeps liquids still), water into a slab, milk, the fish buckets, creative; cow, pig, chicken and zombie spawn eggs (peaceful), a side face, creative, the air and a monster spawner |
| `scripts/absorption-stacking.txt` | Two absorption sources on a survival player: a golden apple then an enchanted golden apple, the reverse, a golden apple twice, `/effect absorption` then a golden apple (read the `absorption` attribute; fixture `crates/unastar/src/entity/effects/testdata/bds-1.26.51-absorption-stacking.json`) |
| `scripts/liquid-layer-writes.txt` | Commands writing blocks that keep water into one-block water holes (`/setblock` a fence, `/fill` a slab) and stone or air over them: which block layers BDS sends |
| `scripts/subchunk-flood.txt` | A flooding client (`bds-sweep-client` order `subchunks CX CY CZ COPIES ENTRIES`): 20 copies of a 256-column request around the player, 200 copies of 1024 sub-chunks 1000 columns away, one request of 5000; what BDS answers and whether it disconnects |
| `scripts/sleeping.txt`, `scripts/sleeping-2.txt` (with `--observer scripts/sleeping-2-observer.txt`), `scripts/sleeping-3.txt` and `scripts/sleeping-5.txt` (the same observer), `scripts/sleeping-4.txt`, `sleeping_fixture.py` | Beds: clicks by day and night, in reach and out, with monsters, rain and thunder, a second player asleep or awake, `playersSleepingPercentage`, walls beside the bed, a teleport, `/time set` and `/damage` on a sleeper, and a death; `sleeping_fixture.py` pairs each click with its script setting and keeps BDS's answers, stand-up spots, nights and actor data (`crates/unastar/src/entity/player_life/testdata/bds-1.26.51-sleeping.json`) |
| `scripts/respawn.txt`, `respawn_fixture.py` | The respawn screen: deaths with and without a spawn point, away from it, with the point's block filled, after `/clearspawnpoint` and with `doImmediateRespawn`; `respawn_fixture.py` keeps every `Respawn` BDS sent (`crates/unastar/src/entity/player_life/testdata/bds-1.26.51-respawn.json`) |
| `scripts/give.txt`, `give_script.py`, `give_table.py` | `/give` of every registry item to an empty inventory; `give_table.py` keeps the slot BDS resent for each (`crates/unastar/src/command/exec/testdata/bds-give.json`) |
| `fishing_fixture.py` | Cuts the casts out of a client-diff `fishing` recording: the client's use packets, what BDS sent about the hook, its catch and the rod by server tick, and the wear of each reel (`crates/unastar/src/server/game/item_use/testdata/bds-fishing.json`) |
| `combat_fixture.py` | Cuts replay fixtures out of a `script.py` capture: the client's inputs and actions with BDS's hurt, health, cooldown, sound and flag packets inside scenario windows (`crates/unastar/src/entity/mob/combat/hit/testdata/bds-spears.jsonl`), or the requests of one command and their outputs (`--commands enchant`, `crates/unastar/src/item/testdata/bds-enchant-spears.jsonl`) |
| `ranged_fixture.py` | `ranged` sweeps (every item set, run with `--client-capture`) to `crates/unastar/src/entity/mob/combat/testdata/bds-1.26.51-ranged.json`: per item the difficulty, the mob, the player and the setup blocks, the target / facing / shaking flag changes, every arrow (sample, AddActor position, velocity, rotation, owner, aux, the batch's sounds, the player's feet, when it stuck and was taken), damage events, the player's `MobEffect`s, and the mob's positions when it moved |
| `silverfish_fixture.py` | `silverfish` sweeps (run with `--client-capture`) to `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-silverfish.json`: per merge item the pit's block, mobGriefing, the spawn feet, the `SilverfishMergeAnim` tick, the block that changed (position, network id) and the `RemoveActor` tick; per wake item the hurt tick, the infested cells and per tick the destroy particles, the bare block updates and where each released silverfish's `AddActor` stood |
| `creeper_fixture.py` | `creeper` sweeps (run with `--client-capture`) to `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-creeper.json`: per item the creeper's and the player's feet every tick, whether the player was a target, the actions, and the creeper's `TARGET`, `IGNITED` / `POWERED` / `MOVING` flag changes, `FUSE_TIME` values, sounds, explosion level event and `RemoveActor`, each with its tick; a later sweep's item replaces an earlier one of the same name |
| `slime_fixture.py` | `slime` sweeps (run with `--client-capture`) and `slime-spawn` runs to `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-slime.json`: per item the mob, its size, its first 120 ticks, every tick its ground contact or yaw changed and its hops; for `attack` the player's hits; for `split` where the body was last seen and each child's `AddActor` and `born` sound; and every slime `slime-spawn` saw spawn |
| `drowned_fixture.py` | `drowned` sweeps (run with `--client-capture`) to `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-drowned.json`: per item the player's feet, the summoned mob's ticks (`sink` and `hunt` items), every damage the player took, each thrown trident's first sample, for `convert` items the tick the mob turned and what it held, and the equipment of the 200 `equipment` drowned |
| `mob_fixture.py` | Two modes. `tracked`: the generic fixture of the tracked-mob sweeps (`bat`, `ghast`, `polar-bear`, `tadpole`, `vex`, `goat`, run with `--client-capture`; `--only` picks item kinds, the key without its last `-` part, and `--events-only` keeps those kinds without their per-tick rows), e.g. `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-polar_bear.json`: per item the player's feet whenever they moved, the setup and actions, every damage event, and per tracked actor its ticks (feet, yaw, pitch, velocity, ground contact, health), its actor flags at `AddActor` (taken from anywhere in the capture, as an item's `AddActor` can come before its first mark) and every flag that changed, its `ActorEvent`s and its sounds, each with its tick `events`: `spider` and `enderman` sweeps (run with `--client-capture`), as `LABEL=DIR` pairs (the label names the run's difficulty), to a structured mob fixture such as `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-spider.json`: per item the spec (mob, player, frozen, setup, timed actions), the mob's feet on every tick it moved, the player's feet when they changed, the damage the job recorded, and the mob's `TARGET`, flag-bit and actor-data changes, sounds, actor events and `RemoveActor`, the player's `MobEffect`s, block updates, new items and level events, each with its tick; also the mob's `MobEquipment` (the enderman's carried block), forced moves (teleports), generic level events (the teleport trail), other actors added and removed (arrows) and the player's timed `tp` turns; `--skip` leaves out items by name prefix |
| `native.py` | Readers for protocolgen's CC0 native data (block palette, mining classes, items, item tags) the jobs are built from |
| `scenarios.py` | Block scenario families for the `scenarios` job (stairs, connections, wall_above, gate_in_wall, support, surfaces, soils, junctions, halves; round 2: stairs_blocks, connections_blocks, wall_heights_blocks, multiface_support, rails, soils_more, coral_death) |
| `circuits.py` | Round 3: redstone circuit families for the `scenarios` job (`redstone_*`, `MEASURED`; the `circuits_pilot*` families are the pilots): a circuit built in a 22 x 6 cell, a timeline of inputs at known ticks and a read of every position every tick |
| `random_ticks.py` | Round 3: random tick families (`random_*`): 16 x 16 fields of crops, sugar cane, cacti, copper, leaves and farmland at a set `randomtickspeed`, read every 100 ticks |
| `coral.py` | Round 3: coral death families (`coral_water`, `coral_timing`; round 2's `coral_death` also runs on this layout): cells 16 blocks apart so the water a cell brings reaches no other, coral set, `/setblock`ed, clicked into place or losing its water, read every 10 ticks or every tick |
| `pistons.py` | Round 4: piston families for the `scenarios` job on the circuit layout (`pistons_*`): push lines, every block in front of a sticky piston, slime and honey, power, timing, chains and actors (the timeline's actor box) |
| `plates.py` | Round 4: pressure plate and tripwire families on the circuit layout (`plates_*`): every plate kind under armour stands, pigs held still, items and stacks, the weighted plates under 1-64 items, tripwires; the actors in the cell every tick |
| `tnt.py` | Round 4: TNT families on their own layout (`tnt.LAYOUT`, cells 16 apart, a 13 x 10 x 13 box refilled): priming and the primed actor's path, 64 blasts per material in a 9 x 9 x 9 cube (`tnt_blast_*`), and mobs held still at known spots (`tnt_hits`); round 2 (`tnt.ROUND2`): knockback on held mobs (`tnt_knock`), the scripted player at every difficulty (`tnt_player`, solo items), water (`tnt_water`), waterlogged slabs (`tnt_logged`), drops traced per tick (`tnt_drops`), `tntexplosiondropdecay` (`tnt_decay`), caged chains (`tnt_chain`), TNT lit by the player (`tnt_lit`), respawn anchors (`tnt_anchor`) and how much of a pig on a block, slab or ledge sees the blast (`tnt_raised`, `tnt_edge`); creepers, normal and charged, set off 1 to 6 blocks from a held pig (`creeper_hits`, a TNT as the control) and from the player (`creeper_player`) |
| `infested.py` | Infested blocks: `infested_break` (round 5, survival breaks), `infested_creative`, `infested_destroy` (`/setblock` and `/fill`) on the circuit layout, `infested_blast` (TNT and creepers) on the TNT layout |
| `tile_drops.py` | What `doTileDrops` off keeps from dropping: `tile_drops` (popped, washed away, landed on, destroyed, mined, a hurt silverfish waking infested blocks), `tile_drops_blast` (round a TNT), each with the rule on as the control |
| `light.py` | Block light read from what depends on it: `light_crops` (wheat in sealed tunnels behind air, glass, leaves, ice, slime, water, ...), `light_grass`, `light_open`, and the `light-spawn` job's fields of one block light level |
| `sight.py` | The `melee-sight` and `door-halves` jobs' items |
| `sight_fit.py` | The eye heights of a mob that explain which cases of a `melee-sight` sweep it hit in |
| `recipes.py` | The `recipes` job's items; recipes are named by their network id in the 1.26.51 `CraftingData` |
| `enchanting.py` | The `enchanting` job's items |
| `hazards.py` | The `enderman-more` and `drowned-ambient` jobs' items |
| `armor.py` | The `armor-causes` and `equip-sounds` jobs' items |
| `sweep_rows.py` | The row builder the per-tick jobs share |
| `explosions_table.py` | Round-2 TNT sweeps (with `--client-capture`, `bds-sweep-dump` built) to `crates/unastar-data/data/measured/explosions/<family>.json`: per cell the explosions with BDS's block list, damage events with attacker and damaging actor, knockbacks, targets' first motion, the player's `SetActorMotion`s; `DIR:fam1,fam2` takes only those families from a sweep |
| `gameplay_tables.py` | Sweeps that settle single questions to measured tables and fixtures: `infested` (`measured/infested/infested_release.json`), `powder` (`measured/liquids/liquids_powder_*.json`), `light` (`measured/light/`), `tile-drops` (`measured/block_updates/tile_drops.json`), `causes` (`measured/armor_causes.json`), `sight`, `doors`, `ambient` and `enderman` (`crates/unastar/src/entity/mob/testdata/bds-1.26.51-melee-sight.json`, `-door-halves.json`, `-drowned-ambient.json`, `-enderman-more.json`), `recipes` (`crates/unastar/src/crafting/testdata/bds-1.26.51-recipe-unlocks.json`), `enchanting` (`crates/unastar/src/server/game/inventory/stations/testdata/bds-enchanting-requests.json`), `equip` (`crates/unastar/src/command/exec/testdata/bds-equip-sounds.json`) |
| `liquids.py` | Liquids (`liquids_*`, `liquid_blocks_*`, `liquid_holders`): a liquid set and woken by a stone set on it (BDS leaves a liquid set by a command still), spread, falling, drops, sources, receding, mixing, chunk crossings and same-tick order read every tick; every block against water and lava, and which blocks keep water set into them. Layouts `liquids` (18 apart), `liquids_chunks` (chunk centres), `liquid_blocks` (6 apart, walled), `liquids_nether` (a ticking area in the nether, `dimension`/`setup`) and `liquids_world` (a natural world, `level_type`); `tick_marks` layouts turn the client capture on and mark every timeline tick (`bds-sweep:tick <wave> <tick>`) so the liquid layer and the per-tick packets can be cut per cell |
| `powder.py` | Concrete powder and water (`liquids_powder_place`, `_click`, `_land`, `_flow`, `_sealed`, `_sink`) on the liquid layout: which water hardens it, in which tick, and where powder falling through water stops |
| `placements.py` | The survival clicks of the `placements` job in case groups (`GROUPS`: round 1's `blocks`, then signs, door hinges, uses, coral, skulls, directions, mushrooms, bells, multi-face blocks, candles, crops, plants and stacks, block actors, follow-up; round 3's `leftovers`: flower pot plants, cave vine ages, cake slices, string): blocks set around the click, the stack in hand, the player's feet and look, `before` commands, the click, follow-up steps, the positions read back |
| `subchunk_fixture.py` | Sub-chunk records BDS saves: builds every palette shape in a flat world (and generates a seed-12345 world), reloads each and checks cells with `/testforblock`, then writes `crates/unastar/tests/fixtures/bds_1_26_51_subchunks.json` (steps `build`, `probe`, `natural`, `natural-probe`, `fixture`) |
| `subchunk_roundtrip.py` | Sub-chunk records between BDS and unastar: one BDS-saved world edited by the same plan from BDS's console (chunks then unloaded) and through unastar's provider (`cargo run -p unastar --example subchunk_roundtrip`), every record of the edited columns compared byte for byte; BDS reopens the world unastar edited and one unastar generated and checks cells with `/testforblock`; writes `crates/unastar/tests/fixtures/bds_1_26_51_subchunk_edits.json` (steps `source`, `plan`, `bds-edit`, `unastar-edit`, `compare`, `bds-verify`, `generate`, `generated-verify`, `fixture`) |
| `leveldb_read.py` | Read-only LevelDB reader (tables and logs, raw-deflate blocks) for BDS world copies, independent of unastar |
| `test_bds_sweep.py` | Tests for the BDS-free parts: `python -m unittest discover -s tools/bds-sweep -p "test_*.py"` |

## Setup (once)

```powershell
$py = 'C:/Users/jvigu/orca/bds-runtime/venv/Scripts/python.exe'
& $py -m pip install --no-deps -e tools/bds-sweep/endstone-sweep
cargo build -p bds-extractor -p bds-sweep
```

## Parallel slots

The shared runtime runs one BDS at a time. To run several captures or sweeps at
once, use slot runtimes: copies of the server folder, each on its own port. The
launcher only refuses a `bedrock_server` started from its own `server/` folder,
so slots never block each other. A slot directory holds `server/` (a copy of the
shared server without its worlds, logs or crash reports), `world-template/`,
`captures/`, `sweeps/` and `venv`, a directory junction to the shared venv, so
the editable `endstone-bds-sweep` install is shared.

| Slot | `BDS_RUNTIME` | `BDS_PORT` |
|---|---|---|
| 1 | `C:/Users/jvigu/orca/bds-slots/slot1` | 19150 |
| 2 | `C:/Users/jvigu/orca/bds-slots/slot2` | 19160 |
| 3 | `C:/Users/jvigu/orca/bds-slots/slot3` | 19170 |
| 4 | `C:/Users/jvigu/orca/bds-slots/slot4` | 19180 |

A slot of another version also needs `BDS_VERSION` (`1.26.71`; the default is 1.26.51). It names the capture folders
and chooses the transport: RakNet for 1.26.51, as in every recording of it, NetherNet from 1.26.70 on. `BDS_TRANSPORT`
overrides that for 1.26.51, which has both. `server/version.txt` has to agree (`26.71`; Endstone writes it, for plain BDS write it
yourself). Over NetherNet BDS opens UDP ports on the machine's own addresses
([measured](../../docs/research/nethernet-bds-1.26.71.md)): run it only while recording.
Sweeps need the Endstone of that version (0.11.18 for 1.26.71) in an environment of its own, named by `BDS_VENV`.

Set both variables before running `capture.py` or `sweep.py`; the harness passes
`127.0.0.1:<BDS_PORT>` to `bds-extractor` and `bds-sweep-client`. The IPv6 port
is `BDS_PORT + 1`. Keep slot ports off 19132, where unastar listens. Agents
sharing the machine claim a slot with `mkdir <slot>/agent.lock` (atomic), write
who and what into `agent.lock/owner.txt`, and remove the directory when the run
ends.

To create a slot, copy `bds-runtime/server` without `worlds/`, `logs/` and
`crash_reports/`, copy `world-template/`, create empty `server/worlds/`,
`captures/` and `sweeps/`, and link the venv:
`mklink /J <slot>\venv C:\Users\jvigu\orca\bds-runtime\venv`. Slots hold the
same BDS 1.26.51 build; the launcher checks `version.txt` either way.

Each `bds-extractor` debug process needs a few hundred MB: about 20 guests at
once ran this machine out of memory (2026-11-11), so keep `--guests` with
`--guest-gap` around 12 or fewer.

## Scripted client controls

The plugin sends these chat orders to `bds-sweep-client` (plain BDS scripts
send the same text with `tellraw <player> {"rawtext":[{"text":"bds-sweep:..."}]}`):

| Order | Behaviour |
|---|---|
| `bds-sweep:mine X Y Z FACE PREDICT` | Start/continue breaking; optional predicted break after `PREDICT` ticks |
| `bds-sweep:stop` | Abort the current mining action |
| `bds-sweep:pause TICKS` | Send no `PlayerAuthInput` for that many ticks (a frozen client), then carry on |
| `bds-sweep:burst INPUTS` | Send that many more `PlayerAuthInput`s right after the next one, at once (a client running faster than real time) |
| `bds-sweep:release` | Release the button: `StopDestroyBlock` with the default position, and no more mining |
| `bds-sweep:attack RUNTIME_ID` | Attack using the synchronized held stack |
| `bds-sweep:interact RUNTIME_ID` | Interact with the actor using the synchronized held stack (the first use after the plugin changed the hand is refused and makes BDS resend the slot) |
| `bds-sweep:drop hotbar SLOT COUNT` | Closed-screen Drop from hotbar index 0..8; count 1 is Q, a full stack is ctrl-Q |
| `bds-sweep:request ACTION ; ACTION ; \| ACTION ;` | Item stack requests spelled out, against whatever window is open: `take N FROM TO`, `place N FROM TO`, `swap A B`, `drop N FROM`, `destroy N FROM`, `consume N FROM`, `craft RECIPE TIMES`, `auto RECIPE TIMES`, `creative ID TIMES`, `optional RECIPE STRING`, `grind SLOT` (a grindstone's craft), `rename NAME` (an anvil's), `create N`, `beacon PRIMARY SECONDARY` (effect ids); `\|` starts another request in the same packet. A slot is `CONTAINER:SLOT` (`hotbar:0`, `inventory:9`, `level:3`, `trade1:4`, `cursor:0`, `created:50`, `dynamic#ID:0`; names in `crates/bds-sweep/src/requests.rs`), with `@N`, `@self` or `@prev` for a network id other than the last one the server gave it |
| `bds-sweep:open-inventory` | Open the own inventory window |
| `bds-sweep:old-swap A B` / `old-claim A B` | The inventory transaction clients sent before stack requests: swap two of the 36 main slots, or only claim that B got what A holds; the stacks are those the server last sent whole, so `resync` first |
| `bds-sweep:ride server DX DY DZ` / `step DX DY DZ` / `model GAIN KEEP HEADING` / `hold` | What the inputs of a client that sits in a vehicle report as its position: where the server last put it and this many thousandths off (the start: 0 0 0), a step further every input, a glide with this gain and share kept (thousandths) along HEADING while forward is held, or the last one again. BDS's own copy, its tolerance and its corrections are read from the answers |
| `bds-sweep:ride yaw YAW TURN` / `silent` / `names` | The vehicle's rotation and its turn an input (thousandths of a degree); leave the vehicle out of the inputs, or name it (`IsInClientPredictedVehicle`, the start) |
| `bds-sweep:dismount` | Get off (`Interact` StopRiding) |
| `bds-sweep:command /LINE ;` | A slash command of the player's own (`CommandRequest`) |
| `bds-sweep:permissions ACTOR LEVEL FLAGS` | `RequestPermissions` for the player with this actor id |
| `bds-sweep:drop inventory SLOT COUNT` | Open the inventory, wait for its server-allocated window ID, then Drop from native inventory index 0..35 |
| `bds-sweep:close-inventory` | Close the tracked native inventory window |
| `bds-sweep:walk DX DY DZ DYAW TICKS FLAGS [DPITCH]` | For the next `TICKS` inputs, move the reported position by (`DX`, `DY`, `DZ`) and turn yaw and head yaw by `DYAW` (pitch by `DPITCH`), all in thousandths of a block or degree per input; `FLAGS` bit 0 adds forward movement (`Up`, move vector (0, 1)), bit 1 `VerticalCollision`; the body moves by the steps unsimulated (no velocity), and the simulated movement resumes after the walk |
| `bds-sweep:press FLAG...` | Add these `PlayerAuthInput` input flags (lower-case names: `startsneaking`, `sneaking`, `startsprinting`, `startswimming`, `startcrawling`, ...) to the next input only |
| `bds-sweep:hold FLAG...` / `bds-sweep:release FLAG...` | Add the flags to every input from the next one on, until released (`sneaking sneakdown` while a sneak lasts) |
| `bds-sweep:use` | Use the held item in the air (`InventoryTransaction` item use `Use`, the next input flagged `StartUsingItem`); BDS rejects it for armour and resends the whole inventory, which refreshes stack net IDs |
| `bds-sweep:equip-head SLOT` / `bds-sweep:equip-feet SLOT` | Open the inventory and move one item from hotbar index SLOT to the head or feet armour slot (`ItemStackRequest` place) |
| `bds-sweep:craft RECIPE COUNT TO SLOT...` | Open the inventory, put one item of each hotbar index SLOT in the 2 x 2 grid (first, second, ... cell; `-` leaves one empty), craft the recipe with network id RECIPE once, take the COUNT it makes to hotbar index TO, and close the inventory (three requests of one `ItemStackRequest`: lay the grid, craft, take back what a refused craft left) |
| `bds-sweep:enchant-put ITEM LAPIS COUNT` | With an enchanting table open, put one item of hotbar index ITEM and COUNT of hotbar index LAPIS in it (0: none) |
| `bds-sweep:enchant POSITION LAPIS TO [MAX ELSE]` | Ask for offer POSITION (0-2) of the last `PlayerEnchantOptions`, consuming the item and LAPIS lapis (0: the request names none), the result to hotbar index TO; with MAX and ELSE, offer ELSE for ELSE + 1 lapis when POSITION costs more than MAX |
| `bds-sweep:enchant-take ITEM LAPIS` | Take what is left in the table back to hotbar indices ITEM and LAPIS, before closing it: BDS leaves it in the table otherwise |
| `bds-sweep:quit` | Close the connection and exit (BDS still keeps the player about 10 s, until its connection times out) |
| `bds-sweep:stop-sleeping` | `PlayerAction` StopSleeping: leave the bed, as the client's wake-up button does |
| `bds-sweep:resync` | Send an inventory-mismatch transaction; BDS answers with the whole inventory (how an item a plugin set reaches the client) |
| `bds-sweep:claim DX DY DZ` | Attacks claim a position this far (blocks) from the client's own, until the next `claim` |
| `bds-sweep:claim-slot N` / `claim-slot off` | Attacks name hotbar slot `N` and its item whatever is held |
| `bds-sweep:tick ID STEPS ;` | Lockstep only (see [Lockstep](#lockstep-pvp)): what every client sends now |
| `bds-sweep:move F S` | Hold the movement keys: forward `F` (W positive) and strafe `S` (A positive), each -1..1, until the next `move` (`move 0 0` lets go) |
| `bds-sweep:look YAW PITCH` | Turn to this yaw and pitch (degrees; pitch -90..90) |
| `bds-sweep:sprint on\|off` | Press or release the sprint key; a sprint starts while moving forward and lasts until forward movement stops or a sneak starts, as in vanilla |
| `bds-sweep:sneak on\|off` | Press or release the sneak key |
| `bds-sweep:jump [TICKS]` | Hold the jump key for TICKS ticks (default 1); held, the player jumps again on landing |
| `bds-sweep:glide` | Open the elytra: a jump press in the air (needs an elytra in the chest slot) |
| `bds-sweep:use X Y Z FACE CX CY CZ TARGET` | Click block face `FACE` of `X Y Z` with the selected hotbar stack (an `ItemUse` place transaction; click position `C*`/1000 inside the block; `TARGET` the clicked block's runtime id), as a survival player's right click |
| `bds-sweep:sign X Y Z FRONT HEX` | Edit the sign at `X Y Z`: the block-actor data the server last sent for it, with the `Text` of the front (`FRONT` 1) or back side replaced by the UTF-8 text `HEX` (`-` for empty), sent as `BlockActorData` the way a client submits an edit |
| `bds-sweep:attack-named NAME` | Attack the actor whose `AddActor` carried the name tag `NAME` (`/summon ... <nameTag>`); an actor's unique id (`Entity.id` in a script) or its type (`minecraft:boat`, the last one added) will do as well |
| `bds-sweep:jab` / `jab-input` | Item use `UseAsAttack` with the held item, on its own or packed into the next `PlayerAuthInput` (`PerformItemInteraction`) |
| `bds-sweep:swing` / `animate` / `missed-swing` | An arm swing that hits nothing: `Animate` plus the `MissedSwing` input flag, or one of the two |
| `bds-sweep:pick X Y Z DATA` | `BlockPickRequest` for the block there, with its block actor's data when `DATA` is 1 |
| `bds-sweep:use-on X Y Z FACE` | `use X Y Z FACE ...` clicking the face's centre, with the block's network id as the server last sent it; `use-at X Y Z FACE CX CY CZ` clicks that point of the block (thousandths) |
| `bds-sweep:release-item` / `consume` | Item release `Release` / `Use` |
| `bds-sweep:select SLOT` | `MobEquipment` selecting hotbar index 0..8 |
| `bds-sweep:flags A,B` / `held-flags A,B` | Input flags by any name and case (`Jumpdown`, `Startgliding`, ...) on the next input only, or on every input (replacing the held set) until `held-flags none` |
| `bds-sweep:action NAME X Y Z FACE` | One raw block action with the next input (`start`, `continue`, `crack`, `predict`, `abort`, `stop`, `creative-destroy`); several on one tick share the input |
| `bds-sweep:teleports follow\|late N\|ignore\|fake` | How the next server teleports are taken: followed as a vanilla client does, `N` inputs late, never (no `HandledTeleport` either), or acknowledged without moving |
| `bds-sweep:dimension-ack now\|loaded\|never\|INPUTS` | When a `ChangeDimension` is answered with `ChangeDimensionAck`: at once (the default), once the blocks around the player are there, never, or that many inputs later |
| `bds-sweep:dimension-done` / `screen-start` / `screen-done` | Answer now / only the start or the end of a loading screen |
| `bds-sweep:loading-screen on\|off` | Report the loading screen around the answer (on by default; never for a change without a screen id, for which BDS disconnects) |
| `bds-sweep:dimension-stay on\|off` | Keep the old position through dimension changes and teleports |
| `bds-sweep:credits-done` | Say the end credits are over (`ShowCredits`) |
| `bds-sweep:subchunks-in DIMENSION CX CY CZ COPIES ENTRIES` | `subchunks` naming another dimension than the player's |
| `bds-sweep:corrections follow\|ignore` | Rewind on `CorrectPlayerMovePrediction` (the default) or keep the client's own prediction and only count the correction |
| `bds-sweep:offset DX DY DZ` | Report the position this many thousandths of a block away from the simulated one (`offset 0 0 0` ends it, and a drift) |
| `bds-sweep:drift DX DY DZ` | Grow that offset by this many thousandths of a block every input |
| `bds-sweep:claim-speed VX VY VZ` | Report this `pos_delta` (thousandths of a block) in every input, whatever the body does; `claim-speed off` ends it |

`bds-sweep-client --script FILE` plays timed orders without the plugin: one `TICK ORDER` line per
step at that client input tick, an order above without its `bds-sweep:` prefix, a slash command
(sent as `CommandRequest`; the player must be an operator) or `exit`.

With `script.py --observer SCRIPT` a
second player, `BDSObserver`, plays its own script, recorded to `DIR/observer-capture`. It joins
first, and the player follows a few seconds after it spawned, because BDS refuses a second login
from one address right away ("ip recently connected").

`bds-sweep-dump DIR/packets.jsonl --input-tick [--name ActorEvent,LevelSoundEvent]` prints a
recording decoded, one packet per line with the client tick of the latest input first.

### Lockstep (`pvp`)

`bds-sweep-client --also NAME [--also NAME]` logs further clients in from the
same process (`--stagger` seconds apart, 7 by default; each records to
`CAPTURE_DIR/NAME/packets.jsonl`). Once the first client gets a
`bds-sweep:tick` line, no client sends on its own timer any more: every line
names, in order, what each client sends, each step written out before the
next starts (`crates/bds-sweep/src/lockstep.rs`):

| Step | Meaning |
|---|---|
| `iN` | client `N`'s next `PlayerAuthInput` (clients are numbered in login order: 0 is `--name`) |
| `aN>M` | client `N` attacks client `M` with its held item |
| `oN=ORDER` | a chat order to client `N`, `:` for spaces (`o0=sprint:on`, `o1=look:90:0`) |
| `[STEP,STEP,...]` | one client's steps in one game batch |

The `pvp` job sends a line at the end of every server tick (every client's
input in login order unless the item says otherwise), and every line also
turns each client 0.01 degrees further: BDS takes rotation from each input it
consumes, so the yaw sampled each tick says which line's input BDS consumed.
Timing alone cannot place a step in a tick: BDS handles client packets late
in the tick, so a line answered at once landed in the same tick for most lines
and the next for the rest, ticks under Endstone were 24 to 90 ms apart, and BDS
sometimes consumes two queued inputs of a player in one tick (see
`docs/solutions/tooling/lockstep-clients-measure-consumption-not-send-time.md`).
The plugin also records every packet the players send as BDS handles it,
selected server packets to them with their payload, and the damage and
knockback events, all on one sequence counter.

### Movement

The client simulates its own movement like a vanilla client and reports it in
every `PlayerAuthInput`, so BDS's server-authoritative movement accepts it. The
simulation is `unastar_rules::movement` (re-exported as `physics`), the same
code `unastar` judges its players with, so a run without corrections on BDS
checks the server's physics too. It covers gravity and drag, ground
friction and acceleration (sprint speed 0.13,
air speed 0.02/0.026), jumps (0.42, sprint-jump push 0.2, 10-tick delay),
sneaking (BDS applies the 0.3 itself, so the move vector is sent unscaled)
and its edge stop, collisions with step-up, slime and bed bounces, cobwebs and
powder snow, water (drag 0.8 or 0.9 sprinting, sink 0.005 unless sprinting,
swimming toward the look pitch, the climb-out lift) and elytra gliding. The
blocks come from the world BDS sends: the client asks for the sub-chunks of
the chunks around it (`SubChunkRequest`, BDS's request mode) and follows
`UpdateBlock`/`UpdateSubChunkBlocks`; block states, collision boxes and
friction come from `unastar-data`. Until the blocks around it have arrived the
player stays put.

Input flags follow the keys like a vanilla client's (`Up`, `Sprintdown`,
`Sprinting` with `StartSprinting`/`StopSprinting`, the sneak and jump flags
with their raw-key companions, `StartSwimming`, `StartGliding`, the collision
flags, `HandledTeleport`). The wire position is the feet plus 1.62001 in
every pose, `pos_delta` the velocity after the move. Server packets set the
state: a teleport (`MovePlayer`) leaves the player resting at its destination
through the next input, as BDS does, `SetActorMotion` sets the velocity,
`UpdateAttributes` the movement speed, `MobEffect` jump boost and slow
falling. A `CorrectPlayerMovePrediction` rewinds to BDS's state at its tick
and replays the inputs sent since; the client logs each one that disagrees
with its own prediction (`BDS corrected the movement`) and the total on exit.
With these rules, walking, strafing, sprinting, sneaking, jumps, falls,
swimming and gliding run without a correction (2026-11-11). Still corrected:
knockback landings (the client applies `SetActorMotion` when it arrives, a tick
after BDS's copy takes it) and the entry into powder snow; after a sprint-swim
stop the client keeps the sprint's water drag a tick too long (inside the
threshold, uncorrected); lava is not simulated.

Tooling for such runs:

- `player_script.py SCRIPT` runs a timed script on plain BDS (`launch`,
  `wait`, `cmd`, `order`, `mark`, `expect`, `quit` steps; see its docstring)
  with each client's capture, `bds.log` and `phases.json` in
  `<runtime>/captures/<label>-<UTC>/`.
- `cargo run -p bds-sweep --bin bds-sweep-dump -- CAPTURE/packets.jsonl
  --name PlayerAuthInput --from MS --to MS` prints decoded packets.
- `player_fixture.py SPEC.json OUT.json --captures DIR` writes a fixture from
  such captures (needs `bds-sweep-dump` built): each phase names a capture, the
  recording client, the subject and its client tick range; the packets kept are
  those between the first and last packet about the subject stamped in that
  range. `unastar`'s movement tests replay these
  (`crates/unastar/src/entity/player_life/testdata/bds-1.26.51-movement.json`).
- A second client standing near the first receives BDS's own simulation of it
  (`MovePlayer` every tick); while the first client disagrees, BDS moves its
  copy towards the client's position by up to 0.005 blocks a tick, so
  calibrate against runs without corrections.
- `bds-sweep-client --scenarios CORPUS --scenario-log FILE` plays the movement corpus when it
  gets the `scenarios` order, reporting a position 3 blocks off so BDS's copy moves by its own
  simulation (`tools/movement-diff/README.md`, run by `tools/movement-diff/bds_run.py`).
- `authority_fixture.py SPEC.json OUT.json --captures DIR` writes the
  movement-authority fixture from runs where the subject misreports on purpose
  (`offset`, `drift`, `walk`, `teleports`, `corrections ignore`) and a viewer
  watches BDS's copy; it also checks that every correction in the runs has the
  fields BDS always sends. `unastar`'s authority tests replay it
  (`crates/unastar/src/entity/player_life/tests/authority.rs`).

`order_probe` (`crates/bds-sweep/src/bin/order_probe.rs`) is a second scripted client:
three players (`RaceA`, `RaceB`, `RaceC`) in one process, so a script line decides which
player sends what, in which order within a 50 ms tick, and which packets share a game
batch. It ticks from a thread clock (a tokio interval ticks every ~62 ms on Windows; see
`docs/solutions/tooling/time-scripted-clients-with-a-thread-clock-on-windows.md`). Script
actions and the output format are in its module docs.

Drop references come only from server `InventoryContent`/`InventorySlot`
updates; missing/empty/idless slots and invalid counts fail rather than invent
a stack net ID. `/enchant` updates a slot through a legacy transaction the
client does not track, so send `use` (or another full resync) before an
`equip-head` of an enchanted item. `--uuid UUID` logs in with a fixed identity,
so a player that leaves and rejoins gets its saved data back. Requests use negative odd IDs. `--capture-dir DIR` records
both directions, including unhandled actor packets, to `DIR/packets.jsonl`;
records are flushed individually and the recorder closes on normal/error exit.
Windows debug startup uses the same enlarged codec stack as `bds-extractor`.
The entity probe's `player-drop` mode drives the bounded two-client experiment;
see `crates/unastar/README.md` for its setup and retained native evidence.


## Jobs

| Kind | What one item measures | Arena / method |
|---|---|---|
| `drops` | `samples` x `/loot spawn … mine … mainhand` per (block state, tool) | block at (3,-60,0) set without physics; tools: hand, every tier of each correct digger, one wrong digger, shears, silk touch and fortune I-III on the diamond correct tool |
| `mining` | break ticks per (block state, tool, effect/environment), 3 trials (`--trials` for the held and effect sets), and the held stack's durability damage after every break | player (survival) at (0.5,-60,0.5) facing the west face of (1,-59,0); client sends Start/ContinueDestroyBlock, BDS breaks the block itself; ticks from the LEFT_CLICK_BLOCK event to the BlockBreakEvent (±1 tick). `--variants tools` (default): the tool slice; `held`: `--items` held on `--blocks` (default every non-tool item the parity catalog gives a `digger` facet, on dirt, netherrack and oak leaves, plus every tool on dirt and netherrack for its wear); `effects`: Haste I-III by hand on stone, Mining Fatigue I-II by hand on dirt |
| `armor-slots` | `/replaceitem` accept per slot (head, chest, legs, feet, offhand) | read back with Endstone `PlayerInventory` |
| `armor-values` | health lost per `/damage <player> D entity_attack` wearing one item | max health 2000, hits repeated for sub-point precision; needs the full `armor-slots` result for slot assignment |
| `armor-wear` | durability one `/damage <player> D entity_attack` hit costs a worn piece, per D (1, 3, 4, 5, 7, 8, 12, 16, 40) | one breakable piece in its `armor_slots.json` slot, read back through Endstone before and after every hit |
| `armor-causes` | health `/damage <player> 40 <cause>` costs for every cause the command knows (`--items FROM:TO` for a part of their sorted list, or names, with a helmet alone and the set without it too), bare, in diamond armour and with Protection, Fire, Blast, Projectile Protection and Feather Falling IV on it | unbreakable pieces, max health 2000, two hits 12 ticks apart per set, the slots emptied before each: the plugin does not replace an enchanted piece by a plain one of its kind (`swap` among the names shows it); `gameplay_tables.py causes` |
| `attack` | melee damage per held item, warm-up + 3 trials, and the held stack's durability damage after every trial | a fresh pig at (2,-60,0.5); the client sends an InventoryTransaction attack; Endstone `ActorDamageEvent` value. `--gamemode survival` lets hits wear the item; `--items spears` adds every spear tier, `--gap` ticks apart |
| `fuel` | furnace burn ticks per item | pool of 32 furnaces, 1 cobblestone input + the item as fuel |
| `knockback` | one mob's motion, tick by tick, around the sweep player's hits (or under its AI) | a fresh cow or zombie, frozen with Slowness 255 or left to its AI; before each hit the player is put 2 blocks west (or south-west) of it, facing east (or west); Endstone samples position, rotation, velocity (the last tick's position change) and ground contact every tick, and records each `ActorKnockbackEvent` (its `knockback` is the velocity change applied). `--items slice` (hits), `air` (tempted cows jumping a step, mobs hit while falling, a panicking cow), `far` (cows falling at 4-48 blocks, for the send rate by distance), `cadence` and `cadence2` (two viewers per actor, see below) |
| `knockback-reload` | whether a zombie's knockback response survives a save and load | `--items spawn --keep-world`: three named, frozen zombies 200 blocks from the world spawn, each hit once and left in the world; then `--items reload --world-from <spawn run>/world`: the loaded zombies (found by name) hit again; the server starts at easy, as peaceful would remove them |
| `range` | which actors BDS sends a viewer, by where it stands (needs `--observer`) | still markers (cows, armor stand, item, arrow, minecart, xp orb, and the sweep player) around chunk (0, 0); the observer walks away and back along +x, the diagonal and -x in one-block steps of ten ticks, then jumps between 40 and 112 blocks; a `bds-sweep:mark` chat line every tick puts each observer packet on a tick. Run once per `--view-distance` / `--tick-distance` |
| `bonus` | the random spawn bonuses BDS saves for each kind (`--keep-world`, `--difficulty easy\|hard`) | 870 mobs of 13 kinds (no villagers, golems, wolves or illagers, which fight the others) frozen on a grid around the sweep player and left in the world; read their records from the kept world |
| `walk` | how BDS relays a player's movement to another player (needs `--observer`) | the sweep player driven by `bds-sweep:walk` (standing, turning, walking, stepping up, tilting) with the observer 8 blocks south and a cow spawned at yaw 33.3 for its `AddActor` rotation |
| `effects` | what effects do to a mob or to the sweep player, tick by tick (`--items mobs\|players\|all`) | a cow or zombie in a barrier cell three blocks east, or the survival player; `/effect` and `/damage` at fixed ticks (poison, regeneration, wither, instant effects, resistance, fire resistance, health boost, absorption, speed, slowness, invisibility, hidden particles, several at once, stacking, clearing, expiry; levitation and slow falling on a frozen cow; hunger and saturation on the player); every tick a `bds-sweep:mark` chat line puts the capture on the samples |
| `ranged` | how the skeleton family shoots (once per `--difficulty`); `--items geometry`, `aim`, `spread`, `damage`, `damage-long`, `weapon`, `filters`, `avoid`, `avoid-many` and `pickup` add the start point, the aim, the spread, the arrow damage, the ranged weapons, the `is_underground` / `in_block` filters and the trap sensor, avoidance and arrow pickup | a frozen skeleton (8 and 15 blocks), stray, bogged and parched shooting at the survival sweep player, kept alive by Resistance V and Regeneration, 300 ticks each; the other sets pin the player in a barrier pen, raise or move the shooter, replace its hand, put a stray under roofs, a skeleton in powder snow or next to a frozen wolf, or drop a dispensed arrow beside the player |
| `melee-effects` | the effect a husk's hit applies, per `--difficulty` | a husk walks up to the survival player and hits it for 200 ticks; Health Boost X, a full heal and Regeneration V keep the player alive without Resistance (which would change the hits); `--client-capture` holds each hit's hunger `MobEffect` |
| `mooshroom` | the mooshroom's interactions | the survival player holding a bowl, an allium (brown mooshroom) or shears interacts with a frozen mooshroom (`bds-sweep:interact`, twice); `--items geometry` moves the particle: the player on a block diagonally above, a baby mooshroom, and a bowl after the allium (suspicious stew). One mooshroom in 20 spawns a baby, which has no interactions, so those items grow theirs up first |
| `silverfish` | the silverfish's goals: `--items merge` (a 3 × 3 pit), `pit` (a 1 × 1 stone pit, 20 times), `blocks` (1 × 1 pits of 14 kinds of block, 3 times each), `griefing` (mobGriefing off), `ab` (stone and cobblestone pits interleaved, 20 each), `wake` and `wake-nogrief` (infested stone around a frozen silverfish hurt on tick 40) | a silverfish with no target in a pit dug into the block, or frozen among infested stone with the protected survival player 4 blocks west |
| `creeper` | the creeper's fuse (`--items slice`, or item names: `approach`, `cancel`, `sight`, `flint`, `charged`, `no-griefing`, `flint-alone`, `gap`, `gap-far`) | the survival player under Resistance V in a barrier pen, a frozen or walking creeper 2-6 blocks east; the floor the blast broke is rebuilt after every item |
| `slime` | the slime and the magma cube, summoned at a size (`summon … spawn_<size>`), every one of them sampled every tick (`track`): `--items hop` (calm, 600 ticks, three times per size), `attack` (the survival player, Health Boost X, a barrier wall behind it), `split` (killed by `/damage` or `/kill`, 80 ticks), `float` (a slime in water, a magma cube in lava) or `all` | a barrier wall at x = -1 behind the player for `attack`; the job removes the tracked mobs without killing them, so nothing splits into the next item |
| `slime-spawn` | natural slime spawning (`spawn_watch`: every new slime recorded and removed, other monsters removed) | the still creative player at the origin of the superflat world (floor y -61), normal, midnight, mob spawning on; two items of `--samples` × 100 ticks |
| `drowned` | the drowned in a glass pool (`POOL`, water x 3..19, y -60..-54), every drowned, zombie, husk and thrown trident sampled every tick: `--items sink` (no target), `hunt` (the survival player on the pool floor, on a pillar at the surface, on land), `trident` (a ranged drowned, no Resistance), `day` (noon, the player in the water or on land), `equipment` (200 drowned with their natural spawn event), `convert` (a zombie, a baby zombie and a husk under water for 1,100 ticks) or `all` | mobs summoned with a spawn event (`summon … minecraft:as_adult`); the player kept alive by Health Boost X, Regeneration V and Water Breathing |
| `witch` | the witch: `--items throw` (the player 3, 6, 9 and 10 blocks away), `drink` (under water, in fire, hurt, target moved away), `resist` (`/damage` of several causes) or `all` | a frozen witch, the survival player in a barrier pen open towards it, no Resistance; findings in `docs/research/witch-bds-1.26.51.md` |
| `bat` | the bat: `--items room` (a closed glass room, 1,200 ticks, four times), `open` (open sky, 600 ticks, twice), `cave` (a dark stone room three blocks tall, 2,400 ticks, three times), `wake` (the cave, the creative or survival player teleported into it on tick 1,500), `low` (a stone room one block tall, the bat hurt by 1 on ticks 20, 120, 220 and 320, eight times), `near` (resting in a narrower one-block room, the player outside its wall 3.85 to 6 blocks away), `unroof` (the block over the resting bat removed on tick 40), `canopy` (resting under a stone roof two blocks over the floor, the player teleported 3.75 to 4.1 blocks away in clear sight) or `all` | the bat summoned (its definition has no events) and sampled every tick, the creative player outside unless an item moves it |
| `ghast` | a ghast high over the floor (`--items open`, 600 ticks, twice): how a second float-navigating flyer drags | the creative player far away |
| `vex` | the vex: `--items idle` (in the glass room, 400 ticks, twice), `charge` (the survival player 8 blocks away, Health Boost X and Regeneration V, six times), `look` (a frozen cow beside it, the player far, twice), `decay` (summoned with `minecraft:add_damage_timer`, the player teleported over the vex every 40 ticks to keep it in view, 2,800 ticks, twice) or `all` | the vex summoned and sampled every tick |
| `goat` | adult goats (`ageable_grow_up`, then `/event … born_screamer` or `born_default` on tick 0): `--items ram` (a screamer 8 blocks from the survival player, three times), `ram-default` (twice), `horn` (a screamer behind a one-block wall of stone, packed ice, an oak log or glass, items tracked), `jump` (a stone well three blocks deep), `fall` (summoned 8 to 24 blocks up) or `all` | the goats sampled every tick |
| `melee-sight` | what a mob hits through (`--items MOB[:CASE...]`, `zombie`, `spider`, `silverfish` and `wither_skeleton` by default): panes, bars, fences, doors, open trapdoors, full blocks and slabs at foot height, head height or both, and the ceiling over a crawling or swimming player; `feet`, `far`, `crawl_from` and `swim_from` run by name only | a frozen mob and the survival player less than 0.8 blocks apart, both put back; the blocks stand between them for three spells of 41 ticks, so every trial has its own control; `gameplay_tables.py sight` |
| `door-halves` | whether a body passes a door of which one half is stored open | a door placed by `/setblock` (both halves alike) and clicked by the player (the lower half only), `testforblock` on both halves; a zombie chasing the player through it, and the player walking at it; `gameplay_tables.py doors` |
| `recipes` | recipe unlocking and `doLimitedCrafting` (`--items craft`, `tick`, `off`, `again`, `water`) | the survival or creative player crafts by network id in the 2 x 2 grid; commands of one action share a server tick; `UnlockedRecipes` and `ItemStackResponse` in the client's capture |
| `enchanting` | what an enchanting table answers (`--items creative-bare`, `creative-lapis`, `creative-levels`, `survival`, `cheap`): creative without lapis or levels, requests that pay lapis and requests that name none, and third offers that cost less than 3 levels at 2, 3 and 4 levels | the client opens the table, fills it, picks an offer by position and closes it; the level and inventory at the end are read on the server |
| `light-spawn` | every monster that spawns on a floor of one block light level (`--items roof`, `open`; `--samples` x 10 ticks each) | a layer of light blocks three over the floor of every loaded chunk, at midnight, with and without a stone roof; `spawn_watch` |
| `enderman-more` | rain under roofs of several blocks and in natural biomes (`cover`, `climate` with `--level-type DEFAULT --climates JSON`), whether snow settles and water freezes there (`weather`), random teleports in the dark, in daylight, under a roof and under block light (`rate`; `lit`: the first try, with teleports for other reasons in it), eight projectiles from a dispenser (`shot`), and how many places it tries to dodge to (`tries`: a sea with a few dry posts) | a frozen enderman put back every few ticks |
| `drowned-ambient` | which ambient sound a drowned makes dry, with its feet in water and under water | twelve frozen drowned in glass pens, 1,200 ticks; the sounds in the client's capture |
| `equip-sounds` | the sound and its place when `/replaceitem` puts every armour material on the player, a cow and a zombie; `/gamemode` to the mode the player is in already | one slot every 5 ticks; the client's capture; `gameplay_tables.py equip` |
| `polar-bear` | the polar bear: `--items stroll`, `attack` (the survival player hits it with `/damage` from 3 blocks), `stomp` (an angered adult frozen 1.4 to 5 blocks from the player held by barrier walls), `baby` (a baby's anger reaching an adult), `swim`, `swim-push` (hit across the glass pool) or `all` | adults summoned with `minecraft:ageable_grow_up`, babies with `minecraft:entity_born`; the player kept alive by Health Boost X and Regeneration V |
| `tadpole` | the tadpole in the glass pool: `--items swim` (600 ticks, four times), `grow` (summoned with `ageable_grow_up`, the tadpole and its frog sampled, 60 ticks, three times) or `all` | the creative player outside |
| `spider` | the spider and the cave spider (`--items` takes name prefixes: `approach`, `wall`, `climb`, `day`, `dusk`, `cave`, `leap`) | the survival player on Health Boost X and Regeneration V; a spider walking in, climbing a 3 × 3 block 3 tall or a 5-tall wall, hurt at noon, frozen while the clock runs from 11000 to 14000, a cave spider per `--difficulty`, and a frozen spider 1.5 to 5.5 blocks away hurt every 50 ticks and put back (when it leaps) |
| `enderman` | the enderman (`--items` prefixes: round one `gaze`, `hurt`, `arrow`, `water`, `rain`, `random`, `light`, `take`; round two `spawn`, `hurtflat`, `hurthigh`, `idle`, `look`, `anger`, `step`, `dodge`, `carry`; round three `hurtnear`, `pool`, `dodgemore`, `dodgesealed`, `chase`) | a frozen enderman (Slowness 255: it still teleports) and the sweep player. Round one: looked at from 4 to 66 blocks, hurt by `/damage`, shot by a dispenser, water, rain, quiet midnight and noon, a ring of one block at its feet. Round two keeps it from leaving before it is measured (put back on tick 5, or sealed): spawn-tick teleports on the superflat and on a stone platform 16 up, hurts every 20 ticks, 2000 quiet ticks on the platform at midnight, noon and under a roof, the stare cone (yaw, height, distance), how long a look must last, a pumpkin, creative, stone and glass walls, anger (turned away, turned creative, hit), walking over a block or a slab, a dispenser's arrows, and a sealed 5 × 5 room inside stone that fills its whole teleport cube with a ring of one block at its feet (which blocks it takes, from the floor or covered, and where it puts one back). Round three: the hurts with the player near (an enderman more than 32 blocks from every player may despawn), landings next to water, more arrows and arrows in the sealed room, and an angry enderman whose target stands 24 blocks away |
| `entity-loot` | `/loot spawn … kill <mob>` outcomes, like `drops` for blocks (`--items <mob>,...`, `--samples`) | a frozen, resistant mob; the sweep player runs the command |
| `pvp` | player-versus-player hits between three lockstep clients (`--items numbers,reach,hurt` or `all`, `extra`, or item keys; `--repeats N`; `--entity-interactions-strict` runs BDS with that property) | survival, normal difficulty unless an item says otherwise, `keepinventory`, no natural regeneration; per item: game modes, held items and hotbars, armour, effects, positions, a heal and optional `/damage`, then 40 to 50 lockstep ticks with every player sampled each tick; see `pvp_items.py` |
| `scenarios` | block states BDS stores after a scripted sequence of block sets (with or without the block update a placement triggers), waits and reads | items from `scenarios.py` families run in waves of up to 64 cells (6 blocks apart, east of the player); one wait covers a wave; touched cells are cleared without updates and the superflat layers restored after each wave |
| `scenarios` (round 3) | step kinds `build` (several sets in order), `cmd` (a console command; `{x} {y} {z}`, `{cx} {cz}` and `{player}` are filled in), `timeline` (events at given ticks, every listed position read once per tick; the trace keeps the first read and each change); round 4: an optional actor box records the actors in the cell every tick (`actor_traces`) with events `set`, `setblock`, `cmd`, `drop` (an item actor) and `use` (a click by the scripted player, standing where a `cmd` tp put it; such an item runs alone) | layouts per family (`scenarios.LAYOUTS`): the 8 x 8 cells above, `circuits` (22 x 6 cells, tick distance 8, a whole-cell refill after each wave, and a witness: a redstone block and dust west of the cells whose lighting tick gives each wave's redstone parity) and `fields` (16 x 16 fields, 20 apart); a `cmd` step is part of the wave signature, so waves with different game rules run apart |
| `scenarios` (round 6) | an item with `solo: true` runs alone (it moves the scripted player into its cell) and the player is teleported back after its timeline; the actor box also records, per cell, every damage event (exact damage, cause, attacker and damaging actor), knockback and explosion (`ActorExplodeEvent` / `BlockExplodeEvent` with BDS's block list) inside it (`damage_events`, `knockbacks`, `explosions`), and item actors' stack sizes | as round 3 |
| `placements` | what BDS stores and sends when the survival player clicks a block face with a stack (blocks read back, the held stack, every packet both ways), and what a second scripted player watching sees | per item: the arena box around (4,-60,4) is cleared, its blocks set with block updates, the stack put in hotbar slot 0 with `/replaceitem` (the inventory API does not reach the client), the player teleported with its look; chat markers `bds-sweep:mark <key>` / `bds-sweep:mark end` cut the client capture (`--capture-dir`, on automatically) per item |
| `item-blocks` | the block state BDS describes a stack of each item with | `/replaceitem` of every registry item into hotbar slot 0, one per two ticks behind a chat marker; slot 0 of the next main-inventory `InventoryContent` in the client capture |

```powershell
& $py tools/bds-sweep/sweep.py drops --blocks all --samples 400   # first palette state of every block
& $py tools/bds-sweep/sweep.py drops --blocks minecraft:wheat --states all
& $py tools/bds-sweep/sweep.py mining --blocks slice
& $py tools/bds-sweep/sweep.py mining --variants held --trials 1      # non-tool items and tool wear
& $py tools/bds-sweep/sweep.py mining --variants effects --mine-ticks 1200
& $py tools/bds-sweep/sweep.py attack --items spears --gap 20 --gamemode survival --client-capture
& $py tools/bds-sweep/sweep.py mining --variants capture --client-capture   # breaking packet flow
python tools/bds-sweep/script.py tools/bds-sweep/scripts/breaking.txt --out <dir>   # plain BDS, no plugin
python tools/bds-sweep/script.py tools/bds-sweep/scripts/breaking-2.txt --observer tools/bds-sweep/scripts/breaking-observer.txt --out <dir>
python tools/bds-sweep/breaking_fixture.py <dir>/client-capture/packets.jsonl <fixture> --windows 80-110,120-130,130-150,150-190,200-220,230-280,290-300,310-330,350-370,380-391,400-420,430-450,460-480 --observer <dir>/observer-capture/packets.jsonl
python tools/bds-sweep/script.py tools/bds-sweep/scripts/spears.txt --out <dir>
python tools/bds-sweep/combat_fixture.py <dir>/client-capture/packets.jsonl <fixture> --windows 40-160,170-275,280-520,528-588,588-628,628-670
& $py tools/bds-sweep/sweep.py armor-slots --items all
& $py tools/bds-sweep/sweep.py armor-wear
& $py tools/bds-sweep/sweep.py fuel --items all
& $py tools/bds-sweep/sweep.py scenarios --family stairs,connections,wall_above,gate_in_wall,support
& $py tools/bds-sweep/sweep.py placements      # ~24 min for 719 clicks with the watcher
& $py tools/bds-sweep/sweep.py placements --cases signs,uses   # case groups of placements.py
& $py tools/bds-sweep/sweep.py item-blocks     # ~4 min for 2076 items
& $py tools/bds-sweep/summarize.py drops <dir> [<repeat dir> ...]
& $py tools/bds-sweep/summarize.py mining <slice dir> <held dir> <effects dir>   # merged, first wins
& $py tools/bds-sweep/summarize.py scenarios <dir>
& $py tools/bds-sweep/sweep.py scenarios --family redstone_dust,redstone_repeaters   # circuits.MEASURED, ~1-2 min per 500 circuits
& $py tools/bds-sweep/sweep.py scenarios --family random_crops,random_copper          # random_ticks.FAMILIES, ~3 min per wave
& $py tools/bds-sweep/summarize.py circuits <dir> [<dir> ...]   # -> data/measured/redstone/ and redstone/blocks.json
& $py tools/bds-sweep/summarize.py random-ticks <dir>           # -> data/measured/random_ticks/
& $py tools/bds-sweep/sweep.py scenarios --family pistons_push,pistons_slime,pistons_power,pistons_timing,pistons_chains,pistons_entities   # ~1 min
& $py tools/bds-sweep/sweep.py scenarios --family pistons_blocks   # 1448 blocks, ~3 min
& $py tools/bds-sweep/sweep.py scenarios --family tnt_prime,tnt_actors,tnt_hits   # ~2 min
& $py tools/bds-sweep/sweep.py scenarios --family tnt_blast_dirt,tnt_blast_oak_planks,tnt_blast_cobblestone,tnt_blast_glass   # ~2 min
& $py tools/bds-sweep/sweep.py scenarios --family tnt_water,tnt_logged,tnt_drops,tnt_chain,tnt_decay,tnt_raised,tnt_edge --out <a>   # ~2 min
& $py tools/bds-sweep/sweep.py scenarios --family tnt_knock,tnt_player,tnt_lit,tnt_anchor --client-capture --out <b>   # ~5 min
python tools/bds-sweep/explosions_table.py <a> <b>   # -> data/measured/explosions/tnt_*.json
& $py tools/bds-sweep/summarize.py round4 <dir> [<dir> ...]     # -> data/measured/pistons/, explosions/ and pistons/blocks.json
& $py tools/bds-sweep/sweep.py scenarios --family liquids_pilot  # liquids.FAMILIES; one layout per run
& $py tools/bds-sweep/summarize.py liquids <dir> [<dir> ...]     # -> data/measured/liquids/
& $py tools/bds-sweep/summarize.py placements <dir>   # -> crates/unastar/src/server/game/testdata/bds-placements.json
& $py tools/bds-sweep/summarize.py item-blocks <dir>  # -> data/measured/item_blocks.json
& $py tools/bds-sweep/sweep.py knockback --items slice --client-capture   # also air, far, resist
python tools/bds-sweep/knockback_fixture.py <fixture.json> <sweep dir> [<sweep dir> ...]
& $py tools/bds-sweep/sweep.py knockback --items cadence --observer --client-capture --view-distance 10 --tick-distance 10
python tools/bds-sweep/replication_fixture.py <fixture.json> <cadence dir> <cadence2 dir>
& $py tools/bds-sweep/sweep.py knockback-reload --items spawn --client-capture --keep-world --out <spawn dir>
& $py tools/bds-sweep/sweep.py knockback-reload --items reload --client-capture --world-from <spawn dir>/world
& $py tools/bds-sweep/sweep.py knockback --items cadence3 --observer --client-capture --view-distance 10 --tick-distance 10
& $py tools/bds-sweep/sweep.py range --observer --client-capture --view-distance 10 --tick-distance 10   # also 6/4, 16/12
python tools/bds-sweep/range_fixture.py <fixture.json> 10,10:<dir> 6,4:<dir> 16,12:<dir>
& $py tools/bds-sweep/sweep.py walk --observer --client-capture --client <a client built from this checkout>
python tools/bds-sweep/player_relay_fixture.py <fixture.json> <walk dir>
& $py tools/bds-sweep/sweep.py bonus --difficulty easy --keep-world --client-capture   # and hard
& $py tools/bds-sweep/sweep.py pvp --items all --repeats 3 --client-capture   # about 35 min
& $py tools/bds-sweep/sweep.py pvp --items reach --repeats 2 --entity-interactions-strict --client-capture
& $py tools/bds-sweep/sweep.py pvp --items extra --repeats 3 --client-capture
python tools/bds-sweep/pvp_fixture.py <fixture.json> <all dir> <strict dir> <extra dir>
cargo run -p unastar --example bds_actor_records -- <bonus dir>/world/db <bonus dir>/actor_records.jsonl
python tools/bds-sweep/spawn_bonus_fixture.py <fixture.json> <easy dir> <hard dir>
& $py tools/bds-sweep/sweep.py effects --client-capture   # --items mobs | players
python tools/bds-sweep/effects_fixture.py <fixture.json> <effects dir> [<effects dir> ...]
& $py tools/bds-sweep/sweep.py ranged --difficulty easy --client-capture   # and normal, hard
& $py tools/bds-sweep/sweep.py ranged --items aim --difficulty hard --client-capture   # geometry, spread, damage, ...
python tools/bds-sweep/ranged_fixture.py <fixture.json> <ranged dir> [<ranged dir> ...]
& $py tools/bds-sweep/sweep.py mooshroom --client-capture   # and --items geometry
& $py tools/bds-sweep/sweep.py melee-effects --difficulty hard --client-capture
python tools/bds-sweep/mooshroom_fixture.py <fixture.json> <basic dir> <geometry dir>
& $py tools/bds-sweep/sweep.py silverfish --items pit --client-capture   # also merge, blocks, griefing, wake, wake-nogrief
python tools/bds-sweep/silverfish_fixture.py <fixture.json> <silverfish dir> [<silverfish dir> ...]
& $py tools/bds-sweep/sweep.py creeper --client-capture   # or --items flint,charged
python tools/bds-sweep/creeper_fixture.py <fixture.json> <creeper dir> [<creeper dir> ...]
& $py tools/bds-sweep/sweep.py slime --items hop --client-capture   # also attack, split, float
& $py tools/bds-sweep/sweep.py slime-spawn --samples 120 --client-capture
python tools/bds-sweep/slime_fixture.py <fixture.json> <hop dir> <float dir> <attack dir> <split dir> <spawn dir>
& $py tools/bds-sweep/sweep.py drowned --items all --difficulty normal --client-capture
python tools/bds-sweep/drowned_fixture.py <fixture.json> <drowned dir>
& $py tools/bds-sweep/sweep.py witch --items all --difficulty normal --client-capture
& $py tools/bds-sweep/sweep.py polar-bear --items all --difficulty normal --client-capture   # and bat, tadpole
python tools/bds-sweep/mob_fixture.py tracked --only attack,baby,swim-push,stomp <fixture.json> <polar-bear dir> [<dir> ...]
python tools/bds-sweep/mob_fixture.py tracked --only open,low,unroof,canopy-survival,canopy-creative <bat fixture.json> <bat dirs>
& $py tools/bds-sweep/sweep.py vex --items all --difficulty normal --client-capture   # and goat
python tools/bds-sweep/mob_fixture.py tracked --only idle,charge,look --events-only decay <vex fixture.json> <vex dir>
& $py tools/bds-sweep/sweep.py spider --client-capture   # --items leap; --items cave --difficulty easy|hard
& $py tools/bds-sweep/sweep.py enderman --client-capture --items gaze,hurt-,arrow,water,rain,random,light,take   # round one
& $py tools/bds-sweep/sweep.py enderman --client-capture --items spawn,hurtflat,hurthigh,idle,look,step,dodge,carry
& $py tools/bds-sweep/sweep.py enderman --client-capture --items hurtnear,pool,chase,anger,dodgemore,dodgesealed
python tools/bds-sweep/mob_fixture.py events <fixture.json> normal=<spider dir> easy=<cave easy dir> ...
python tools/bds-sweep/mob_fixture.py events <fixture.json> --skip hurtflat,hurthigh,hurtnearhigh normal=<round one> normal=<round two> normal=<round three>
& $py tools/bds-sweep/sweep.py entity-loot --items wither_skeleton --samples 800
cargo run -p bds-extractor -- --decode <dir>/client-capture/packets.jsonl --only MobEffectPacket --output <out.jsonl>
```

The `placements` job runs a second scripted player, `BDSWatch`, unless
`--no-watcher` is given: it joins once the sweep player has spawned (BDS
refuses a second login from the same address right after the first, "ip
recently connected", so it retries), stands outside the arena (or at a
case's `watcher` spot) and records its own capture
(`<out>/watcher-capture`), cut by the same chat markers. A case may follow
its click with `after` steps (`wait`, `hand` to swap a player's stack with
`/replaceitem`, another `use`, a `sign` edit by either player) and a
`read_later`; the plugin records the tick of each step (`timeline`) so the
replay test can route each captured packet at the same tick.
`summarize.py placements` writes one fixture per case group
(`crates/unastar/src/server/game/testdata/bds-placements[-<group>].json`).

`--items cadence` and `cadence2` measure how often each viewer gets a moving
actor's position: run them with `--observer --client-capture --view-distance 10
--tick-distance 10`. `--observer` starts a second `bds-sweep-client`
(`BDSOther`, recorded to `<out>/observer/packets.jsonl`) a few seconds after the
sweep player has spawned, since BDS refuses a second loopback login right
after the first ("ip recently connected"); the job waits for it and an item's
`observer` (x, y, z, yaw) places it. Items may run timed commands
(`actions: [{t, commands}]`). BDS sends an actor only to viewers about four
chunks around it whatever the view distance, and a cow more than 128 blocks
from every player despawns at once, so keep trials inside both.
`--keep-world` copies the world to `<out>/world` after BDS stops (read actor
records from its LevelDB); `--world-from DIR` starts the next run from such a
copy.

`--items cadence3` adds vehicles (a minecart and a boat resting on a pillar that
is removed in two steps) and projectiles a dispenser shoots (`spawn_commands`:
the job follows the first new actor of the item's type those commands make).
`range` and `walk` need `--observer`; `range` measured the same switches at view /
simulation distance 6 / 4, 10 / 10 and 16 / 12, so one run is enough to
recheck it. BDS simulates a player's movement itself: a `walk` without the
forward flag is corrected to a drift, and the observer sees the server's position.

`--client-capture` records the scripted client's packets (both directions) to
`<out>/client-capture/packets.jsonl`, outside the repository like every raw result.
The BDS process gets this checkout's `endstone-sweep/src` first on `PYTHONPATH`, so
a worktree runs its own jobs even though the shared venv's editable install points
at another checkout; the plugin logs `jobs loaded from <path>` at startup.

Sweeps are resumable: rerun with the same `--out` and finished items
(`results.jsonl`) are skipped. To hand the BDS over mid-run, create
`<out>/stop.request`; the runner stops BDS gracefully and restores
`server.properties`. To pause a queue of runs at the next job boundary,
create `<runtime>/sweeps/1.26.51/hold`: every new `sweep.py` exits without
starting BDS while it exists.

A few block states crash Endstone in `Block.set_data`. The plugin marks the
item in flight (`<out>/inflight.json`, removed on a graceful stop); when a
run dies on it, the resumed run records that state as `crashed` for every
tool and moves on, so rerunning `sweep.py` with the same `--out` until
`done.json` appears completes the sweep.

## Runtimes observed (2026-10-25, turbo boost off; compare only like with like)

| Run | Items | Time |
|---|---|---|
| `capture.py` (both sessions, 112 summons) | 2 sessions | ~4 min |
| `drops --blocks all --samples 400` (first palette state of every block) | 17,073 cells, 6.8 M samples | 15 min |
| `drops` slice, 10 blocks x 7-14 tools x 200 samples | 126 | 6-15 s of sweep work, ~40 s with BDS start/stop |
| `armor-slots --items all` | 2,075 | 13 s |
| `armor-values` (31 items, 31 hits each) | 31 | 12 min |
| `attack` (43 tools, warm-up + 3 trials) | 43 | 2 min |
| `fuel --items all` (lava bucket burns 20,000 ticks) | 2,075 | 19 min |
| `mining --blocks slice` (10 blocks, 3 trials per variant) | 176 | ~20 min in two parts |
| `mining --variants held --trials 1` (2026-11-10) | 409 | 10 min |
| `mining --variants effects` (2026-11-10) | 5 | 2 min |
| `drops --blocks all --states all --samples 64` | 287,231 cells | ~50 min over 7 attempts (5 crashing states skipped, 3 handovers) |
