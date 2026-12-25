## ADDED Requirements

### Requirement: Changed data is saved while the server runs
Every `autosave.interval_seconds`, counted in ticks from the end of the last pass, the server SHALL run a save pass: every loaded chunk that changed, then every one holding mobs or with stored actors, then every player, then the level data, then a provider checkpoint. What a finished pass wrote MUST survive the process being killed.

#### Scenario: Crash after a pass
- **WHEN** a block is placed, a chest is filled, a game rule is changed and a player selects another slot, a pass ends, and the server is dropped without a shutdown
- **THEN** a server opened on the same directory has all four

#### Scenario: Mobs that stood still
- **WHEN** a clean chunk holds the same mobs in the same state as when a pass last wrote it
- **THEN** it is not written again, also when the mobs of another chunk were

#### Scenario: Level records that did not change
- **WHEN** the level data is saved again and only the clock moved
- **THEN** `level.dat` and the `WorldClocks` record are written, and no other level record

#### Scenario: BlazeDB
- **WHEN** a pass ends on BlazeDB and the server is dropped without a shutdown, with its index file or with an empty one
- **THEN** a server opened on the same directory finds the columns the pass wrote

Evidence: crates/unastar/src/server/autosave.rs (`Autosave`, `actors_fingerprint`), crates/unastar/src/storage/provider.rs (`WorldProvider::checkpoint`), crates/unastar/src/server/runtime.rs (`network_tick`), crates/unastar/src/server/autosave/tests.rs (`a_crash_after_an_autosave_loses_nothing_saved_by_it`, `a_crash_after_an_autosave_loses_nothing_on_blazedb`, `a_chunk_whose_mobs_stood_still_is_not_written_again`), crates/unastar/src/entity/mob/persistence/tests.rs (`a_mob_that_did_not_change_is_encoded_to_the_same_bytes`), crates/unastar/src/world/level_data/tests.rs (`records_that_did_not_change_are_not_written_again`), docs/decisions/0073-autosave-in-budgeted-passes.md

### Requirement: Untouched generated chunks do not delay a pass
A generated chunk that nothing changed and that holds no mobs SHALL NOT be part of a pass, because a crash loses no work with it: the same terrain is generated again. Such chunks MUST be written between passes, with the same budget per tick.

#### Scenario: Freshly generated terrain
- **WHEN** 60 generated chunks and one edited chunk are loaded and the budget is 1 per tick
- **THEN** the first pass writes only the edited one, the others follow, and an edit made meanwhile is written by the next pass, one interval later

Evidence: crates/unastar/src/world/ecs/components.rs (`ChunkFlags::UNTOUCHED`), crates/unastar/src/server/autosave.rs (`Autosave::save_untouched`), crates/unastar/src/server/autosave/tests.rs (`generated_chunks_nobody_touched_are_saved_after_the_edits`)

### Requirement: A finished pass stores players and chunks of one tick
A pass SHALL end its copying with a closing tick, which copies every player and every chunk that changed since the pass copied it, after all earlier writes of the pass ended. An item that moved between a player and a container during the pass MUST then be stored in exactly one of them, unless the bound on the closing tick left the container's chunk out.

#### Scenario: Item moved during a pass
- **WHEN** a player takes diamonds from a chest, or puts them into one, at any tick of a pass
- **THEN** after the pass storage holds them once, in the chest or with the player

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::close`), crates/unastar/src/server/autosave/tests.rs (`an_item_moved_during_a_pass_is_stored_once`)

### Requirement: The closing tick is bounded
The closing tick SHALL copy at most 64 changed chunks, plus the chunks their mobs walked into. While more changed, the pass MUST copy them within the budget first, up to 8 times, and after that it closes without the rest.

#### Scenario: More chunks change than one tick may copy
- **WHEN** 70 chunks change on every tick
- **THEN** the pass ends, and no tick copied more than 64 of them

Evidence: crates/unastar/src/server/autosave.rs (`MAX_CLOSING_CHUNKS`, `MAX_CATCH_UPS`), crates/unastar/src/server/autosave/tests.rs (`the_closing_tick_of_a_pass_is_bounded`)

### Requirement: An autosave pass costs a tick a bounded amount
A tick SHALL copy at most `autosave.saves_per_tick` chunks, except for a pass's closing tick. The writes MUST run in the background, at most 32 at once; with that many in flight the pass MUST wait, and the tick MUST NOT.

#### Scenario: Budget
- **WHEN** 40 chunks have something to write, the budget is 3 per tick and no write ends
- **THEN** no tick copies more than 3 and the pass waits at 32 writes in flight

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::save_batch`, `Autosave::run_queued`, `MAX_WRITES_IN_FLIGHT`), crates/unastar/src/server/autosave/tests.rs (`a_tick_copies_no_more_than_the_budget`)

