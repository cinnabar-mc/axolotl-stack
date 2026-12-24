# Design: save the world while the server runs

The choice between the options (a budgeted pass, a pause, a second process, a log of edits), the interval
and the budget are in [decision 0073](../../../../docs/decisions/0073-autosave-in-budgeted-passes.md). This
file records how the pieces fit.

- **Where it runs.** `network_tick` calls it after the game tick and the plugins and before leaving players
  are saved, so a copy never sees half of a tick's changes.
- **Dirty flag.** Cleared with the copy; a failed write sets it again. Clearing it when the write ends would
  drop an edit made in between.
- **`SaveInFlight`.** A component on the chunk entity. Unloading skips such a chunk, so there is one writer
  per column and a failed write always finds its chunk. The existing unload path hands the column back
  instead, because its entity is already gone.
- **Order.** Players and chunks, then level data (saved mobs need their unique ids for the scoreboard),
  then `WorldProvider::checkpoint`. LevelDB needs none, and its `flush` compacts the whole database;
  BlazeDB must write its index, or a restart does not find the new columns.
- **Hold.** `SaveState::Saving` until a pass that started after the hold ended without a failure, then
  `SaveState::Held`.
