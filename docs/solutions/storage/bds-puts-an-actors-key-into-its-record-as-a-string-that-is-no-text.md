---
title: BDS puts an actor's storage key into its record as an NBT string that is no text
area: storage
tags: [LevelDB, actorprefix, digp, UniqueID, NBT, UTF-8, villagers, BDS worlds]
date: 2026-12-25
origin: fix(storage) fix/actors-of-bds, found by the two-way village test
status: current
---

## Context

Of a world of ours that BDS had open for ten seconds, all eleven villagers and the golem were gone for us.
Every test had passed: the worlds recorded before had few actors.

## What we learned

- **The eight bytes are a counter, high byte first.** They are text as long as each is under 128, so the
  first 127 actors of a session can be read and about every second one after them cannot. A world with a
  few mobs shows nothing. Test with counters on both sides of 127.
- **A strict NBT reader refuses the whole record**, and the actor stays on disk, listed and not in the game.
  Nothing was lost, but whoever asks for it by its unique ID (a village for its dwellers) took it for gone.
- **Leave out exactly that field** (`item::nbt::without_storage_keys`) before the reader sees it, and let all
  other bytes that are no text go on failing: the record is then kept as it is. Replacing bad bytes would
  write a changed string back.
- **The list of a chunk names keys, not IDs.** Take an actor's ID from its record. The key read as a number
  is another number, and comparing the two never fails loudly.
- **Two servers with two keys double what they touch.** BDS left 42 records of ours behind in one world.
  A record under another key goes in the same write that brings the right one: earlier, a stop loses the
  actor; later, a stop leaves it twice when it changed its chunk. Another chunk's list may still name the old
  key then: a listed key without a record is read as a former one before it is given up.

## Evidence

`crates/unastar/src/entity/mob/persistence/testdata/bds-1.26.51-stored-actors.json` and
`a_village_bds_saved_comes_and_goes_whole`.
