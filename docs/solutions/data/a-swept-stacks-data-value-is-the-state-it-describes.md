---
title: The data value a sweep reads off a block item is the state the stack describes
area: data
tags: [loot, drops, item, data value, aux, sweep, block state, stacking]
date: 2026-12-24
origin: fix/block-drops-from-sweep
status: current
---

## Context

The BDS drop sweep records each dropped stack as `item@data`. Most blocks read `@0`, but a chest
reads `@2`, an amethyst bud `@1`, a stonecutter `@2`, a mushroom stem `@15`, whatever state was
broken. An earlier table copied the stem's 15 as the item's data value.

## What we learned

- The server-side script API derives a block item's data from the block state its stack describes.
  Joined with `item_blocks.json` (the state each `/give` stack describes), all 976 dropped block items
  that describe their block's first state read 0, and all 21 that describe another one read something
  else: north is 2, "up" is 1. BDS sends those `/give` stacks with data 0 on the wire.
- Copying the number as a data value is a bug players notice: a mined chest (2) would no longer
  stack with a crafted one (0), because stacks join only with equal data values.
- Only three items disagreed with the join, and those are the real finding: silk-touched mushroom caps
  (14) and sheared glow lichen (63) describe a state `/give` does not.
- `bed@14` is not such a case: a bed is no block item, so its data value is the colour.
- Before copying an odd number from a sweep, ask what the reading tool computes it from, and
  join it with another table that would show the same thing.

## Where it lives

- `crates/unastar-data/tools/block_drop_tables.py` (`Stacks`),
  `crates/unastar/src/server/game/block_drops.rs` (`describe_state`),
  `crates/unastar/src/server/game/block_drops/sweep.rs` (`swept_identity`).