### Requirement: Autosaving a chunk loses no edit and no mob
A chunk MUST NOT be written twice at once, and a change made after its copy was taken SHALL be written later in the pass or by a later one. A chunk whose stored mobs are not in the world yet MUST be written with them as they were stored. When a chunk is written without a mob that walked into another chunk whose stored list does not name it, that chunk MUST be written next.

#### Scenario: Edit during a write
- **WHEN** a chunk is edited while its write is in flight
- **THEN** no second write of it starts and it stays dirty until the write ends, and then the edit is written

#### Scenario: Mob that crossed a border
- **WHEN** a pass writes a chunk without a mob that has walked into a chunk written before it came
- **THEN** the chunk the mob is in is the next one written

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::save_chunks`, `crossed_into`), crates/unastar/src/world/ecs/components.rs (`SaveInFlight`), crates/unastar/src/server/autosave/tests.rs (`an_edit_during_a_save_is_written_after_it`, `a_mob_that_crossed_a_border_is_saved_where_it_went_next`, `stored_mobs_waiting_to_be_restored_are_not_deleted`)

### Requirement: An older copy of a mob never lands last
A chunk holding a mob whose copy is still being written with another chunk SHALL neither be written nor unload before that write ends.

#### Scenario: Mob that crossed a border during a write
- **WHEN** a mob walks into another chunk while the write of the chunk it was in is in flight, and that other chunk's grace period runs out
- **THEN** the other chunk unloads only after that write, and the mob loads again where it went

Evidence: crates/unastar/src/entity/mob/persistence/mod.rs (`chunks_awaiting_mob_writes`), crates/unastar/src/world/ecs/systems.rs (`process_chunk_unloads`), crates/unastar/src/server/autosave/tests.rs (`a_mob_is_written_again_only_after_its_older_copy`)

### Requirement: A failed autosave write loses nothing
When an autosave write fails, the server SHALL keep what it was to write unsaved in memory and MUST write it again in a later pass; what storage held before MUST stay as it was. Each distinct cause MUST be logged as one error until a pass ends without a failure, which MUST be logged once.

#### Scenario: Storage refuses writes, then recovers
- **WHEN** two edited chunks fail with the same cause in three passes, and storage then accepts writes
- **THEN** both stay dirty, storage keeps their old columns, one error names the cause, and the next pass writes both

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::finished`, `Report`), crates/unastar/src/server/autosave/tests.rs (`a_failed_write_is_logged_once_kept_and_retried`)

### Requirement: Holding the save pauses the autosave
After `/save hold` the server SHALL run a pass that covers every change made before the hold, then MUST NOT autosave until `/save resume`. `/save query` MUST list the world's files only once such a pass ended without a failure. `/save resume` MUST start a pass at once. Untouched generated chunks are not a change. The answers follow the BDS capture named in the `save` row of `docs/parity/commands.toml`.

#### Scenario: Hold, edit, resume
- **WHEN** a block is placed, the save is held, the files are ready, and another block is placed
- **THEN** storage has the first block, nothing is written for five intervals, and after the resume storage has the second

#### Scenario: Hold during a pass
- **WHEN** a chunk changes after the running pass copied it and the save is then held
- **THEN** the files are ready only after another pass wrote the change

Evidence: crates/unastar/src/command/exec/admin.rs (`run_save`, `SaveState`), crates/unastar/src/server/autosave.rs (`Autosave::follow_state`, `Autosave::end`), crates/unastar/src/server/autosave/tests.rs (`a_hold_saves_what_changed_then_blocks_writes_until_the_resume`, `a_hold_covers_a_change_the_running_pass_missed`)

