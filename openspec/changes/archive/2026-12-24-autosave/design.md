# Design: save the world while the server runs

The choice between the options (a budgeted pass, a pause, a second process, a log of edits), the interval
and the budget are in [decision 0073](../../../../docs/decisions/0073-autosave-in-budgeted-passes.md). This
file records how the pieces fit.

- **Where it runs.** `network_tick` calls it after the game tick and the plugins and before leaving players
  are saved, so a copy never sees half of a tick's changes.
- **Dirty flag.** Cleared with the copy; a failed write sets it again. Clearing it when the write ends would
  drop an edit made in between.
- **`SaveInFlight`.** A component on the chunk entity and on the mobs copied with it. Unloading skips such a
  chunk, and the chunk such a mob is in now, so there is one writer per record and a failed write always
  finds its chunk. The existing unload path hands the column back
  instead, because its entity is already gone.
- **Which actor records to delete.** `ActorIds` records the mobs that died or despawned, and only those are
  deleted. Taking every listed mob that is not in the world for dead deletes the ones that were unloaded
  with another chunk; remembering those instead would delete whatever the list of exceptions misses.
- **Closing tick.** Players are copied only here, together with the chunks that changed during the pass.
  Their writes queue behind the limit of 32.
- **Generated chunks.** `ChunkFlags::UNTOUCHED` tells them from edited ones. They are written between
  passes: only sorting them behind the edits would still make the next pass wait for all of them. A hold
  lets them unload unwritten.
- **Final save.** Changed chunks, a checkpoint, players, level data, chunks with mobs, untouched chunks. Mobs
  get their unique ids first, so the level data need not wait for their chunks.
- **Order.** Chunks, then players with the chunks changed meanwhile, then level data (saved mobs need their unique ids for the scoreboard),
  then `WorldProvider::checkpoint`. LevelDB needs none, and its `flush` compacts the whole database;
  BlazeDB must write its index, or a restart does not find the new columns.
- **Hold.** `SaveState::Saving` until the unload writes in flight ended and a pass that started after them
  ended without a failure, then `SaveState::Held`. `UnloadWritesPaused` stops new unload writes until the
  resume.
