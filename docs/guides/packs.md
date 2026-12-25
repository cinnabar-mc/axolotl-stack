# Resource packs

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

Behaviour packs are not loaded, apart from the functions and dialogues in `worlds/<world>/behavior_packs`.
