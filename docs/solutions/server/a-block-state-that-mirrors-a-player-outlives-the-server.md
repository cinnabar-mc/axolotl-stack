---
title: A block state that mirrors a player outlives the server, and an unloaded block is not an answer
area: server
tags: [sleeping, beds, persistence, shutdown, respawn, chunk-unload]
date: 2026-12-24
origin: "PR #126 (review fixes to the archived change 2026-11-17-sleeping-in-beds)"
status: current
---

## Context

A bed's `occupied_bit` says that a player sleeps in it. The bit is stored with the chunk, the
sleeper is not. A bed's respawn point is checked by looking at the bed's block, which can be far
from where the player died.

## What we learned

- **Shutdown is a leave without the leave.** Players stay spawned while the server saves, so
  nothing that only runs when a player leaves has run. The chunk was saved with the bed taken and
  every later click answered `occupied`. The state has to be undone before the save, and because a
  crash skips that too, the code that reads the bit must check that its owner exists.
- **`None` from `block_at` means "not loaded", not "unchanged".** The respawn read it as "the bed is
  still there" and put players at beds removed long ago, without BDS's `tile.bed.notValid`. No test
  saw it, because every test died next to its bed.
- **Waiting does not need a blocked tick.** `world::ecs::request_column` loads one column in the
  background. The request stays queued and is looked at again each tick until the answer is known.

## How to apply

- For every block state set on behalf of a player or actor, ask what a clean stop, a crash and a
  chunk unload leave behind, and test the reload.
- Handle the unloaded case where the block is read. If the answer decides something the player
  sees, ask for the column and wait; handle an unreadable column on its own.
- Test block lookups at a distance: put the block in a chunk no player sees.
