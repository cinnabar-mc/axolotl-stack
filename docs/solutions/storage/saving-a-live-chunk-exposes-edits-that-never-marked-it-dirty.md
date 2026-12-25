---
title: Saving a chunk that stays loaded exposes what the old save points hid
area: storage
tags: [autosave, dirty-flag, persistence, blazedb, leveldb, signals]
date: 2026-12-24
origin: openspec/changes/archive/2026-12-24-autosave
status: current
---

## Context

Until the autosave, a chunk was written only when it left the world or the server stopped. Writing a chunk
that stays loaded, and going on afterwards, broke assumptions that had held by accident.

## What we learned

- **A generated chunk used to stay dirty until its last save**, so an edit that forgot to mark it was saved
  anyway. The first autosave clears the flag, and such an edit is lost. Before clearing a flag earlier, check
  every place that changes the data. Here that was every `ChunkData` mutation outside tests; the liquid layer
  (`blocks::store_layer`) was the one that marked nothing.
- **Clear the flag with the copy, not when the write ends.** Otherwise an edit made in between is cleared too.
- **"Actors stored but not in the world" does not mean dead.** A loaded chunk's mobs are restored within a time
  budget, so for some ticks they are in neither place. And a mob that walked into another chunk leaves the world
  when that one unloads, while the chunk that stays still lists it. Both were taken for dead and their records
  deleted. Record deaths (`ActorIds`) and delete nothing else: a case nobody thought of then leaves a useless
  record behind, not a lost mob. A test storage that ignores deletions hides all of this.
- **One record, two writers.** A mob's record is written with whatever chunk it is in, so its older copy can
  still be in flight when the chunk it walked into is written. Waiting per chunk is not enough.
- **Sorting work behind other work does not take it off the clock.** Untouched generated chunks at the end of a
  pass still delay the next one. They have to be outside the pass.
- **A retry needs the deletions too.** Capturing the level data forgets the records it is about to delete. That
  was harmless while a failed save ended the process.
- **`flush` does not mean the same in both providers.** On LevelDB it compacts the whole database, and a
  finished write already survives a kill. On BlazeDB, a restart does not find new columns until the index is
  written. Hence `WorldProvider::checkpoint`.
- **On Windows a signal without a listener ends the process.** tokio's listener stops listening when its future
  is dropped, so a second ctrl-c during the last save killed it. Keep the listeners until the shutdown ends.

## Where it lives

`crates/unastar/src/server/autosave.rs`, `crates/unastar/src/entity/mob/persistence/mod.rs` (`ActorIds`),
`crates/unastar/src/server/stop_signal.rs`,
`crates/unastar/src/storage/provider.rs` (`checkpoint`), `crates/unastar/src/world/level_data.rs`
(`restore_deletes`).
