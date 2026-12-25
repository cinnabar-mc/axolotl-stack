---
title: A block's actor is gone before BlockChanged observers hear of the change
area: server
tags: [block-actor, observers, drops, containers]
date: 2026-12-24
origin: PR "feat(unastar): campfires, lecterns, item frames, banners and other utility blocks"
status: current
---

## Context
Campfires, lecterns and item frames keep what they hold only in the chunk's block actor. A
`BlockChanged` observer looked like the one place to drop it, as jukeboxes do.

## What we learned
The chunk removes the actor in the same call that writes a block of another type, and `BlockChanged`
fires after it. An observer that reads the actor finds nothing, so the contents vanish silently.
Jukeboxes got away with it only while they had a live copy: after a restart the disc was gone, so
`utility::breaking` now reads it before the write as well.

Take the contents out before the write. Four paths break a block and all need it: a player's break,
`pop_block`, `destroy_block` and explosions. Containers already do this in `containers::breaking`;
`utility::breaking` sits beside it and also returns the item a banner drops as, which the loot table
cannot know. A plain `set_block` over such a block (`/setblock`, a piston) still loses the contents.

A chunk that unloads takes the actor with it too: state kept outside the chunk (cooking times) has to be
written back now and then, and found again when the chunk loads.

## Where it lives
- `crates/unastar/src/world/chunk.rs`: `set_block_inner`
- `crates/unastar/src/server/game/utility/mod.rs`: `breaking`
- `crates/unastar/src/server/game/blocks.rs`, `explosion.rs`: the four paths