### Requirement: Nothing writes to the world's files during a hold
From `/save hold` to `/save resume` a chunk that changed or that has mobs or stored actors SHALL stay loaded. A generated chunk nobody touched MUST unload without a write. The hold's pass MUST wait for the unload writes in flight. Players who leave are still saved, to the player database, which is not among the world's files.

#### Scenario: Hold during an unload write
- **WHEN** the save is held while an unloaded chunk is being written
- **THEN** the files are not ready before that write ended

#### Scenario: Chunks that unload during a hold
- **WHEN** the grace periods of a clean and of an edited chunk run out during a hold
- **THEN** the clean one unloads, the edited one stays loaded and unloads after the resume, and nothing is written in between

#### Scenario: Exploring during a hold
- **WHEN** the grace periods of 20 untouched generated chunks and of an edited one run out during a hold that may keep 2 chunks waiting
- **THEN** the 20 unload unwritten, only the edited one waits, and the hold lasts

Evidence: crates/unastar/src/world/ecs/systems.rs (`UnloadWritesPaused`), crates/unastar/src/world/ecs/streaming.rs (`ColumnLoads::unloads_settled`), crates/unastar/src/server/autosave/tests.rs (`a_hold_waits_for_unload_writes_and_then_stops_them`, `generated_chunks_nobody_touched_unload_during_a_hold_without_a_write`)

### Requirement: A hold keeps the database's files still
The files of a hold SHALL count as ready only once the world provider's background work ended and none can start, whether for a write or a read. A resume, a hold that ends by itself, a hold that fails and the final save MUST each let that work go on again. `/save query` MUST list the current length of each file. A process on the same machine MUST be able to read every listed file but the database's lock.

#### Scenario: Players load chunks during a hold
- **WHEN** 64 stored columns are loaded three times during a hold of a LevelDB world in which that makes a merge due
- **THEN** its files keep their names, lengths and contents, and the merge follows once the files are released

#### Scenario: Stop during a hold
- **WHEN** the server stops while the files are held
- **THEN** it saves everything and closes the database without waiting for a resume

Evidence: crates/unastar/src/storage/provider.rs (`WorldProvider::hold_files`), crates/unastar/src/server/autosave.rs (`Autosave::hold_files`, `Autosave::release_files`, `before_final_save`), deps/bleveldb/src/tests/suspend.rs, crates/unastar/src/storage/leveldb_world.rs (test `loading_chunks_changes_no_file_while_they_are_held`), crates/unastar/src/server/autosave/tests.rs (`every_way_out_of_a_hold_releases_the_files`, `a_leveldb_world_does_not_change_on_disk_during_a_hold`)

### Requirement: LevelDB recovers from a failed write
After a write to a LevelDB database failed, the server SHALL open the database again before the next write, and MUST NOT report a write as done that the next start would drop. While the disk has no room for that, writes MUST fail and reads MUST go on. This holds for the world and for the player database.

#### Scenario: Full disk
- **WHEN** LevelDB cannot create its next table or log, writes fail, and there is room again
- **THEN** writes succeed without a restart, and every write that was reported as done is there, also after a kill

Evidence: crates/unastar/src/storage/leveldb.rs (`Database`, tests `a_failed_compaction_does_not_end_all_writes`, `a_failed_log_is_followed_by_a_new_one`, `a_held_database_takes_writes_but_no_compaction`)

### Requirement: A forgotten hold is reported and bounded
While a hold lasts, a warning SHALL be logged every 5 minutes. When 4096 chunks wait to unload because of it, chunks in which mobs spawned or a random tick changed a block included, the hold MUST end by itself with an error in the log; `/save query` and `/save resume` then answer as when nothing is held.

