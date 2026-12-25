# Proposal: behaviour packs from disk

## Why

A world's behaviour packs do nothing here but bring functions and dialogues. Owners who come from BDS have packs
that change mobs, loot, trades and recipes and add items and entities. Decision
[0015](../../../docs/decisions/0015-vanilla-scope-with-extensible-registries.md) built the registries for it; this is
group C of [`data-driven-gameplay`](../data-driven-gameplay/proposal.md), started as its own change.

Prior work: the resource packs of a world (`unastar_packs::installed`), which read BDS's folders and check packs as
files of strangers.

## What Changes

**Stage 1, in this pull request**

- The packs in `worlds/<world>/world_behavior_packs.json` are read once at the start, from the folders BDS uses.
- Entities, loot tables, economy trade tables, spawn rules, recipes and item documents of packs are laid over the
  vanilla ones. The topmost pack with a document of a name counts, whole.
- Entities of their own are registered and told to clients when they name a vanilla class as `runtime_identifier`.
- Items of their own (format 1.16.100 and later) are registered and told to clients in the item registry packet, in the
  form of the 31 component-based items BDS 1.26.51 sends.
- A document that cannot be used is named in the log with its path and left out.

**Stage 2**: custom blocks. The block registry is a process-wide palette of the vanilla states: pathfinding, light,
redstone, storage and the wire numbering are compiled from it, and the client numbers custom blocks by a rule nobody
has measured. That is a change of its own.

**Stage 3**: entities without a vanilla class, `minecraft:player` of packs, custom items in the creative menu, spawn
eggs, spawn rules of new entities, texts of packs, camera splines and presets, biomes, features and structures.

Not planned: scripts. unastar's plugins are WebAssembly
([decision 0007](../../../docs/decisions/0007-unastar-is-a-server-product-with-wasm-plugins.md)).

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `pack-loader`: behaviour packs of a world are read and laid over the vanilla data.

## Impact

- Crates: `unastar-packs` (documents of an installed pack), `unastar-rules` (bounds of a loot roll), `unastar`
  (`registry/addons`, `server/packs.rs`).
- No cost per tick: everything is merged before the registries freeze.
- Parity rows: `platform.addons` (stays partial).
