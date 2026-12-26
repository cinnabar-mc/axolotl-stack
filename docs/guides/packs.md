# Packs

## Resource packs

A world's resource packs are offered to everybody who joins, as on BDS 1.26.51. The layout is BDS's:

```text
resource_packs/<any name>/manifest.json       a pack in a folder
resource_packs/<any name>.mcpack              or packed (.mcpack or .zip)
development_resource_packs/...                the same
worlds/<world>/resource_packs/...             the same, only for this world
worlds/<world>/world_resource_packs.json      which of them the world uses
```

The list names each pack by the `uuid` and `version` of its manifest's `header`; the first one is on top. A
subpack is chosen with its `folder_name`:

```json
[
  { "pack_id": "11111111-1111-4111-8111-111111111111", "version": [1, 0, 0] },
  { "pack_id": "22222222-2222-4222-8222-222222222222", "version": [1, 2, 0], "subpack": "low" }
]
```

`server.require_resource_packs = true` in `unastar.toml` (BDS: `texturepack-required=true`) refuses who does not
take them. `/packstack client exclude-vanilla` lists what is offered.

Packs are read once, when the server starts. One that cannot be offered is named in the log with the reason and
left out; the server and the other packs go on:

- its manifest is missing or damaged, it is no resource pack, the version in the list is not the installed one,
  or the subpack does not exist;
- a file name leads out of the pack, there is a link in it, or the archive is encrypted;
- it is too large: 65,534 files, 256 MiB packed or 1 GiB unpacked for one pack; 64 packs and 512 MiB for all.

Of a pack in a folder, files and folders whose name starts with a dot stay on the server. If a pack is there
twice, the world's own folder counts first, then `development_resource_packs`.

A client gets 128 KiB every 200 ms (5 Mbit/s), and less on a slower line: the next piece waits until at most 512 KiB
are on their way. It has 5 minutes and six times what the packs take at full speed, enough for 1 Mbit/s.

Change the version in the manifest and in the list when a pack changes: clients keep what they downloaded by
its id and version.

## Behaviour packs

Behaviour packs lie in `behavior_packs`, `development_behavior_packs` and `worlds/<world>/behavior_packs`, and
`worlds/<world>/world_behavior_packs.json` lists those the world uses, in the same form. The same rules and limits
hold. Of two packs with a document of one name the upper one's counts, and replaces the other whole.

| Folder of a pack | What works |
|---|---|
| `loot_tables`, `recipes` | replace vanilla ones, add new ones |
| `trading` | replace and add economy trade tables |
| `spawn_rules` | replace those of vanilla entities, add those of new ones |
| `entities` | replace vanilla entities, and the player in part; add entities, with a vanilla class as `runtime_identifier` or without one |
| `items` | replace vanilla items that have a document in the vanilla pack; add items of `format_version` 1.16.100 or later |
| `blocks` | add blocks with states, permutations and the `placement_direction` and `placement_position` traits, each with its item |
| `cameras/presets`, `aim_assist/categories`, `aim_assist/presets` | replace and add |
| `cameras/splines` or `camera/splines` | add camera paths for `/camera <players> play_spline <name>` |
| `functions`, `dialogue` | of every pack in the world's own folder, listed or not |

New items and entities work in `/give` and `/summon`, by their full names. A document that cannot be used is named in
the log with its path and left out; a vanilla entity whose replacement is broken stays as it was.

New items, blocks and the spawn eggs of new entities with `is_spawnable` stand in the creative menu.

Blocks of packs need `block_network_ids = "hashed"`, the default. The log names the components of a block that have no
effect here, such as `support`, `instrument_sound` and `connection_rule`. A piston does what
`minecraft:movable` says, and pushes a block without it. Names and texts of states have at most 200 bytes. All packs together can have 43,000 block states, one block 4,096.

An entity without a `runtime_identifier` is what its components say. With one it also behaves as that vanilla entity
does in code: a `minecraft:slime` splits, a `minecraft:chicken` glides. New entities need a namespace of their own.
An entity is at most 32 blocks wide and high, with the largest scale it has anywhere in its document. What dies gives
at most 100,000 experience. The spawn egg of a new entity does nothing to a spawner.

Of a pack's `player.json` these components count: `attack` (one number), `breathable`, `exhaustion_values`,
`experience_reward`, `hurt_on_condition`, `insomnia` and `rideable`. All others, component groups, events and
properties stay vanilla, and the log names those the pack changed. Clients show the air as if a full supply were 15
seconds, and a player who leaves keeps at most as much. That includes `health`, `movement` and
`collision_box`.

