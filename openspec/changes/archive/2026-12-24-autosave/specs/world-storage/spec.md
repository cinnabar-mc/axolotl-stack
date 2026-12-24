## ADDED Requirements

### Requirement: Changed data is saved while the server runs
Every `autosave.interval_seconds`, counted in ticks from the end of the last pass, the server SHALL run a save pass: every player and every loaded chunk with something to write, then the level data, then a provider checkpoint. What a finished pass wrote MUST survive the process being killed.

#### Scenario: Crash after a pass
- **WHEN** a block is placed, a chest is filled, a game rule is changed and a player selects another slot, a pass ends, and the server is dropped without a shutdown
- **THEN** a server opened on the same directory has all four

#### Scenario: Mobs that stood still
- **WHEN** a clean chunk holds the same mobs in the same state as when a pass last wrote it
- **THEN** it is not written again

Evidence: crates/unastar/src/server/autosave.rs (`Autosave`, `actors_fingerprint`), crates/unastar/src/storage/provider.rs (`WorldProvider::checkpoint`), crates/unastar/src/server/runtime.rs (`network_tick`), crates/unastar/src/server/autosave/tests.rs (`a_crash_after_an_autosave_loses_nothing_saved_by_it`, `a_chunk_whose_mobs_stood_still_is_not_written_again`), docs/decisions/0073-autosave-in-budgeted-passes.md

### Requirement: An autosave pass costs a tick a bounded amount
A tick SHALL copy at most `autosave.saves_per_tick` chunks and players for a pass. The writes MUST run in the background, at most 32 at once; with that many in flight the pass MUST wait, and the tick MUST NOT.

#### Scenario: Budget
- **WHEN** 40 chunks have something to write, the budget is 3 per tick and no write ends
- **THEN** no tick copies more than 3 and the pass waits at 32 writes in flight

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::save_batch`, `MAX_WRITES_IN_FLIGHT`), crates/unastar/src/server/autosave/tests.rs (`a_tick_copies_no_more_than_the_budget`)

### Requirement: Autosaving a chunk loses no edit and no mob
A chunk MUST NOT be written twice at once, and a change made after its copy was taken SHALL be written by a later pass. A chunk whose stored mobs are not in the world yet MUST NOT be written. When a chunk is written without a mob that walked into another chunk whose stored list does not name it, that chunk MUST be written next.

#### Scenario: Edit during a write
- **WHEN** a chunk is edited while its write is in flight
- **THEN** no second write of it starts, it is dirty when the write ends, and the next pass writes the edit

#### Scenario: Mob that crossed a border
- **WHEN** a pass writes a chunk without a mob that has walked into a chunk written before it came
- **THEN** the chunk the mob is in is the next one written

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::save_chunks`, `crossed_into`), crates/unastar/src/world/ecs/components.rs (`SaveInFlight`), crates/unastar/src/server/autosave/tests.rs (`an_edit_during_a_save_is_written_by_the_next_pass`, `a_mob_that_crossed_a_border_is_saved_where_it_went_next`, `stored_mobs_waiting_to_be_restored_are_not_deleted`)

### Requirement: A failed autosave write loses nothing
When an autosave write fails, the server SHALL keep what it was to write unsaved in memory and MUST write it again in a later pass; what storage held before MUST stay as it was. Each distinct cause MUST be logged as one error until a pass ends without a failure, which MUST be logged once.

