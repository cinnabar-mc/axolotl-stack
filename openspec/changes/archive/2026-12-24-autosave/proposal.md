# Proposal: save the world while the server runs

## Why

The server wrote a chunk when it unloaded, a player when it left, and the rest when it shut down on
ctrl-c. A crash, a kill or a SIGTERM lost every build and item since then.

Prior work: the background unload writes and their lesson
([docs/solutions/storage/background-unload-saves-must-hand-the-column-back.md](../../../../docs/solutions/storage/background-unload-saves-must-hand-the-column-back.md)),
the `world-storage` spec ("There is no periodic autosave"), the `save` answers in the committed operator
command capture. No quirk covers when BDS saves.

## What Changes

- Save passes in the background, a bounded number of copies per tick
  ([decision 0073](../../../../docs/decisions/0073-autosave-in-budgeted-passes.md)).
- SIGTERM and the Windows console close, shutdown and ctrl-break events shut down as ctrl-c does.
- `/save hold` writes what changed, then pauses the autosave until `/save resume`.
- `[autosave]` in `unastar.toml`.
- Fixed on the way: water put into a block's liquid layer did not mark its chunk for saving; a save made
  while a chunk's stored mobs were still waiting to be restored deleted them; the BlazeDB index and the
  last-position files were not replaced in one step.

Out of scope: pausing the writes of unloading chunks and leaving players during a hold, and measuring when
BDS saves.

## Impact

- `crates/unastar`: `server/autosave.rs`, `server/stop_signal.rs`, `server/runtime.rs`, `/save`, the
  configuration, one new `WorldProvider` method with a default.
- Specs: `world-storage`, `server-config`.

### Parity rows

- systems `world.persistence`: stays partial; the interval and the budget are listed as provisional.
- commands `save`: stays partial; the hold now pauses the autosave.