#### Scenario: Forgotten hold
- **WHEN** nobody resumes a hold
- **THEN** a warning says every 5 minutes how long it lasts, and the hold ends before the waiting chunks exceed the limit

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::watch_hold`, `MAX_WAITING_CHUNKS`), crates/unastar/src/server/autosave/tests.rs (`a_forgotten_hold_is_reported_and_ends_before_memory_does`)

### Requirement: Stop signals shut the server down cleanly
SIGTERM and SIGHUP on Unix, and the ctrl-break, console close and system shutdown events on Windows, SHALL shut the server down as ctrl-c and `/stop` do. The shutdown MUST run once, whatever signals follow it. The server MUST listen for them before it accepts players and reports that it is ready. On Linux a server started with SIGHUP ignored (`nohup`) MUST keep ignoring it.

#### Scenario: Stop signal
- **WHEN** the server process gets SIGTERM or SIGHUP on Unix, or ctrl-break on Windows
- **THEN** it saves everything once and exits with status 0

Evidence: crates/unastar/src/server/stop_signal.rs (`StopSignals`, test `nohup_is_seen_in_the_ignored_signals`), crates/unastar/src/server/runtime.rs (`run`), crates/unastar/tests/stop_signals.rs (`a_stop_signal_saves_and_exits_cleanly`)

### Requirement: Only a dead actor's record is deleted
Saving a chunk SHALL delete the record of an actor it listed before only when that actor was killed or despawned. The record of an actor that only left the chunk MUST be kept, also when the actor is not in the world.

#### Scenario: Removed actors are deleted
- **WHEN** a column listing actors `-4294967295` and `7` is saved again with only `7` and `removed_actors = [-4294967295]`
- **THEN** the digest lists only `7` and the `actorprefix` record of `-4294967295` is gone

#### Scenario: Mob unloaded with another chunk
- **WHEN** a cow saved in chunk A walks into chunk B, B unloads with it, and A is saved after that
- **THEN** A no longer lists the cow, its record is kept, and it is back in the world when B loads

#### Scenario: Any order of walks, deaths, saves and unloads
- **WHEN** cows walk between chunks and die while chunks unload and load, writes stall and fail, and the server restarts
- **THEN** after every step the cows in the world and in the stored unloaded chunks are exactly the ones that did not die

#### Scenario: Crash at any moment
- **WHEN** the server is killed instead, also during a pass or its final save
- **THEN** no cow is there twice, every cow that did not walk since the last finished pass began is there, and none that had died by then is back

Evidence: crates/unastar/src/entity/mob/persistence/mod.rs (`ActorIds`, `unload_mob`, `snapshot_chunks`), crates/unastar/src/storage/leveldb_world.rs (test `actors_are_stored_under_a_chunk_digest_and_removed_records_are_deleted`), crates/unastar/src/server/autosave/tests.rs (`a_mob_unloaded_with_another_chunk_keeps_its_record`, `mobs_survive_every_order_of_walks_saves_and_unloads`)

### Requirement: The final save leaves the least harm when it is cut short
The final save SHALL write every loaded chunk that changed, then all players, then the level data, then the other chunks that hold mobs or list stored actors, then the generated chunks nobody touched. The changed chunks MUST survive a kill before the first player is written. A chunk a mob walked into MUST be written before the chunk that listed the mob.

#### Scenario: Shutdown order
- **WHEN** a server with recording providers shuts down with an edited chunk, a chunk a cow walked into from there, a chunk with another cow, two untouched generated chunks and a player
- **THEN** it writes the chunk the cow is in, the edited one, a checkpoint, the player, the level data, the other cow's chunk, a checkpoint and the untouched chunks, closes the world and then the players, and the result is clean

#### Scenario: Level data before the mobs' chunks
- **WHEN** the server shuts down with a scored mob that was never saved
- **THEN** the level data has its score under the unique id the mob is then saved with

Evidence: crates/unastar/src/server/game/mod.rs (`save_and_close_storage`, `save_chunks`, test `the_final_save_writes_what_a_kill_must_not_tear_apart_first`), crates/unastar/src/entity/mob/persistence/mod.rs (`assign_unique_ids`), docs/decisions/0073-autosave-in-budgeted-passes.md

### Requirement: A damaged BlazeDB index loses no column
The BlazeDB index file SHALL carry a checksum and MUST be on disk before it replaces the old one. When it is empty, damaged or names something that is no entry, the index MUST be made again from the data file, so that no stored column is generated anew. On opening, whole entries behind the indexed ones MUST be found, and the unfinished rest of a killed write MUST be cut off.

#### Scenario: Oversized index entry
- **WHEN** the index names an entry larger than the data file
- **THEN** the index is made again from the data file before any read buffer is allocated, and the column loads

#### Scenario: Damaged index
- **WHEN** the index file is empty, cut short at any length or full of zeros
- **THEN** every column of the data file loads

#### Scenario: Killed between two flushes
- **WHEN** the data file ends with one whole entry the index does not name and half of another
- **THEN** the whole one loads and the half is cut off

Evidence: crates/unastar/src/storage/blazedb.rs (`load_index`, `scan_entries`, `save_index`, tests `an_oversized_index_entry_is_replaced_before_read_allocation`, `a_damaged_index_is_made_again_from_the_data_file`, `writes_after_the_last_flush_are_found_and_an_unfinished_one_is_cut_off`, `a_flush_without_writes_does_not_write_the_index_again`), crates/unastar/src/storage/level/mod.rs (`replace_file`)

## MODIFIED Requirements

### Requirement: Dirty tracking decides what is saved
A chunk entity created from a loaded column SHALL start clean, and one created from generated terrain MUST start dirty. Block edits MUST mark the chunk dirty, and so MUST changes to its liquid layer and block entities. A chunk MUST be written only when it is dirty, holds mobs, or had actors stored with it earlier; after a successful write the chunk MUST be clean unless it changed after it was copied for that write.

#### Scenario: Loaded column is not rewritten
- **WHEN** a stored column is loaded and `save_all_chunks` runs with no edits
- **THEN** the chunk is not dirty, `save_all_chunks` reports 0 saved, and the stored column is unchanged

#### Scenario: Water in a block
- **WHEN** water is put into the liquid layer of a block in a clean chunk
- **THEN** the next save writes the chunk with the water

#### Scenario: Burning furnace
- **WHEN** a furnace smelts two items in 400 ticks
- **THEN** its chunk is marked dirty 7 times: when it is lit, with each finished item and every 80 ticks of burn time; what is saved is never 80 ticks behind

Evidence: crates/unastar/src/world/ecs/manager.rs (`chunk_entity_components`), crates/unastar/src/world/ecs/components.rs (`ChunkStateFlags::new_generated`), crates/unastar/src/entity/mob/persistence/mod.rs (`snapshot_chunks`, `mark_saved`), crates/unastar/src/server/game/blocks.rs (`store_layer`), crates/unastar/src/server/autosave/tests.rs (`water_put_into_a_block_is_saved`), crates/unastar/src/server/game/containers.rs (`FURNACE_SAVE_EVERY`), crates/unastar/src/server/game/containers/tests.rs (`a_smelt_is_saved_a_few_times_and_not_every_tick`), crates/unastar/tests/persistence.rs (`async_stored_chunks_survive_save_cycle_for_both_providers`, `synchronous_world_extension_does_not_replace_stored_column`)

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
On shutdown or `/stop`, after plugins have seen every online player quit and `on-unload` has run, the server SHALL wait for autosave writes in flight, save all players, the level data and every loaded chunk that has something to write, then close the world provider and then the player provider. Shutdown MUST return an error, so the process exits non-zero, when any player save, chunk save, level data save or provider close fails.

#### Scenario: Failed saves make shutdown unclean
- **WHEN** both providers refuse every save at shutdown but close cleanly
- **THEN** `StorageShutdown` reports 1 player and 1 chunk failed, `is_clean()` is false, and `shutdown` returns an error naming both counts

#### Scenario: Mobs still waiting for their chunk
- **WHEN** the server stops while a loaded chunk's stored mobs are not in the world yet
- **THEN** storage still lists them after the last save

Evidence: crates/unastar/src/server/runtime.rs (`shutdown`), crates/unastar/src/server/game/mod.rs (`save_and_close_storage`, `SaveCounts`, `StorageShutdown::is_clean`, `save_all_players`, `save_all_chunks`, test `failed_shutdown_saves_make_the_shutdown_unclean`), crates/unastar/src/server/autosave.rs (`before_final_save`, test `stored_mobs_waiting_to_be_restored_are_not_deleted`)

### Requirement: Block entities and actors are stored with their chunk
Block entities SHALL be saved as concatenated rooted little-endian NBT compounds; an entity outside its chunk MUST fail the save, and a malformed or out-of-chunk entity MUST fail the load. Actors MUST be stored as rooted little-endian NBT per unique ID; saving replaces the chunk's actor list. A LevelDB digest entry with no record MUST be skipped with a warning.

#### Scenario: Container contents survive a reopen
- **WHEN** chests (paired and single), a furnace mid-smelt and a hopper on cooldown are saved and the provider is reopened
- **THEN** both providers load the same contents, pairing, progress and cooldown

Evidence: crates/unastar/src/world/block_entity.rs (`read_disk_nbt`, `write_disk_nbt`), crates/unastar/src/storage/leveldb_world.rs (test `actors_are_stored_under_a_chunk_digest_and_removed_records_are_deleted`), crates/unastar/src/storage/blazedb.rs (tests `malformed_block_entity_payloads_fail_without_partial_chunk_fallback`, `actors_round_trip_inside_the_chunk_entry`), crates/unastar/tests/container_persistence.rs (`container_actors_survive_both_provider_reopens`)

### Requirement: Player saves use one snapshot on disconnect and shutdown
A player SHALL be saved on disconnect when `players.save_on_disconnect` is true, and every connected player MUST be saved by each autosave pass and on shutdown, all with the same `PlayerData` snapshot. An older autosave copy MUST NOT land after the save on disconnect. When `players.save_previous_position` is true the save MUST also write `<players.data_dir>/<uuid>.toml` with the dimension and position used by spawn rules. A save is reported successful only if every configured store succeeds.

#### Scenario: Last position file
- **WHEN** a player at (33.25, 75, -8.5) with yaw 123 and pitch -12 is saved
- **THEN** both the LevelDB record and the per-player TOML hold that position and rotation

#### Scenario: Leaving during an autosave
- **WHEN** a player leaves while an autosave is still writing an older copy of it
- **THEN** storage keeps the state it left with

Evidence: crates/unastar/src/server/game/mod.rs (`save_player`, `save_all_players`), crates/unastar/src/server/game/types.rs (`PlayerStores::save`), crates/unastar/src/server/runtime.rs (`network_tick`, `shutdown`), crates/unastar/src/config/mod.rs (`PlayerDataStore`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`), crates/unastar/src/entity/player_life/tests/respawn.rs, crates/unastar/src/server/autosave/tests.rs (`a_leaving_players_last_state_is_what_storage_keeps`)

