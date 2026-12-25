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
- **Equal state is not equal bytes.** Comparing a mob's encoded NBT never found one unchanged: `zuri_nbt` writes
  a compound in hash-map order, which differs from map to map. Write sorted (`item::nbt::write_sorted`). The
  ECS is no better: adding a component to one chunk's mobs reorders the others in a query. Test such a skip by
  counting writes over several rounds, with a change elsewhere in between.
- **An item has two sides.** Chunks were copied again with the players when a block changed, but not when a mob
  took an item, wore a saddle or died and dropped its loot. Whatever moves an item has to mark the other side as
  changed too. What a mob holds is found by change detection; the rest marks it where it happens (`Exchanged`).
- **A new kind of saved actor needs every query.** Leash knots were saved with their chunk, but a chunk with only
  a knot did not count as unsaved. One type alias (`Savable`) now names what is saved.
- **Every write without the players is a tear.** Once dropped items were saved, three writes besides the pass had
  one side of a throw only: a chunk that unloads, a generated chunk "nobody touched" (a thrown item touches no
  block), and a copy still under way when the item was picked up. List every caller of the chunk write, not only
  the pass, and let a random test throw and pick up between all of them.
- **"New" is easier to see than "changed".** An actor that has no saved id yet was never copied, so its chunk has
  to be. That needs no hook in the thirty places that drop an item.
- **Look into saved worlds before asking for a measurement.** Worlds kept from other BDS sweeps held items, orbs,
  pearls and arrows, stuck and in flight: `tools/bds-sweep/leveldb_read.py` lists them without opening the
  database for writing. A record also says what BDS does not keep.
- **A timer is not an edit.** A burning furnace marked its chunk dirty on every tick, so every pass wrote it.
  Save a running time in coarse steps, and at once only with what a reload must not lose.
- **A rename is not a sync.** Writing a temporary file and renaming it survives a kill. After a power cut the
  new name can point to an empty file, so sync the file first, and treat an empty index as damaged and not as
  an empty world.
- **A final save is cut short somewhere.** Put the unbounded part last, and write what must agree (changed
  chunks and players) without anything in between.
- **No writes does not mean no changes.** LevelDB merges and deletes files in the background, also because of
  reads, long after the last write returned. An in-memory test storage cannot show that: test a promise about
  files with the real database, and with a control that shows the work was due.
- **On Windows an open file is not what it seems.** Its length in a directory listing can be old (0 for a log of
  100 KB); ask for the file's own metadata. And LevelDB opened its log so that nobody else could read it.
- **LevelDB does not get over a failed append.** It returns to normal, but its next start drops what followed.
- **On Windows a signal without a listener ends the process.** tokio's listener stops listening when its future
  is dropped, so a second ctrl-c during the last save killed it. Keep the listeners until the shutdown ends.

## Where it lives

`crates/unastar/src/server/autosave.rs` (`wait_for_pass`), `crates/unastar/src/entity/mob/persistence/mod.rs`
(`ActorIds`, `note_exchanges`),
`crates/unastar/src/server/stop_signal.rs`,
`crates/unastar/src/storage/provider.rs` (`checkpoint`), `crates/unastar/src/world/level_data.rs`
(`restore_deletes`).