Scripts do not run: see [future work](#future-work-deferred). Server code goes into [plugins](plugins.md).

The log says which components of a new item clients are not told about, and which they are told of but the server
does nothing with: `camera`, `piercing_weapon`, and `projectile` without `throwable`. An item with `minecraft:damage`
hits that much harder than a bare hand. One with `block_placer` places that block, on the blocks `use_on` names (by
name only). One with `throwable` and `projectile` throws that entity at once, however long it says it is drawn. A
projectile flies at most 32 blocks per tick, and `launch_power_scale` is at most 32.

New entities spawn by their `spawn_rules`. With a vanilla class they also need what that class needs in code, such as
light and grass for a `minecraft:cow`. The log names a condition that can never spawn anything.

A camera preset takes what it does not say from its `inherit_from`. One with `aim_assist` switches that on while the
client uses it. `/aimassist set` works for players whose client reported a camera that allows it. A spline plays on
`minecraft:free` and cameras that inherit from it. No published document shows a whole spline, so this is our reading:

```json
{
  "format_version": "1.26.0",
  "minecraft:camera_spline": {
    "identifier": "ours:path",
    "total_time": 3,
    "spline_type": "catmullrom",
    "control_points": [[0, 70, 0], [5, 71, 0], [9, 70, 4]],
    "progress_key_frames": [{ "progress": 0, "time": 0 }, { "progress": 1, "time": 3, "easing": "in_out_sine" }],
    "rotation_key_frames": [{ "rotation": [0, 90, 0], "time": 0 }]
  }
}
```

There can be 256 presets, splines, aim assist categories and aim assist presets each, and 1,024 points and key frames
in a spline. What clients are sent of the cameras, of aim assist and of the splines is at most 128 KiB each. The log names
what is left out, and documents in other folders.

Numbers in loot and trade tables must lie between -1,000,000 and 1,000,000.

## Taking a pack out

Items of a pack that is no longer there stay where they are: in inventories, chests, mobs, offers. They do nothing, look
like the game's unknown item and are saved with their names, so they work again when the pack is back. Stacks that a
pack made smaller stay as large as they were until something is taken from them.

Blocks stay too: they are solid, look like the game's unknown block, and leave their item when they are broken. A block
whose pack gained a state since has the default value of it.

## Future work (deferred)

Vanilla parity with 1.26.70 comes first; what third-party packs still lack waits until then. The tracked state is in
`platform.addons` and `platform.resource_packs` of [`systems.toml`](../parity/systems.toml).

- **Script API** (`@minecraft/server`, `@minecraft/server-ui`): a pack's `script` module is ignored with a warning and the
  rest of the pack is used. Scripted add-ons need it.
- **World generation:** `biomes/`, `features/`, `feature_rules/` and `structures/` of a pack are not read, and the log does
  not say so. Only the ten folders in `addons::FOLDERS` are, plus `functions` and `dialogue`.
- **The rest of `player.json`:** seven components count today. `movement`, `collision_box`, component groups, events and
  properties stay vanilla. `health` and `loot` are written on `feat/packs-rest`.
- **Blocks:** `support`, `connection_rule`, `instrument_sound`, `liquid_detection`, `precipitation_interactions`,
  `chest_obstruction`, `sticky` of `movable` and `item_specific_speeds` of `destructible_by_mining` have no effect, and
  blocks of packs do not work with `block_network_ids = "sequential"`. All of it is written on `feat/packs-rest`.
- **Items:** `camera`, `piercing_weapon`, a `projectile` that is only ammunition, the draw time of `throwable`, and states
  or tags in `use_on` of `block_placer` have no effect. `feat/packs-rest` has the last three.
- **Encrypted resource packs:** an encrypted archive is left out, and no `content_key` is read for a pack, so Marketplace
  packs cannot be offered.
- **Checks against BDS 1.26.71:** 19 `provisional` clauses of `platform.addons` (which pack counts, legacy numbers of
  blocks, items of a removed pack, where a thrown item starts, and others) and 5 of `platform.resource_packs` are our
  reading until recorded. The scenes are in [K1](../research/verification-backlog.md#k1-packs-and-serverproperties).

`feat/packs-rest` is not merged. It still leaves out `charge_on_draw` of `shooter`, `snowlogging`, and a reach of
`piercing_weapon` beyond 6 blocks.
