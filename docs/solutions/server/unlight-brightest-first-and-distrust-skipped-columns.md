---
title: Take light out brightest first, and distrust what a flood had to pass by
area: server
tags: [light, flood-fill, performance, chunks, incremental]
date: 2026-12-24
origin: openspec/changes/archive/2026-12-24-block-light
status: current
---

## Context
`world::light` follows block changes: it puts out the light a changed cell gave, then spreads
light again. The algorithm was first tried as a small scratch model compared with a full flood
over random writes, loads and unloads, because the fleet does not run tests.

## What we learned
- The order cells are put out in does not change the result but doubles the work. Last in, first
  out, a dimmer cell is often reached before the brighter ones beside it, takes them for light
  that stays, and queues itself to be lit again: 6,384 cells for one torch in open air. By level,
  brightest first, it is 3,304.
- A flood that meets a column whose chunk is away skips it, and that column's stored light is
  then out of date although its chunk logged nothing. If the same chunk object comes back, "no new
  writes" is not proof the light is right. Mark such a column as not followable when it is skipped.
- `BlockData::{emit_light,filter_light}` are those of the block's first state: a lit candle reads
  as dark. 51 blocks differ between states. Read `unastar_data::light::of(state)`.

## How to apply
Compare any incremental flood with a recompute under random interleavings that include unloading,
returning and replaced chunks, and assert the work counter exactly for one simple change.