#### Scenario: Storage refuses writes, then recovers
- **WHEN** two edited chunks fail with the same cause in three passes, and storage then accepts writes
- **THEN** both stay dirty, storage keeps their old columns, one error names the cause, and the next pass writes both

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::finished`, `Report`), crates/unastar/src/server/autosave/tests.rs (`a_failed_write_is_logged_once_kept_and_retried`)

### Requirement: Holding the save pauses the autosave
After `/save hold` the server SHALL run a pass that covers every change made before the hold, then MUST NOT autosave until `/save resume`. `/save query` MUST list the world's files only once such a pass ended without a failure. `/save resume` MUST start a pass at once. The hold does not stop the writes of unloading chunks and leaving players. The answers follow the BDS capture named in the `save` row of `docs/parity/commands.toml`.

#### Scenario: Hold, edit, resume
- **WHEN** a block is placed, the save is held, the files are ready, and another block is placed
- **THEN** storage has the first block, nothing is written for five intervals, and after the resume storage has the second

#### Scenario: Hold during a pass
- **WHEN** a chunk changes after the running pass copied it and the save is then held
- **THEN** the files are ready only after another pass wrote the change

Evidence: crates/unastar/src/command/exec/admin.rs (`run_save`, `SaveState`), crates/unastar/src/server/autosave.rs (`Autosave::follow_state`, `Autosave::end`), crates/unastar/src/server/autosave/tests.rs (`a_hold_saves_what_changed_then_blocks_writes_until_the_resume`, `a_hold_covers_a_change_the_running_pass_missed`)

### Requirement: Stop signals shut the server down cleanly
SIGTERM on Unix, and the ctrl-break, console close and system shutdown events on Windows, SHALL shut the server down as ctrl-c and `/stop` do. The shutdown MUST run once, whatever signals follow it.

#### Scenario: Stop signal
- **WHEN** the server process gets SIGTERM on Unix or ctrl-break on Windows
- **THEN** it saves everything once and exits with status 0

Evidence: crates/unastar/src/server/stop_signal.rs (`StopSignals`), crates/unastar/src/server/runtime.rs (`run`), crates/unastar/tests/stop_signals.rs (`a_stop_signal_saves_and_exits_cleanly`)

## MODIFIED Requirements

### Requirement: Dirty tracking decides what is saved
A chunk entity created from a loaded column SHALL start clean, and one created from generated terrain MUST start dirty. Block edits MUST mark the chunk dirty, and so MUST changes to its liquid layer and block entities. A chunk MUST be written only when it is dirty, holds mobs, or had actors stored with it earlier; after a successful write the chunk MUST be clean unless it changed after it was copied for that write.

#### Scenario: Loaded column is not rewritten
- **WHEN** a stored column is loaded and `save_all_chunks` runs with no edits
- **THEN** the chunk is not dirty, `save_all_chunks` reports 0 saved, and the stored column is unchanged

#### Scenario: Water in a block
- **WHEN** water is put into the liquid layer of a block in a clean chunk
- **THEN** the next save writes the chunk with the water

Evidence: crates/unastar/src/world/ecs/manager.rs (`chunk_entity_components`), crates/unastar/src/world/ecs/components.rs (`ChunkStateFlags::new_generated`), crates/unastar/src/entity/mob/persistence/mod.rs (`snapshot_chunks`, `mark_saved`), crates/unastar/src/server/game/blocks.rs (`store_layer`), crates/unastar/src/server/autosave/tests.rs (`water_put_into_a_block_is_saved`), crates/unastar/tests/persistence.rs (`async_stored_chunks_survive_save_cycle_for_both_providers`, `synchronous_world_extension_does_not_replace_stored_column`)

### Requirement: Chunks are saved on unload
A chunk whose unload grace period expires SHALL be written in the background, if it has something to write, and removed from the world, both with the mobs standing in it; its column MUST NOT be read again until the write has finished. If the write fails, the column MUST come back with its edits and mobs, dirty, and its unload MUST be retried after a backoff. Unloading MUST pause while 64 writes are in flight. A chunk an autosave is writing MUST NOT unload before that write ends.

#### Scenario: Failed save before unload
- **WHEN** a chunk's write before unload fails
- **THEN** the chunk is loaded again at the same position with its edits and its mobs, dirty, and the unload is retried after the grace period doubled per failure in a row, capped at 64 grace periods

#### Scenario: Held chunks are summarised
- **WHEN** chunks are held in memory because their saves keep failing
- **THEN** one summary `N chunks held in memory awaiting save` is logged when the first is held and then at most every 30 s (600 ticks), as a warning below 64 held chunks and an error from 64; the per-chunk line is only at debug

#### Scenario: Unload saves mobs with the chunk
- **WHEN** a chunk holding a cow unloads and is later loaded again
- **THEN** the cow is gone from the world after unload and restored on reload

#### Scenario: Restart round trip
- **WHEN** cows are saved through LevelDB and the server is rebuilt on the same directory
- **THEN** the cows load back with their saved state

#### Scenario: Shutdown with writes in flight
- **WHEN** the server shuts down while unload writes are in flight
- **THEN** "Shutdown saves everything, then closes storage" first waits for them, and saves again any column whose write failed

#### Scenario: Unload during an autosave
- **WHEN** a chunk's grace period runs out while an autosave writes it, and that write fails
- **THEN** the chunk is still loaded and dirty when the write ends, and then unloads with a write of its own

Evidence: crates/unastar/src/world/ecs/systems.rs (`process_chunk_unloads`, `HeldChunkReport`, `MAX_SAVES_IN_FLIGHT`, test `held_chunk_summary_is_rate_limited`), crates/unastar/src/world/ecs/streaming.rs (`ColumnLoads::start_save`, `HeldColumn`), crates/unastar/src/world/ecs/manager.rs (`restore_held_columns`), crates/unastar/src/world/ecs/components.rs (`ChunkPendingUnload::after_failed_save`, test `failed_unload_saves_back_off_exponentially_up_to_the_cap`), crates/unastar/src/entity/mob/persistence/tests.rs (`unloading_saves_and_removes_the_cow_and_reloading_restores_it`, `cows_round_trip_through_leveldb_across_a_restart`, `a_dead_cow_is_deleted_from_storage_on_the_next_save`, `unknown_stored_actors_are_kept_and_written_back`, `a_chunk_whose_unload_save_fails_stays_loaded_with_its_edits`, `a_held_chunk_backs_off_between_save_attempts`), crates/unastar/src/world/ecs/components.rs (`SaveInFlight`), crates/unastar/src/server/autosave/tests.rs (`a_chunk_being_saved_unloads_only_after_the_write`)

### Requirement: Shutdown saves everything, then closes storage
On shutdown or `/stop`, after plugins have seen every online player quit and `on-unload` has run, the server SHALL wait for autosave writes in flight, restore stored mobs not yet in the world, save all players, then every loaded chunk that has something to write, then the level data, then close the world provider and then the player provider. Shutdown MUST return an error, so the process exits non-zero, when any player save, chunk save, level data save or provider close fails.

#### Scenario: Shutdown order
- **WHEN** a server with recording world and player providers shuts down
- **THEN** the calls are player save, chunk save, world close, player close, in that order, and the result is clean

#### Scenario: Failed saves make shutdown unclean
- **WHEN** both providers refuse every save at shutdown but close cleanly
- **THEN** `StorageShutdown` reports 1 player and 1 chunk failed, `is_clean()` is false, and `shutdown` returns an error naming both counts

#### Scenario: Level data after the chunks
- **WHEN** the server shuts down
- **THEN** the level data is written after the chunks, so every saved mob has the unique id its scores are stored under

#### Scenario: Mobs still waiting for their chunk
- **WHEN** the server stops while a loaded chunk's stored mobs are not in the world yet
- **THEN** storage still lists them after the last save

Evidence: crates/unastar/src/server/runtime.rs (`shutdown`), crates/unastar/src/server/game/mod.rs (`save_and_close_storage`, `SaveCounts`, `StorageShutdown::is_clean`, `save_all_players`, `save_all_chunks`, tests `shutdown_saves_players_then_chunks_then_closes_storage`, `failed_shutdown_saves_make_the_shutdown_unclean`), crates/unastar/src/server/autosave.rs (`before_final_save`, test `stored_mobs_waiting_to_be_restored_are_not_deleted`)

### Requirement: Player saves use one snapshot on disconnect and shutdown
A player SHALL be saved on disconnect when `players.save_on_disconnect` is true, and every connected player MUST be saved by each autosave pass and on shutdown, all with the same `PlayerData` snapshot. An older autosave copy MUST NOT land after the save on disconnect. When `players.save_previous_position` is true the save MUST also write `<players.data_dir>/<uuid>.toml` with the dimension and position used by spawn rules. A save is reported successful only if every configured store succeeds.

#### Scenario: Last position file
- **WHEN** a player at (33.25, 75, -8.5) with yaw 123 and pitch -12 is saved
- **THEN** both the LevelDB record and the per-player TOML hold that position and rotation

#### Scenario: Leaving during an autosave
- **WHEN** a player leaves while an autosave is still writing an older copy of it
- **THEN** storage keeps the state it left with

Evidence: crates/unastar/src/server/game/mod.rs (`save_player`, `save_all_players`, `save_player_record`), crates/unastar/src/server/runtime.rs (`network_tick`, `shutdown`), crates/unastar/src/config/mod.rs (`PlayerDataStore`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`), crates/unastar/src/entity/player_life/tests/respawn.rs, crates/unastar/src/server/autosave/tests.rs (`a_leaving_players_last_state_is_what_storage_keeps`)

### Requirement: Removed areas and structures are deleted
A save SHALL write one record per ticking area and per `disk` structure and MUST delete the records of areas and structures it loaded or wrote that no longer exist. When a save fails, the next one MUST delete them. `memory` structures MUST NOT be saved.

#### Scenario: Remove and delete
- **WHEN** two areas and two `disk` structures are saved, then one area is removed and one structure deleted, and the level data is saved again
- **THEN** one area record and one structure record remain

#### Scenario: The save that deletes fails
- **WHEN** an area is removed and the save that would delete its record fails
- **THEN** the next save deletes the record

Evidence: crates/unastar/src/world/level_data.rs (`capture`, `restore_deletes`), crates/unastar/src/world/level_data/tests.rs (`removed_areas_and_structures_are_deleted_and_memory_saves_are_not_kept`, `records_a_failed_save_was_to_delete_are_deleted_by_the_next`)
