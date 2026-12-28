---
title: A block state's number is another one in the next version
area: storage
tags: [block state, runtime id, palette, upgrade, item stack, player record, worldgen]
date: 2026-12-26
origin: feat/v70-data
status: current
---

## Context

Going from 1.26.51 to 1.26.70, every canonical block state got another number (stone 3317 became 3524), though only six
blocks have other states. Nothing fails when an old number is read: it is a valid state of another block.

## What we learned

- Look for every number that outlives the process. Chunks save names, but the stacks of a player saved the number of
  their block, and the oldest chunks have palettes of numbers.
- Look for every reader of the native tables by path, in build scripts and in other crates too. The world generator's
  build read `inputs/1.26.51/native` by itself: with the old path it would have compiled, and placed wrong blocks.
- Numbers hide in committed tables too: `unastar_noise/java_data/bedrock_blocks.json` turns every Java state into a number of
  the palette. It was missed at first, and Java terrain would have been of wrong blocks. A test of `unastar-data` holds its
  version to the palette's now (`java_blocks_have_the_numbers_of_this_palette`).
- A block with more states breaks code that lists its states. Fire was known by the 16 states with an age; one with an arm
  had no age and would not have ticked again.
- A pack can name what the server does not know yet, and that stops the server when it starts: 18 mobs are immune to the
  new effect `freezing`.
- Save a name or the state's hash (FNV-1a of name and states), never a number.

## Where it lives

`crates/unastar-data/src/block_upgrade.rs` (`numbered_in_1_26_51`), `crates/unastar/src/storage/provider.rs`
(`StoredItemStack::block_hash`), `crates/unastar/src/server/game/upgraded/tests/our_world.rs`.
