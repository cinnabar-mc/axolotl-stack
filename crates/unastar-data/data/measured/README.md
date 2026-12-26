# Measured BDS facts (decision D4)

Facts BDS 1.26.51 keeps in code, measured on a loopback BDS with the sweep
harness in `tools/bds-sweep` (Endstone plugin `endstone-sweep` plus the
`bds-sweep-client` scripted player). These files are measurements of BDS
behaviour, not copies of Mojang data files; the raw per-run logs
(`results.jsonl`, server logs) stay outside the repository in
`C:/Users/jvigu/orca/bds-runtime/sweeps/1.26.51/`.

`manifest.json` lists every artefact with its SHA-256, the BDS version, the
harness revision, the sweep runs (start time, status, seconds, item count) and
the measurement method. The capture-derived tables (`recipe_legacy_identities.json`,
`builtin_recipes.json`, `potion_types.json`, `block_name_keys.json`, `give_items.json`,
`pack_stack.json`, `actor_pick_items.json`) are not
sweep artefacts and record their source capture's SHA-256 inside the file
instead.
`dimensions.json`, `enchantments.json`, `enchantable_items.json`, `fireworks.json`, `stations.json` and `utility_blocks.json` are not
sweep artefacts either; they record their provenance in their `source` objects.
`tests/measured_manifest.rs` checks every listed hash and that no other file is
missing from the manifest. Regenerate a family with `sweep.py` (exclusive BDS
slot; resumable with `--out`) and then `summarize.py`, e.g.:

```powershell
cargo build -p bds-sweep
$py = 'C:/Users/jvigu/orca/bds-runtime/venv/Scripts/python.exe'
& $py -m pip install -e tools/bds-sweep/endstone-sweep   # once per venv
& $py tools/bds-sweep/sweep.py drops --blocks all --samples 400 --out <dir>
& $py tools/bds-sweep/summarize.py drops <dir>
```

## Files

