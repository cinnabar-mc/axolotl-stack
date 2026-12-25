# Upgrade old worlds

## Why

A Bedrock world keeps each chunk as the version that last saved it did. A chunk nobody visited since an older version has
old block names, no arms on its fences, and before 1.16.100 even its version under another key. Such chunks did not load,
and the oldest were taken for missing and generated over. A block of a newer game kept its whole chunk from loading.

## What Changes

- Chunks from 1.0 on load, with blocks, items, biomes and actors under their names of today.
- **BREAKING (spec):** a `minecraft:` block or state nobody knows no longer fails its column. It is `minecraft:unknown` in the
  running world and is saved again with its own name, states and version.
- A chunk that is stored but cannot be read is an error, never a missing chunk.
- Block items are saved with their `Block`.

## Impact

`world-storage` spec; decision 0154, which replaces a part of 0039; `unastar-data::block_upgrade`, `unastar::storage`,
`unastar::server::game::upgraded`.