### Requirement: Removed areas and structures are deleted
A save SHALL write one record per ticking area and per `disk` structure and MUST delete the records of areas and structures it loaded or wrote that no longer exist. When a save fails, the next one MUST delete them. `memory` structures MUST NOT be saved.

#### Scenario: Remove and delete
- **WHEN** two areas and two `disk` structures are saved, then one area is removed and one structure deleted, and the level data is saved again
- **THEN** one area record and one structure record remain

#### Scenario: The save that deletes fails
- **WHEN** an area is removed and the save that would delete its record fails
- **THEN** the next save deletes the record

Evidence: crates/unastar/src/world/level_data.rs (`capture`, `restore_deletes`), crates/unastar/src/world/level_data/tests.rs (`removed_areas_and_structures_are_deleted_and_memory_saves_are_not_kept`, `records_a_failed_save_was_to_delete_are_deleted_by_the_next`)

### Requirement: BlazeDB entries are checked before use
BlazeDB SHALL store each column as an appended entry with magic `BLAZ`, its size, a CRC32 of the payload, its coordinates and dimension, keyed by a Morton code of `(x, z, dim)`. Version 4 MUST be written and versions 1 to 3 MUST stay readable. A load MUST fail on bad magic, an entry past the end of the file, mismatched coordinates, a CRC mismatch, an unknown compression id or trailing payload bytes. Saves are queued to a background writer and cached immediately.

#### Scenario: Reopen
- **WHEN** an LZ4-compressed column is saved through the public API, flushed, and the provider reopened
- **THEN** the column loads from disk with the same content

Evidence: crates/unastar/src/storage/blazedb.rs (`FORMAT_VERSION`, `load_column`, `deserialize_chunk`, tests `entry_size_includes_compression_prefix`, `saved_column_loads_after_reopen`, `public_lz4_save_column_loads_after_reopen`, `version_1_network_biomes_are_skipped_on_load`, `version_2_data3d_entries_remain_readable_without_metadata`, `legacy_short_size_index_is_repaired_on_open`, `legacy_short_size_entry_is_repaired_during_index_rebuild`)