| File | Content | Method |
|---|---|---|
| `block_drops/<block>.json` | `{"block", "cases": [...]}`, one compact case per line: `states` (list of requested block states sharing this case), `placed_states` (what BDS stored, aligned with `states`; only present where it differs), `tools` (tool keys sharing this outcome, see below), `samples`, `observed` (histogram of whole outcomes: per dropped stack `name@data` + `x` + count, `;`-separated, `""` = nothing), `fit`, `loot_table` | `/loot spawn <p> mine <block> mainhand` run as the sweep player holding the tool; 400 samples per tool for each block's first palette state, 64 for every other state |
| `block_updates/<family>.json` | `{family, method, row, rows: [...]}`, one row per line, in the shape `row` describes: the states BDS stored after each block scenario (stair corners, fence/pane/bars/wall connections, wall heights and posts, fence gate `in_wall_bit`, which neighbours hold each block up, which blocks hold attached blocks, plant soils, wall junctions, two-block halves); `connection_faces.json` is derived from `connections.json`: the blocks whose face fences, panes, bars and walls treat differently from their collision shape | `sweep.py scenarios`: blocks set through the Endstone block API with or without the block update a placement triggers, in waves of side-by-side cells on the superflat world, read back after the wait each file's `method` states |
| `block_updates/` (round 2) | `stairs_blocks.json` (every stair block), `connections_blocks.json` (every fence, pane, bars and wall with a curated set of neighbours; `connection_faces.json` is now derived from both connection files and lists single-state exceptions such as the full snow layer), `wall_heights_blocks.json` (every wall under a set of blocks), `multiface_support.json` (vine, glow lichen, sculk vein and resin clump faces as their holders go), `rails.json` (rail shapes from neighbouring rails), `soils_more.json` (lily pads, wither roses, red shrubs, mushrooms in daylight, cactus flowers and frog spawn, liquids included; `plant_soils.json` is derived from both soil files, and from the cactus field of `random_ticks/random_cane.json` for what stands on a cactus, and lists single soil states such as a water source) | `sweep.py scenarios --family stairs_blocks` and the round-2 families in `scenarios.py` |
| `block_updates/coral_*.json` (round 3) | `coral_timing.json`: `[kind, cell, repeat, trace]`, the tick each coral cell died, read every tick (a coral block set, `/setblock`ed or clicked into place, one whose water is removed, a coral plant with a neighbour change); `coral_water.json` and `coral_death.json`: the same and round 2's cells read every 10 ticks for 300 ticks (`[kind, cell, repeat, (before,) dead_by, last]`) | `sweep.py scenarios --family coral_death,coral_water` and `--family coral_timing` (`tools/bds-sweep/coral.py`): cells 16 blocks apart so water a cell brings reaches no other |
| `redstone/redstone_<family>.json` | `{family, method, row, rows: [...]}`, one row per line: `[name, witness, steps, trace]`: the circuit's `build`, `wait` and `timeline` steps (`minecraft:` left out of block names) and the trace of every watched block, `[tick, watch index, block, states]` for the first read and each change; `witness` gives the wave's redstone phase (BDS works the circuit every other tick). Families: dust, power through blocks, repeaters, comparators, torches, burnout clocks, observers (and their timing per kind of change), switches (every button and the lever, clicked), consumers (every door, trapdoor, fence gate, copper bulb and more), conductors (every block between a repeater and a lamp), dust climbing over and cut by every block | `sweep.py scenarios --family redstone_*` (`tools/bds-sweep/circuits.py`): circuits built with block updates in cells 22 x 6 apart, inputs changed at known ticks, every position read every tick |
| `redstone/blocks.json` | Derived from the per-block families: `conductors`, `cuts`, and per measured block state whether power climbs onto dust on top of it and comes down its far side | `summarize.py circuits` |
| `pistons/pistons_fliers.json` | The round 4 circuit rows (as in `infested/infested_break.json`): a vex, a bat or a pig summoned two ticks before a piston's head comes into its cell, eight times each, and the same without power | `sweep.py scenarios --family pistons_fliers` (`tools/bds-sweep/pistons.py`), `summarize.py round4` |
| `infested/infested_break.json` (round 5) | `{family, method, row, rows: [...]}`, one row per line: `[name, witness, steps, trace, items, actors]` (the round 4 circuit row, as in `pistons/` and `redstone/plates_*.json`): the scripted survival player breaks an infested block (every kind by hand; infested stone with a wooden pickaxe, with silk touch and with `doTileDrops` off; on peaceful and on normal), the block read every tick and the actors in the cell every tick (the silverfish it lets out) | `sweep.py scenarios --family infested_break` (`tools/bds-sweep/infested.py`), `summarize.py round4` |
| `infested/infested_release.json` | `{method, row, rows: [...]}`: per way an infested block goes (a creative or survival break by hand, with a pickaxe or with silk touch, `/setblock` and `/fill` with and without `destroy`, a TNT or a creeper beside eight of them), block, difficulty, `doTileDrops` and `mobGriefing`: how many went and how many silverfish came out; `spots` of the first row: where each of them stood in its block | `sweep.py scenarios --family infested_creative,infested_destroy` and `--family infested_blast` (`tools/bds-sweep/infested.py`), `gameplay_tables.py infested` |
| `random_ticks/random_<family>.json` | `{family, method, row, rows: [...]}`, one row per line: `[name, speed, read_every, build, watch, reads]`: a 16 x 16 field (crops on moist or dry farmland, sugar cane, cacti, copper of every shape alone or in a cluster, leaves alone or near a log, bare farmland, a dirt square with one grass block), its `randomtickspeed`, and per read the count of watched positions in each `[block, states]` | `sweep.py scenarios --family random_*` (`tools/bds-sweep/random_ticks.py`): fields 20 apart, the speed set per wave, read every 100 ticks for 30 reads; `summarize.py random-ticks` |
| `technical/{random_ticks,restart,races}.json` | `{cases: {name: {rows, only}}}`: `rows` is what the two runs of a case share, `only` what each has alone; a row is `[tick, name, value]`. How many random ticks a chunk of each height gets, what timed blocks do over a restart, and which of two pistons wins a gap |
| `liquids/liquids_<family>.json` | `{family, method, row, rows: [...]}`, one row per line: `[name, base, steps, trace, packets]`: the cell's absolute position, its steps (a liquid set and woken by a stone set on it, holes, walls, buckets), the trace of every watched position `[tick, watch index, block, states]`, and the block packets the scripted player was sent each tick (`[tick, block or subchunk, [[dx, dy, dz, layer, flags, block, states], ...]]`). Families: pilot (spread, falling, drops, sources, mixing, buckets), flow (drop search, walls, lava receding and falling), logged (the liquid layer), chunks (crossings), order and order2 (same-tick order), nether | `sweep.py scenarios --family liquids_*` (`tools/bds-sweep/liquids.py`); `summarize.py liquids` |
| `liquids/liquids_powder_<family>.json` | Rows as in the other liquid families plus `repeats` (alike repeats are kept once): red concrete powder set beside, under, over and in water and lava (`place`), placed by the player's click (`click`), landing (`land`), standing there when water comes (`flow`), beside waterlogged blocks whose water cannot flow out (`sealed`) and falling through water one to five deep (`sink`) | `sweep.py scenarios --family liquids_powder_*` (`tools/bds-sweep/powder.py`); `gameplay_tables.py powder` |
| `liquids/blocks.json` | Per block (first palette state): what spreading water and lava do to it (`{"breaks": [drops]}`, `"fills"` its liquid layer, `"blocks"`, `{"becomes": block}`) and whether it keeps water set into it and through which sides that water spreads (`holds`: `{"sides": [-x, +x, -z, +z]}`, `"popped"`, `"no"`) | `liquid_blocks_water`, `liquid_blocks_lava`, `liquid_holders`; `summarize.py liquids` |
| `explosions/creeper_hits.json`, `explosions/creeper_player.json` | Rows as in the other `explosions/tnt_*.json` of round 2: a creeper, normal or charged, 1 to 6 blocks from a held pig (a TNT as the control) or from the survival player at easy, normal and hard | `sweep.py scenarios --family creeper_hits` and `creeper_player` with `--client-capture` (`tools/bds-sweep/tnt.py`); `explosions_table.py` |
| `light/crops.json`, `emitters.json`, `grass.json`, `ice.json`, `open.json`, `spawns.json` | `{method, row, rows: [...]}`: growth of wheat behind each medium and at each block light level, grass spreading by level, what ice takes, both under the open sky at noon, dusk and midnight, and the monsters that spawned on floors of one block light level (`on_roof`: on top of the dark roof over it) | `sweep.py scenarios --family light_crops`, `light_grass,light_ice,light_open` and `sweep.py light-spawn` (`tools/bds-sweep/light.py`); `gameplay_tables.py light` |
| `block_updates/tile_drops.json` | `{method, row, rows: [...]}`: what each way a block goes leaves behind with `doTileDrops` on and off | `sweep.py scenarios --family tile_drops` and `tile_drops_blast` (`tools/bds-sweep/tile_drops.py`); `gameplay_tables.py tile-drops` |
| `armor_causes.json` | `{method, row, rows: [[cause, {set: dealt}]]}`: what a hit of 40 of each `/damage` cause deals a player in nothing, diamond, and diamond with each protection enchantment at IV (null: refused) | `sweep.py armor-causes` (`tools/bds-sweep/armor.py`); `gameplay_tables.py causes`; docs/research/gameplay-values-bds-1.26.51.md |
| `block_actor_defaults.json` | `{method, actors: {block: hex}}`: the block actor (network NBT) BDS announces right after a player places each block, signs left out | derived from the placement captures (`crates/unastar/src/server/game/testdata/bds-placements*.json`) by the ignored test `write_block_actor_defaults`; `block_actor_defaults_match_the_placement_captures` checks it is current, so it is not in the manifest |
| `armor_slots.json` | `{item: {head, chest, legs, feet, offhand}}`, true when the slot holds the item after the command | `/replaceitem entity <player> slot.armor.<slot>\|slot.weapon.offhand 0 <item>` |
| `dimensions.json` | What the Overworld, the Nether and the End do differently: heights, sky, light, water, lava, fire, beds and anchors. `source` names the measurement behind each field, `unmeasured` the values that stand in for one | `tools/bds-sweep/dimensions.py`; docs/research/dimensions-bds-1.26.51.md |
| `item_blocks.json` | `{items: {item: {block, states} or null}, not_given: [...]}`: the block state BDS describes a stack of each item with (`null`: the item is no block item, e.g. doors, beds, signs, hoppers); `not_given` lists the items `/replaceitem` refuses (internal block items such as double slabs and wall signs) | `sweep.py item-blocks`: `/replaceitem entity <player> slot.hotbar 0 <item> 1` for every registry item, slot 0 of the next main-inventory `InventoryContent` the scripted client received |
| `block_picks.json` | `{blocks: {block: {placed, by?, item, amount?, with_data?}}, no_item: [block], not_placed: {block: why}}`: what a creative player's `BlockPickRequest` puts in an empty inventory, for every block whose own name `/give` refuses and a few it knows; `with_data` only where the pick with data gives something else (`text` is its name and lore), `by: script` where `/setblock` does not know the name | `technical.py run picks --repeat 2`, `backlog_tables.py picks` (session `tools/bds-sweep/technical/scenarios/picks.js`) |
| `pick_names.json` | `{names: {item: key}}`: the `GuiDataPickItem` of each item a pick of `block_picks.json` put into the player's hand | the captures of `technical.py run picks --repeat 2`, `backlog_tables.py pick-names` |
| `block_clicks.json` | `{placing: {item: class}, placing_classes: [{click: {cell: block, actors?, used?}}]}`: what 17 clicks on stone by a survival player change, for every block item `/give` knows; `cell` is the offset from the one at the clicked face, `{}` the item's own name, `used` only where it is not one for a change and none for no change | `technical.py run placing --repeat 2`, the items that differ `--label again --repeat 3`, `backlog_tables.py clicks` |
| `block_surroundings.json` | `{supports: {name: [block, states]}, scenes: {trial: {item, on, face, yaw?, pitch?, point?, sneak?, set, gives}}, facing: {"ITEM, pitch P": {way: [cell]}}, holders, hangers, dark: {item: [{gives, where: [support]}]}}`: what a survival player's click changes on, under, in and beside other blocks; cells are offsets from the player, who looks along +z | `SITUATIONS=PART technical.py run situations --label PART --repeat 2`, the trials that differ with `NAMES=FILE --label PART_again --repeat 3`, `backlog_tables.py block-surroundings` |
| `block_breaks.json` | `{breaks: {block: {held: [ticks, wear, haste?]}}, stands: [block], other: {"BLOCK HELD": why}}`: ticks from the hit to the break and what it wears off the tool, for a survival player on the ground | `technical.py run breaking --repeat 2`, `ONLY=... --label breaking_again --repeat 3`, `backlog_tables.py breaks` |
| `block_drops_many.json` | `{cells: [{block, states, tool, outcomes: {"item@data x count;...": times}}]}`: 20,000 drops a cell, for the chances the drop sweep's 400 leave open; read by `tools/block_drop_tables.py` | `technical.py run drops_many --repeat 2`, `backlog_tables.py drops-many` |
| `creative_inventory.json` | `{groups: [{category, name, icon, icon_data?}], items: [{group, item, aux?, block?, user_data?}]}`: the `CreativeContent` BDS sends a joining player, in its order | the logins of `technical.py run picks --repeat 2`, `backlog_tables.py creative` |
| `stack_sizes.json` | `{stack_size: {item: count}, gives_instead: {item: item}}`: the count in the first slot after `/give @s <item> 65`, for every item `/give` knows, and what a group's name hands out | `technical.py run stack_sizes --repeat 2`, `backlog_tables.py stack-sizes` |
| `technical/<group>.json` | `{cases: {scenario: {rows: [[tick, what, value]], only?: [rows of run 1, rows of run 2]}}}`: machines, vehicles, villagers and mobs played on plain BDS, two runs each; `rows` is what both runs agree on. What each group plays is in the manifest, what it says in `docs/research/technical-bds-1.26.51.md` | `technical.py run <group> --repeat 2`, `technical.py fixture <group>` (`tools/bds-sweep/technical/scenarios/`) |
| `mobs/census.json` | `{mobs: {kind: {plain, born, named}}, falls: [{mobs, height}], hurt_by_falls: {kind: {blocks: damage}}, spoils: {kind: {player, fall, kill}}}`: the components a script reads of each mob as summoned, young and named (the last two only where they differ); its feet above the floor each tick of a fall of 20 blocks; the damage of falls; items and experience it leaves. Two values in a list: the sessions differ | `technical.py run census falling spoils --repeat 2`, `backlog_tables.py mobs` |
| `mobs/records.json` | `{common, records: {actor: {is, lacks, varies}}}`: the records BDS saves, tag by tag as `[type, value]` |
| `mobs/draws.json` | `{mobs: {kind: {many, tag or attribute: {value: how many}}}}`: what a spawn draws by lot |
| `mobs/cadence.json` | `{mobs: {kind: {ticks: [least, greatest distance, updates]}}}`: how often a viewer hears of a moving actor |
| `mobs/touches.json` | `{names, leads, ties, eggs, breaks, pairs, lambs}`, each by kind: what one click of a player does |
| `mobs/hands.json` | `{reach, conversions, leftovers, kept, withers, pounces, fed, collars, taming}`: how far a click reaches and what comes of it |
| `mobs/despawns.json` | `{simulation distance: {kind: {"from to": [tick it was gone, or null]}}}`: who is taken away how far from the player, and when |
| `mobs/biomes.json` | `{places: {"biome, block, time": {kind: [how many came in a tick]}}}`: what comes by itself |
| `mobs/structure_record.json` | `{edits: {case: {ticks, floor, fortress, …}}}`: what came by itself on a plain floor of nether brick and in a real fortress after the structure records of tag 119 were changed while the server was down, and what became of the records | `structure_record` of the technical sweep, `backlog_tables.py structures` |
| `technical/nan_pitch.json` | `{scenario: [feet after each input, or null]}`: a player whose inputs carry a pitch that is no number for a while, as a viewer is told of it | `tools/movement-diff/relays.py` over two runs of `corpus-nan.json` |
| `structure_seeds.json` | `{places: {dimension/kind: {at, after 1, after 2: {nothing, inside out: {what became of the record: chunks}}}}}`: whether BDS adds structures of its own seed to chunks made under another one | `structure_seeds.py` |
| `mobs/pushed.json` | `pistons`: `{mob: {way: [x or y each tick]}}`; `shoves`: `{mob: {it, cow, run into, the cart}}`; `seats`: `{vehicle: {takes, leaves}}`; `rests`: `{below: {above: height}}`; `crowds`; `plates`: `{plate: {[[tick, power]]: [who]}}`: every actor pushed by a piston, slime, a cow and a cart, seated, stacked, crowded and on plates | `technical.py run pushing bumping resting crowds plates`, `backlog_tables.py pushed` |
| `structure_records.json` | `{structures: {dimension/kind: {dimension, at, chunks with it, records: {"cx,cz": hex}, blocks seen}}}`: the raw records of tag 119 of every kind that has one, and the kinds that have none | `structure_records.py`, `structure_records.py fixture` |
| `fuel_burn_ticks.json` | `{item: ticks}` for every item that lights a furnace | furnace with one cobblestone input and the item as fuel; server ticks from lit to unlit (±1) |
| `armor_values.json` | `{item: {slot, defense, toughness_range, per_hit}}`: health lost per hit for each damage amount; `defense` exact (from a 1000-point hit); `toughness_range` = interval per damage amount where the 1/hits read-out resolves it, else null (formula in `summarize.py`) | wearing only that (unbreakable) item, `/damage <player> D entity_attack` repeated past the hurt cooldown, max health 2000, natural regeneration off |
| `armor_causes.json` | `{method, row, rows: [[cause, {set: lost}]]}`: health one `/damage <player> 40 <cause>` costs bare, in diamond armour and with each kind of protection on it | `sweep.py armor-causes`; `gameplay_tables.py causes` |
| `armor_wear.json` | `{item: {slot, wear: {damage amount: durability lost}}}` for one hit of each amount | wearing only that (breakable) item, one `/damage <player> D entity_attack` per D, the piece read back before and after each hit |
| `attack_damage.json` | `{tool key: {tool_item, damage: [per trial], consistent, gamemode, wear}}`; `wear`: durability damage each trial added to the held stack, the ignored warm-up attack first | the scripted player (survival) attacks a fresh pig (InventoryTransaction attack); Endstone `ActorDamageEvent` value; the held stack read back after every trial |
| `infested_blocks.json` | `{pairs: [{host, infested}], never_merged: [...]}`: the blocks a silverfish hides in and the infested block each becomes | a silverfish with no target in a 1 x 1 pit cut into a 3 x 3 x 4 block of one kind (`sweep.py silverfish --items blocks`), three runs per kind; the infested block is the `UpdateBlock` sent with the silverfish's `RemoveActor` |
| `mining_ticks.json` | `{block state: {variant: {ticks: [trials], median, tool_item, commands, on_ground, in_water, wear}}}`; variants: tool key plus `+efficiencyN`, `+hasteN`, `+mining_fatigueN`, `+underwater`, and held items by name; `wear`: durability damage each break added to the held stack. Airborne is not measured (levitation lifts the player out of reach); the `+underwater` cells are unreliable (the water ran off the player's head between trials) | the scripted player keeps mining (Start/ContinueDestroyBlock); ticks from the click event to the break event (±1 tick); the held stack read back after every break |
| `recipe_legacy_identities.json` | canonical input/output item and aux identities for legacy recipe spellings | pinned 1.26.51 CraftingData capture; `../../tools/extract_recipe_identities.py` |
| `builtin_recipes.json` | native shaped/shapeless/user-data recipes absent from pack JSON, stable UUID groups/multi identities, result NBT and canonical block states (`null` explicitly means no block state) | same pinned capture; transient network ids/random UUID values discarded; source SHA-256 included |
| `actor_pick_items.json` | `{actors: {actor: {item, aux, name, data_user_data?}}, no_item: [actor]}`: the item and `GuiDataPickItem` name a creative pick of each summonable actor gives, the user data a pick with data gives when it differs, and the actors whose pick gets no answer; `source_sha256` of the run's `packets.jsonl` | `tools/bds-sweep/protocol_probe.py pick-actors` (a creative player with `PlayerAuthInput` summons each actor beside itself and picks it without and with data on an empty inventory) and two rechecks of the actors it missed (`pick-actors ACTORS`), then `tools/bds-sweep/pick_table.py` over the three runs (an answer in any run counts: mobs that move out of reach are missed); the picks' packets are committed under `crates/bds-extractor/captures/1.26.51/protocol/pick-actors/`, `pick-recheck/`, `pick-recheck2/` |
| `enchantments.json` | `{source, anvil_levels: {weight: levels}, enchantments: {name: {lang_key, max_level, weight, primary_slots, secondary_slots, min_cost, exclusive_group, excludes, list, treasure, discoverable}}}`: the rules of every enchantment, keyed by the bare names of the BDS 1.26.51 `Enchant` command enum; slots are `0x` bit masks (`source.slot_bits` names them) | moved unchanged from the random-enchanting table in `unastar-rules` and the `/enchant` lang keys (provenance in `source`); not a sweep artefact. `unastar-rules/build.rs` generates the `Enchantment` type from it (decision 0052) |
| `enchantable_items.json` | `{source, items: {item: {slots, value}}, books: {plain, enchanted}}`: the enchantment slot bits and enchantability of every item without a `minecraft:enchantable` component whose slots are known | slots from the masks BDS sends with enchanting-table offers, those of tools the table refuses from the bits left over in `enchantments.json` (public references name them), enchantability moved from `crates/unastar/src/item/enchanting.rs` and checked against every captured offer |
| `stations.json` | `{source, unmeasured, stations: {station: {window, blocks}}, anvil, repair, enchanting}`: windows, anvil costs and wear, what repairs what and enchanting-table rules; `unmeasured` lists the values no capture settles | read from the station captures in `crates/unastar/src/server/game/inventory/stations/testdata/`, whose replay tests compare them |
| `fireworks.json` | `{source, flicker, trail, shapes: {shape: [items]}}`: what items besides dyes do to a firework star in the crafting grid | public reference, not measured; the dyes come from `builtin_recipes.json` |
| `utility_blocks.json` | `{source, composter: {chance: [items]}, note_block: [{instrument, blocks, suffixes, tags, material}], banner: {max_patterns, patterns, dyes}}`: composting chances, note block instruments by the block below, banner patterns with the loom item each needs, dye colour numbers | mostly public reference, not measured; `source` names the values a capture shows |
| `potion_types.json` | lowercase pack potion type identifier to measured aux | unique labelled-graph solution against all captured brewing edges; source SHA-256 included |
| `block_name_keys.json` | block identifier to the translation key command feedback names it by (`minecraft:dirt` → `tile.dirt.default.name`); blocks the `Block` command enum refuses are absent | `capture.py --commands` session of `/testforblock 8 199 8 <block>` for every palette block (default state) against stone, `--command-wait 150`, answers paired in order; `commands.testforblock.failed.tile` names the expected block; source SHA-256 of the session's `command-outputs.json` included |
| `give_items.json` | item name to the item `/give` gives (the block state its stack carries is `item_blocks.json`'s); `not_found`: names the command's item list has that BDS answers with `commands.give.item.notFound` | `/give @s <item>` for every native registry item, hotbar slot 0 of the inventory BDS resent (`crates/unastar/src/command/exec/testdata/bds-give.json`), cut by the ignored test `writes_the_give_table` in `crates/unastar/src/command/exec/give.rs`; source SHA-256 of that file included |
| `pack_stack.json` | the server and client pack stacks `/packstack` lists (name, UUID, type, version), in order | command probe (`tools/bds-sweep/command_probe.py`): `/packstack server verbose` on the console, `/packstack client verbose` from an operator player, a dedicated server without added packs; source SHA-256 of `crates/unastar/src/command/exec/testdata/bds-command-probe.json` included |

`loot_table` uses the behaviour-pack loot-table schema (`pools`, `rolls`,
`entries` of `type` `item`/`empty`, `weight`, `functions` `set_count` and
`set_data`). `fit: "exact"` means every sample produced the same outcome and
the table reproduces it exactly. `fit: "empirical"` means the outcome varied:
there is one pool per dropped item, and each observed count of that item is an
entry weighted by how often it was seen. Items are treated as independent of
each other, and the weights are sample frequencies (see `samples`), not
derived probabilities. Consumers that need the exact random rule (fortune
formulas, flint chance and similar) derive it from `observed` and record the
derivation (`../../tools/block_drop_tables.py` does, for the server's block
tables); the measured histogram stays the evidence. A block item's `data` is the
legacy value of the block state the stack describes, not of the broken state: a
chest reads 2 (facing north) whichever way it faced, and 0 means the block's
first state (see `item_blocks.json`). `fit: "unstable_block"`
(buttons, frames, wall banners, tripwire hooks, … without support) means the
block popped off during sampling, so `observed` is not a drop table and
`loot_table` is null; `fit: "not_placeable"` means BDS stores another block
for that state (flowing liquids, bubble columns, soul fire); `fit:
"server_crash"` means setting that state crashed Endstone (access violation in
`Block.set_data`) and nothing was measured. Exact cases that differ only in the
block state are folded into one case listing every state.

Tool keys: `hand`; `<tier>_<kind>` for `minecraft:<tier>_<kind>` (tiers wooden,
stone, copper, iron, golden, diamond, netherite; kinds pickaxe, axe, shovel, hoe,
sword); `shears`; enchantments appended as `+<enchantment><level>`
(`diamond_pickaxe+fortune3`, `diamond_shovel+silk_touch1`). Per block the
drops sweep uses: hand, every tier of each correct tool (protocolgen native
mining classes), one wrong tool (diamond), shears, silk touch and fortune
I-III on the diamond correct tool (pickaxe when none). Mining variants add
`+efficiencyN`, `+haste1/2`, `+mining_fatigue1`, `+underwater` (diamond correct
tool), `hand+haste1/2/3`, `hand+mining_fatigue1/2`, and held items keyed by name
(`apple`, `iron_chestplate`, `wooden_spear`, ...).

Coverage: drops for every canonical block state of the protocolgen 1.26.51
palette (22,091 states, 287,231 (state, tool) cells); 5 states crashed Endstone
(43 cells: one yellow glazed terracotta, one prismarine double slab and three
hanging-sign states); mining for the 10-block slice of `sweep.py`, Haste I-III
and Mining Fatigue I-II by hand, every non-tool item the parity catalog gives a
`digger` facet (110) on dirt, netherrack and oak leaves, and every tool's speed
and wear on dirt and netherrack (and on wool, vine, glow lichen and short grass
for shears and the weapons); armour slots and fuels for every registry item;
armour values and wear per hit for every `minecraft:is_armor` item; attack damage and wear for
every tool tier, trident, mace, spear and sharpness I-V. Not measured yet:
airborne and underwater mining, enchantability, mining for other blocks.

Notes from the sweeps:

- `/replaceitem` puts any item into `slot.armor.head` and `slot.weapon.offhand`;
  chest, legs and feet only take items that fit them. This is the command path;
  inventory transactions can be stricter.
- `/loot spawn … mine` drops each item of a stack as a separate item actor (two
  diamonds from fortune are two actors with count 1); `observed` keeps them
  separate.
- The first attack after the held item changes deals no damage; the attack job
  makes one warm-up attack before its three measured trials.
