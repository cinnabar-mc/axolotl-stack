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
| `spawn_rules` | replace those of vanilla entities |
| `entities` | replace vanilla entities; add entities that name a vanilla class as `runtime_identifier` |
| `items` | replace vanilla items that have a document in the vanilla pack; add items of `format_version` 1.16.100 or later |
| `functions`, `dialogue` | of every pack in the world's own folder, listed or not |

New items and entities work in `/give` and `/summon`, by their full names. A document that cannot be used is named in
the log with its path and left out; a vanilla entity whose replacement is broken stays as it was.

Not supported yet: custom blocks, `player.json`, entities without a vanilla class, spawn rules of new entities, new
items in the creative menu, spawn eggs, camera presets and splines. Scripts are not planned: see [plugins](plugins.md).
The log says which components of a new item clients are not told about.
