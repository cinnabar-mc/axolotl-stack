# world-storage Specification

## Purpose
How `unastar` persists worlds and players today: the `WorldProvider` and `PlayerProvider` traits and their implementations in `crates/unastar/src/storage/` (LevelDB, the default, and BlazeDB), the chunk load-before-generate path in `crates/unastar/src/world/ecs/`, the level data (`level.dat` and the level records in `crates/unastar/src/storage/level/`, applied by `crates/unastar/src/world/level_data.rs`), when chunks, players and level data are saved, and the on-disk formats. Generation itself, including the generation pool, is specified in `worldgen-pipeline`; the configuration keys that choose a provider are in `server-config`. Vanilla parity of saving is tracked by the `world.persistence` row in `docs/parity/systems.toml`.

## Requirements

### Requirement: Provider selection and location
At startup the server SHALL open exactly one world provider chosen by `world.storage_provider` (`level_db` by default, or `blaze_db` with `world.blazedb_cache_chunks`) at `worlds/<server.level_name>/db` for the single configured `world.dimension`. When the world database, or the player database while `players.leveldb_enabled` is true, cannot be opened, startup MUST fail with an error naming the path; the server MUST NOT run without persistence.

#### Scenario: Default provider
- **WHEN** the server starts with the default configuration
- **THEN** a LevelDB world database is opened at `worlds/default/db` and attached to the `ChunkManager`

#### Scenario: World database open failure
- **WHEN** `worlds/default/db` cannot be opened (a second instance holds the LevelDB lock, or a regular file sits at that path)
- **THEN** `UnastarServer::new` returns `Failed to open world storage at worlds/default/db: ...` and the server does not start

#### Scenario: Player database open failure
- **WHEN** `players.leveldb_enabled` is true and `<players.data_dir>/db` cannot be opened
- **THEN** `UnastarServer::new` returns `Failed to open player storage at <path>: ...` and the server does not start

Evidence: crates/unastar/src/server/runtime.rs (`UnastarServer::new`, `open_world_provider`, tests `a_locked_world_leveldb_fails_to_open`, `an_unopenable_world_blazedb_fails_to_open`), crates/unastar/src/world/mod.rs (`StorageProvider`, `WorldConfig`), crates/unastar/src/config/tests.rs (`storage_settings_reach_runtime_configuration`), crates/unastar/tests/startup_storage.rs (`startup_fails_when_the_world_database_cannot_be_opened`), crates/unastar/tests/startup_player_storage.rs (`startup_fails_when_the_player_database_cannot_be_opened`)

### Requirement: Chunks load from storage before they are generated
Every path that creates a chunk entity (background streaming loads in `ColumnLoads`, and the synchronous `ChunkManager::load_or_generate_chunk` behind `World::get_or_create_chunk`) SHALL ask the provider first and MUST generate terrain only when the provider answers `Ok(None)`. The generation pool MUST be given only storage misses. A column loaded from storage MUST NOT be replaced by generated terrain.

#### Scenario: Stored column survives the asynchronous path
- **WHEN** a column with a diamond ore block is saved, then loaded in the background (`ColumnLoads`) with a Java generator and its generation pool configured
- **THEN** the resulting chunk entity holds the stored diamond ore, not generated terrain

#### Scenario: Stored column survives the synchronous path
- **WHEN** a stored column is requested through `World::get_or_create_chunk`
- **THEN** the entity holds the stored blocks

Evidence: crates/unastar/src/world/ecs/streaming.rs (`ColumnLoads::start_read`, `ColumnLoads::start_generation`), crates/unastar/src/world/ecs/manager.rs (`load_or_generate_chunk`, `get_or_create_chunk`), crates/unastar/src/world/ecs/generation_worker.rs (`run_worker`), crates/unastar/tests/persistence.rs (`async_stored_chunks_survive_save_cycle_for_both_providers`, `synchronous_world_extension_does_not_replace_stored_column`)

### Requirement: A chunk stored without its ground keeps the rest
A generated column MUST get what the provider has of the chunk without its ground (`load_groundless`): the actors it lists, in place of new animals, and the block entities whose block was generated too. If these cannot be read, the load MUST fail.

#### Scenario: Animals BDS listed for a chunk it did not save
- **WHEN** a chunk has a list of actors and no ground, and is asked for
- **THEN** its ground is generated, the listed actors are in it, it gets no other animals, and its next save lists the same actors

#### Scenario: A chest of a structure in such a chunk
- **WHEN** the generated ground has the same chest where one is stored
- **THEN** the stored one counts, with its loot table and seed; without that chest it is left out

### Requirement: Storage read errors never become generated terrain
A provider read error SHALL stop that chunk from being created; it MUST NOT be treated as a miss and MUST NOT panic. On the streaming path and the synchronous path the server MUST log one error naming the column's coordinates and dimension and saying the stored column is kept on disk untouched, then drop the request without spawning a chunk.

#### Scenario: Unreadable column on the generation pool
- **WHEN** a provider whose `load_column` always fails is attached to a world with a generation pool and a column is read in the background (`ColumnLoads`)
- **THEN** the load is reported failed, no column is ready to spawn, the pool is never asked and `save_column` is never called

#### Scenario: Unreadable column on the synchronous path
- **WHEN** a void world (inline generation, no pool) with an unreadable provider and a spawned player is ticked until its loads finish
- **THEN** nothing panics, no chunk entity is spawned, the column is not loaded for the player and no `LevelChunk` is sent

#### Scenario: Synchronous API
- **WHEN** `World::get_or_create_chunk` is called against an unreadable provider
- **THEN** it returns the storage error and creates no chunk

Evidence: crates/unastar/src/world/ecs/streaming.rs (`LoadFailure`, `ColumnLoads::drain`, test `an_unloadable_column_message_names_it_and_says_it_is_kept`), crates/unastar/src/world/ecs/manager.rs (`load_or_generate_chunk`, `get_or_create_chunk`), crates/unastar/src/server/game/mod.rs (test `a_storage_read_error_drops_the_request`), crates/unastar/tests/persistence.rs (`storage_read_errors_never_generate_replacement_terrain`, `synchronous_storage_read_error_creates_no_chunk_and_does_not_panic`)

### Requirement: A read that failed for a moment is tried again
A column whose read failed because of the database or the disk SHALL be read again up to 3 times, 2, 4 and 8 seconds after a failure, while a player or a ticking area wants it. A column that is stored and cannot be decoded MUST NOT be read again until nobody wants it any more. The failure MUST be logged once.

#### Scenario: Player who stands still
- **WHEN** the first read of every column fails and the player does not move
- **THEN** the player gets its whole view

#### Scenario: Database that stays shut
- **WHEN** every read of a ticking area's column fails
- **THEN** it is read 4 times in all

Evidence: crates/unastar/src/world/ecs/streaming.rs (`LOAD_RETRIES`, test `a_failed_read_is_tried_again_a_few_times_unless_the_column_is_damaged`), crates/unastar/src/world/ecs/loader.rs (`requeue`), crates/unastar/src/server/game/mod.rs (test `columns_that_failed_for_a_moment_reach_a_player_who_stands_still`), crates/unastar/src/command/exec/tickingarea/tests.rs (`a_chunk_that_cannot_be_read_is_asked_for_a_few_times`)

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

### Requirement: The final save leaves the least harm when it is cut short
The final save SHALL write every loaded chunk that changed, then all players, then the level data, then the other chunks that hold mobs or list stored actors, then the generated chunks nobody touched. The changed chunks MUST survive a kill before the first player is written. A chunk a mob walked into MUST be written before the chunk that listed the mob.

#### Scenario: Shutdown order
- **WHEN** a server with recording providers shuts down with an edited chunk, a chunk a cow walked into from there, a chunk with another cow, two untouched generated chunks and a player
- **THEN** it writes the chunk the cow is in, the edited one, a checkpoint, the player, the level data, the other cow's chunk, a checkpoint and the untouched chunks, closes the world and then the players, and the result is clean

#### Scenario: Level data before the mobs' chunks
- **WHEN** the server shuts down with a scored mob that was never saved
- **THEN** the level data has its score under the unique id the mob is then saved with

Evidence: crates/unastar/src/server/game/mod.rs (`save_and_close_storage`, `save_chunks`, test `the_final_save_writes_what_a_kill_must_not_tear_apart_first`), crates/unastar/src/entity/mob/persistence/mod.rs (`assign_unique_ids`), docs/decisions/0073-autosave-in-budgeted-passes.md

### Requirement: Stop signals shut the server down cleanly
SIGTERM and SIGHUP on Unix, and the ctrl-break, console close and system shutdown events on Windows, SHALL shut the server down as ctrl-c and `/stop` do. The shutdown MUST run once, whatever signals follow it. The server MUST listen for them before it accepts players and reports that it is ready. On Linux a server started with SIGHUP ignored (`nohup`) MUST keep ignoring it.

#### Scenario: Stop signal
- **WHEN** the server process gets SIGTERM or SIGHUP on Unix, or ctrl-break on Windows
- **THEN** it saves everything once and exits with status 0

Evidence: crates/unastar/src/server/stop_signal.rs (`StopSignals`, test `nohup_is_seen_in_the_ignored_signals`), crates/unastar/src/server/runtime.rs (`run`), crates/unastar/tests/stop_signals.rs (`a_stop_signal_saves_and_exits_cleanly`)

### Requirement: LevelDB key layout
The LevelDB provider SHALL key chunk records by the chunk index: little-endian `x` and `z` as 4 bytes each, followed by a 4-byte little-endian dimension only when the dimension is not 0, then a one-byte record tag. Actor lists MUST use `digp` + chunk index and actor records `actorprefix` + the 8-byte key BDS has for the unique ID (its upper half negated, then its lower half, both big-endian); records under the former key of this server (the little-endian unique ID) MUST still be read.

#### Scenario: Record tags
- **WHEN** keys are built for an overworld chunk
- **THEN** version is `,` (0x2c), subchunk is `/` (0x2f) followed by the signed Y index byte, Data3D is `+` (0x2b), block entities are `1` (0x31) and finalisation is `6` (0x36), each 9 bytes long for subchunk-less records

#### Scenario: Other dimensions
- **WHEN** a version key is built for dimension 1 or 2
- **THEN** it is 13 bytes and bytes 8..12 hold the dimension

#### Scenario: Actor keys
- **WHEN** `entity_ids_key` and `entity_data_key(12345)` are built for an overworld chunk
- **THEN** they are 12 and 19 bytes and start with `digp` and `actorprefix`

Evidence: crates/unastar/src/storage/keys.rs (tests `test_chunk_key_overworld`, `test_chunk_key_nether`, `test_end_dimension`, `test_subchunk_key`, `test_negative_coords`, `test_biome_key_format`, `test_block_entities_key`, `test_finalisation_key`, `test_entity_ids_key`, `test_entity_data_key`)

### Requirement: LevelDB column writes are one atomic batch
`LevelDBWorldProvider::save_column` SHALL write a whole column in one LevelDB write batch: chunk version 41, finalisation 2 (populated) as a 4-byte little-endian integer, the Data3D value, each subchunk's record (a deletion for an air subchunk), the block entity record, the actor digest and actor records. An empty block entity list or actor list MUST delete its record. Loading MUST treat a column as present only when its version record exists.

#### Scenario: Absent column
- **WHEN** `load_column` is called for a chunk with no version record
- **THEN** it returns `Ok(None)`

#### Scenario: Biomes survive a reopen
- **WHEN** a column with mixed biomes is saved, the database is closed and reopened, and the column is loaded
- **THEN** every sampled biome and block matches what was saved

#### Scenario: Subchunk cleared to air
- **WHEN** a column whose stored subchunk was cleared to air is saved
- **THEN** that subchunk's record is deleted in the same batch

Evidence: crates/unastar/src/storage/leveldb_world.rs (`save_column`, `load_column`), crates/unastar/src/storage/keys.rs (`CHUNK_VERSION`), crates/unastar/tests/persistence.rs (`chunk_biomes_survive_save_and_reopen_for_both_providers`), crates/unastar/tests/bds_subchunks.rs (`edited_columns_saved_through_the_leveldb_provider_match_bds`)

### Requirement: Subchunk palettes store block names and states
Both providers SHALL store each subchunk in BDS 1.26.51's record layout: version 9, the storage count, the subchunk's Y index, then the block storage and, once the subchunk has one, its liquid storage. Each storage MUST use the persistent form: header `bits << 1`, index words with unused bits zero, the palette length as `i32 LE` (absent at 0 bits), then one NBT compound `{name, states, version}` per entry, states sorted by name and typed as the registry types them, `version` 18168865.

#### Scenario: Round trip within one build
- **WHEN** a chunk with stone in every section is saved and loaded by the same build
- **THEN** every block holds the same runtime id

#### Scenario: Round trip of every block state
- **WHEN** a chunk containing every block state is saved and loaded again
- **THEN** every position holds the same block state as before saving

#### Scenario: Palette order changes
- **WHEN** a world saved by one build is loaded by a build whose runtime palette order differs
- **THEN** every block loads as the same named block with the same states

Evidence: crates/unastar/src/world/chunk.rs (`SUBCHUNK_VERSION`, `encode_subchunk_disk`, `SubChunk::encode_disk`, `PalettedStorage::encode_persistent`, tests `every_block_state_round_trips_through_the_persistent_form`, `palette_entries_are_written_as_bds_writes_them`, `records_frame_storages_as_bds_does`, `word_padding_is_written_as_zero`), crates/unastar/src/world/chunk/persistent.rs (`write_palette_entry`, `BLOCK_STATE_VERSION`)

### Requirement: Subchunks are saved as BDS saves a chunk it unloads
A subchunk that is air in both layers SHALL have no record. A subchunk unchanged since it was read MUST keep its palettes as read (entries, order and widths; only a state listed twice is merged), so a record BDS saved is written back byte for byte. A changed subchunk MUST drop each storage's unused palette entries, the rest in order at the smallest width that holds them (0 bits for one), only when that narrows the width (quirk "World / storage"); otherwise its palettes are written as they grew.

#### Scenario: Subchunk saved by BDS written back
- **WHEN** a subchunk record saved by BDS 1.26.51 is loaded and its column saved without a change to it
- **THEN** the saved record equals BDS's byte for byte

#### Scenario: Subchunks edited as BDS saves them on unload
- **WHEN** the same block writes are applied to subchunks of a BDS-saved world by BDS, which then unloads the chunks, and by unastar, which then saves the columns: entries added at every width boundary, blocks removed, unused entries that narrow or keep the width, blocks set into water, liquid layers left without water, subchunks cleared to air, in the three dimensions
- **THEN** every record unastar saves equals BDS's byte for byte, and the cleared subchunks have no record in either

#### Scenario: Liquid storage outlives its water
- **WHEN** the only waterlogged block of a subchunk is replaced by stone and the column is saved
- **THEN** the record still holds two storages, the second all air (a 0-bit `[air]` palette)

Evidence: crates/unastar/src/world/chunk.rs (`SubChunk::encode_disk`, `SubChunk::changed`, `PalettedStorage::compacted`, tests `changed_sections_drop_unused_entries_only_to_narrow_the_width`, `the_liquid_storage_outlives_its_last_liquid_cell`, `a_state_listed_twice_is_saved_once`), crates/unastar/tests/bds_subchunks.rs (`every_bds_record_is_written_back_byte_for_byte`, `edited_sections_are_saved_as_bds_saves_them_on_unload`, fixture `bds_1_26_51_subchunk_edits.json`), tools/bds-sweep/subchunk_roundtrip.py

### Requirement: Stored subchunks load in either palette form
Loading SHALL accept subchunk versions 8 and 9, at most two storages, and per storage both the persistent form (header low bit 0) and the runtime-id form unastar wrote before (low bit 1); the record's key, not its Y byte, places it. A subchunk that cannot be read or decoded MUST fail the whole column load.

#### Scenario: LevelDB subchunk that does not decode
- **WHEN** a stored LevelDB subchunk has an unsupported version or storage count
- **THEN** `load_column` returns `Err(StorageError::Deserialization(_))` naming the chunk and subchunk Y, so the column is neither loaded as air nor regenerated, and the stored bytes are kept

#### Scenario: Subchunk saved by BDS
- **WHEN** a subchunk record saved by BDS 1.26.51 is loaded: a palette of 0, 1, 2, 3, 4, 5, 6, 8 or 16 bits, unused palette entries, one or two storages, any dimension
- **THEN** every cell holds the block state BDS reports for it after reloading the same world

#### Scenario: Lenient framing BDS accepts
- **WHEN** a version 9 record's Y byte differs from its key, bytes follow its last storage, or a palette lists more entries than its bit width can index
- **THEN** it loads at the key's Y; the extra bytes are not read, and the extra entries are resolved but no cell can use them (quirk "World / storage" in `docs/quirks/bds.md`)

#### Scenario: Index outside the palette
- **WHEN** a stored storage has an index past the end of its palette
- **THEN** `load_column` returns `Err(StorageError::Deserialization(_))`, nothing panics, and the stored bytes are kept

Evidence: crates/unastar/src/world/chunk.rs (`decode_subchunk`, `decode_block_storage`, tests `indices_outside_the_palette_are_errors_not_panics`, `record_framing_follows_the_key_not_the_y_byte`, `palette_lengths_are_positive_and_may_exceed_the_bit_width`), crates/unastar/src/storage/leveldb_world.rs (`load_column`, test `undecodable_subchunk_fails_the_column_load`), crates/unastar/tests/bds_subchunks.rs (`every_bds_record_decodes_to_the_blocks_bds_reports`, `bds_records_load_through_the_leveldb_provider`)

### Requirement: Runtime-id saves are converted by their next save
A column whose subchunks were saved in the runtime-id form SHALL load unchanged, and loading it MUST NOT mark it changed. Its next save, after an edit or while it holds or held actors, MUST write every subchunk in the persistent form and leave no record for an air subchunk.

#### Scenario: Legacy runtime-id subchunk
- **WHEN** a column whose subchunks were saved with runtime-id palette entries, one record per section with air ones included, is loaded and then saved again
- **THEN** its blocks load unchanged
- **AND** the save writes every subchunk in the name-and-state form and removes the records of the air sections

Evidence: crates/unastar/src/storage/leveldb_world.rs (test `runtime_id_sections_load_and_are_rewritten_by_name_on_the_next_save`)

### Requirement: Columns holding unknown runtime ids are not saved
Saving a column that holds a runtime id which is not a canonical block state SHALL fail with `StorageError::Serialization` naming the id, and MUST write nothing and not panic.

#### Scenario: Unknown runtime id at save
- **WHEN** a column holding an id that is not a canonical block state is saved
- **THEN** `save_column` returns `Err(StorageError::Serialization(_))` naming the id, nothing panics, and no record of the column is written

Evidence: crates/unastar/src/world/chunk.rs (`Chunk::unknown_block_state`), crates/unastar/src/storage/leveldb_world.rs (`save_column`, test `a_column_with_an_unknown_block_state_is_not_saved`), crates/unastar/src/storage/blazedb.rs (`save_column`)

### Requirement: Unknown saved block states fail to load
Loading a subchunk whose palette names a `minecraft:` block or state set the registry does not know MUST fail that chunk with a typed error naming the entry, and MUST NOT substitute another block.

#### Scenario: Unknown block name
- **WHEN** a saved palette entry names a block that is not in the registry
- **THEN** loading that chunk returns an error naming the block, and no air or fallback block is placed

#### Scenario: Unknown state
- **WHEN** a saved palette entry names a known block with a state value, a state type or a set of state keys no state of that block has
- **THEN** loading that chunk returns an error naming the block and the states

### Requirement: Data3D biomes use the BDS layout
Biomes SHALL be saved as a Data3D value: a 512-byte height map, then up to 24 biome storages, every section stored up to the last one whose biomes differ from the section below and only the sections above it written as `0xFF` (repeat the previous section), as BDS writes them (quirk "World / storage"). Loading MUST also accept `0xFF` anywhere, and unastar's older network biome layout for values shorter than 512 bytes when it parses exactly. Any other malformed value MUST fail the load.

#### Scenario: Legacy network layout
- **WHEN** a Data3D record holds the LevelChunk network biome encoding
- **THEN** the column loads with those biomes

#### Scenario: Short garbage
- **WHEN** a Data3D record holds 30 bytes that are neither layout
- **THEN** `load_column` returns `Err(StorageError::Deserialization(_))`

#### Scenario: Repeat markers only on top
- **WHEN** a chunk's biomes repeat over some sections and then change above them
- **THEN** every section up to the last change is stored and only the sections above it are `0xFF`

Evidence: crates/unastar/src/world/chunk.rs (`encode_biomes_disk`, `decode_biomes_disk`, `DATA3D_HEIGHTMAP_LEN`, tests `data3d_decode_hand_made_blob_with_copy_marker`, `data3d_decode_rejects_malformed_values`, `data3d_round_trips_mixed_biomes_and_writes_heights`), crates/unastar/src/storage/leveldb_world.rs (tests `legacy_network_data3d_loads_with_its_biomes`, `short_garbage_data3d_is_an_error`), docs/solutions/storage/data3d-copy-markers-below-a-stored-section-stop-bds.md

### Requirement: Block entities and actors are stored with their chunk
Block entities SHALL be saved as concatenated rooted little-endian NBT compounds; an entity outside its chunk MUST fail the save, and a malformed or out-of-chunk entity MUST fail the load. Actors MUST be stored as rooted little-endian NBT per unique ID; saving replaces the chunk's actor list. A LevelDB digest entry with no record MUST be skipped with a warning.

#### Scenario: Container contents survive a reopen
- **WHEN** chests (paired and single), a furnace mid-smelt and a hopper on cooldown are saved and the provider is reopened
- **THEN** both providers load the same contents, pairing, progress and cooldown

Evidence: crates/unastar/src/world/block_entity.rs (`read_disk_nbt`, `write_disk_nbt`), crates/unastar/src/storage/leveldb_world.rs (test `actors_are_stored_under_a_chunk_digest_and_removed_records_are_deleted`), crates/unastar/src/storage/blazedb.rs (tests `malformed_block_entity_payloads_fail_without_partial_chunk_fallback`, `actors_round_trip_inside_the_chunk_entry`), crates/unastar/tests/container_persistence.rs (`container_actors_survive_both_provider_reopens`)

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

### Requirement: Loose actors are saved with their chunk
A chunk SHALL be saved and unloaded with the dropped items, experience orbs, falling blocks and projectiles in it, except fishing hooks and area effect clouds. Each MUST come back with its item or block, its value, owner, motion and what is left of its time, which counts only while it is loaded. One that flew out of the loaded chunks MUST be saved with the nearest loaded chunk beside it.

#### Scenario: Records of BDS
- **WHEN** the records BDS 1.26.51 saved for items, orbs, ender pearls and arrows, stuck and in flight, are loaded and saved again
- **THEN** every tag this server keeps has the value BDS gave it

- **AND** the feet of the items and orbs that lay on the ground are at the height of the block under them

#### Scenario: Stuck arrow
- **WHEN** an arrow that stuck 1190 ticks ago unloads and loads again
- **THEN** it still sticks, a player gets it back only if it was to be got back before, and it is gone after its 1200 ticks in all

#### Scenario: Ender pearl and its thrower
- **WHEN** a pearl was away with its chunk, or its thrower left and joined again
- **THEN** the thrower lands where the pearl does, but not when the server restarted since the throw (quirk "Items / ender pearls")

#### Scenario: Throws, pickups, unloads, stops and crashes in any order
- **WHEN** diamonds are thrown, picked up and carried into other chunks while chunks unload and load, passes run and fail, and the server restarts
- **THEN** after every step each diamond is with the player, on the ground or in a stored chunk, once
- **AND** a crash between two passes leaves each one once in storage, unless it went into another chunk since the last pass

Evidence: crates/unastar/src/entity/mob/persistence/loose.rs, crates/unastar/src/entity/mob/persistence/loose/projectile.rs, crates/unastar/src/entity/mob/persistence/mod.rs (`home_chunk`), crates/unastar/src/entity/mob/persistence/loose/tests.rs, crates/unastar/src/server/autosave/tests/loose.rs (`items_survive_every_order_of_throws_pickups_saves_and_unloads`)

### Requirement: A broken actor record costs only itself
A stored actor whose record is cut off, holds a number that is not finite or out of range, or names an actor, item or block this server does not have SHALL stay out of the world, and MUST be written back byte for byte with its chunk. The other actors of the chunk MUST load.

#### Scenario: Ten broken records among three whole ones
- **WHEN** a chunk lists an item, an orb and a falling block after ten damaged copies of them
- **THEN** the three load, and the next save writes all thirteen records

Evidence: crates/unastar/src/entity/mob/persistence/load.rs (`ActorDecodeError`), crates/unastar/src/entity/mob/persistence/loose/tests.rs (`a_broken_record_is_kept_and_costs_no_other`), crates/unastar/src/entity/mob/persistence/tests.rs (`unknown_stored_actors_are_kept_and_written_back`)

### Requirement: The stored actors of a chunk load a bounded number at a time
A tick SHALL bring at most 128 stored actors of one chunk into the world, and start no further chunk after 4 ms. A save in between MUST write the ones still waiting as they were stored.

#### Scenario: Chunk full of items
- **WHEN** a chunk with 300 stored items loads and is saved after every tick
- **THEN** no tick brings in more than 128, and every save writes all 300

Evidence: crates/unastar/src/world/ecs/systems.rs (`restore_loaded_chunk_actors`, `MAX_RESTORED_PER_CHUNK`), crates/unastar/src/entity/mob/persistence/loose/tests.rs (`a_chunk_full_of_items_loads_bit_by_bit`)

### Requirement: LevelDB tables are BDS-compatible
The LevelDB world database SHALL write compressible SST blocks as raw deflate (compression id 4) and incompressible ones uncompressed (id 0), as BDS does. Reads MUST accept raw zlib (4), legacy wrapped zlib (2) and Snappy (1) tables.

#### Scenario: Reading each codec
- **WHEN** checksummed SST tables authored independently of the native writer use codec 4, 2 or 1
- **THEN** the provider reads the stored value from each

#### Scenario: Writing raw zlib
- **WHEN** a stone-filled column is saved and the database is compacted to `.ldb` files
- **THEN** every data block uses id 0 or 4, at least one uses 4, each inflates and checksums independently, and the column loads back

Evidence: crates/unastar/src/storage/leveldb_world.rs (`LevelDBWorldProvider::open`), crates/unastar/tests/leveldb_compression.rs (`reads_raw_zlib_sst_not_just_uncompressed_log`, `reads_legacy_zlib_enum_sst`, `reads_snappy_sst`, `provider_writes_independently_decodable_raw_zlib_tables`)
Verified by: `cargo test -p unastar --test leveldb_compression`

### Requirement: BlazeDB entries are checked before use
BlazeDB SHALL store each column as an appended entry with magic `BLAZ`, its size, a CRC32 of the payload, its coordinates and dimension, keyed by a Morton code of `(x, z, dim)`. Version 4 MUST be written and versions 1 to 3 MUST stay readable. A load MUST fail on bad magic, an entry past the end of the file, mismatched coordinates, a CRC mismatch, an unknown compression id or trailing payload bytes. Saves are queued to a background writer and cached immediately.

#### Scenario: Reopen
- **WHEN** an LZ4-compressed column is saved through the public API, flushed, and the provider reopened
- **THEN** the column loads from disk with the same content

Evidence: crates/unastar/src/storage/blazedb.rs (`FORMAT_VERSION`, `load_column`, `deserialize_chunk`, tests `entry_size_includes_compression_prefix`, `saved_column_loads_after_reopen`, `public_lz4_save_column_loads_after_reopen`, `version_1_network_biomes_are_skipped_on_load`, `version_2_data3d_entries_remain_readable_without_metadata`, `legacy_short_size_index_is_repaired_on_open`, `legacy_short_size_entry_is_repaired_during_index_rebuild`)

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

### Requirement: Player data is restored before spawn
When `players.leveldb_enabled` is true, player records SHALL be stored in a LevelDB database at `<players.data_dir>/db`, keyed by the 16 UUID bytes, as JSON `PlayerData`. A record MUST be loaded and validated during login and applied when the player entity spawns, before the initial inventory is sent: position, rotation, dimension, game mode, every inventory with the cursor and UI slots, held slot, enchanting seed, health, hunger, experience and air. Fields added later MUST default when missing.

#### Scenario: Disconnect and reconnect
- **WHEN** a player's position, rotation, adventure mode, inventory slot 8 (17 diamonds), damaged helmet, offhand torches, held slot, health 13/24, hunger and experience are saved and the player joins again
- **THEN** every value is restored and the first main-inventory `InventoryContent` shows 17 items in slot 8

#### Scenario: First join
- **WHEN** no record exists for the UUID
- **THEN** `load_player_data` returns `Ok(None)` and first-join defaults apply

#### Scenario: Air supply
- **WHEN** a player saved with 39 ticks of air joins on land
- **THEN** its join `SetActorData` says 300 and the first update after it carries `BREATHING` and 43

Evidence: crates/unastar/src/storage/leveldb_player.rs, crates/unastar/src/storage/provider.rs (`PlayerData`, `StoredItemStack::restore`), crates/unastar/src/server/connect.rs (`load_player_data`), crates/unastar/src/server/game/mod.rs (`spawn_player`, `restore_items`, `player_record`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`), crates/unastar/src/server/game/inventory/stations/tests/world.rs (`a_leaving_player_gets_its_station_items_and_seed_back`), crates/unastar/src/entity/player_life/tests/actor_data.rs (`a_rejoining_player_keeps_its_air`, `the_saved_record_keeps_the_air`)

### Requirement: Unreadable player records refuse the join and are kept
A player record that cannot be read, fails to parse or fails `PlayerData::validate` (wrong UUID, unknown game mode, more than 36 inventory slots, held slot above 8, health outside `0..=max`, food outside `0..=20`, negative experience) SHALL refuse the join, transient read errors included, and MUST be left untouched. A record with an item whose fields cannot be one (a negative damage) MUST also refuse the join.

#### Scenario: Corrupt JSON
- **WHEN** the stored value for a UUID is `{not valid json` and that player joins
- **THEN** `load_player_data` returns an error, the client is disconnected with "Unable to load saved player data. Contact the server operator.", the join ends with `JoinError::SavedPlayerData`, the log names the UUID, display name and XUID, and the stored bytes are unchanged afterwards

#### Scenario: Air out of range
- **WHEN** a record's air supply is outside `-19..=300` (-20 never stays: the drowning hit resets it to 0)
- **THEN** `PlayerData::validate` fails

Evidence: crates/unastar/src/storage/provider.rs (`PlayerData::validate`, `StoredItemStack::restore`, test `air_outside_the_supply_is_invalid`), crates/unastar/src/server/connect.rs (`load_player_data`, `accept_join_sequence`, `JoinError::SavedPlayerData`, test `the_unreadable_record_disconnect_points_to_the_operator`), crates/unastar/src/server/runtime.rs (`Rejecting player with invalid saved data`, test `join_with_broken_saved_items_is_rejected`), crates/unastar/tests/persistence.rs (`corrupt_player_record_is_an_error_and_is_kept`)

### Requirement: A saved item outlives its pack
A saved item that no item is registered for, in a container, a block, a mob, an offer, a dropped item or a player record, SHALL stay where it is with its name, count, damage and data, and MUST be written back so. It does nothing and clients are shown `minecraft:unknown`. A stack larger than its item now stacks to MUST stay as large until it is taken from, and what is worn MUST stay worn when it is no armour any more. An entry of a container that is no item MUST be written back as it was read.

#### Scenario: A pack is taken out and put back
- **WHEN** a player with 40 `addon:gone` joins a server without that pack, leaves, and joins with the pack again
- **THEN** it has 40 `addon:gone` with their data

#### Scenario: A carried shulker box
- **WHEN** a shulker box with 64 ender pearls, which now stack to 16, is placed
- **THEN** it holds 64

#### Scenario: A creative client moves one
- **WHEN** a client names the item it was shown in an inventory transaction
- **THEN** the transaction is refused, and the item keeps its name

Evidence: crates/unastar/src/registry/item.rs (`ItemRegistry::saved_type`, test `a_saved_item_nobody_registers_keeps_its_name_and_nothing_else`), crates/unastar/src/block_entity/mod.rs (test `what_a_container_held_is_written_back`), crates/unastar/src/server/game/mod.rs (test `items_of_changed_packs_are_kept`), crates/unastar/src/server/game/containers/tests/shulker.rs (`a_made_up_box_holds_only_what_a_box_can`, `a_creative_client_names_only_listed_and_held_items`), crates/unastar/src/entity/mob/persistence/tests.rs (`an_item_in_a_mobs_care_survives_a_reload`), crates/unastar/src/entity/mob/tests/villager.rs (`a_villager_keeps_offers_of_items_nobody_registers`)

### Requirement: A player record holds only finite numbers
A player record SHALL never be written with a number that is not finite: such a position is left out, and any other such number is written as a new player's, with an error in the log. A record that has one (JSON `null`) MUST load the same way instead of refusing the join, and a player whose record has no position joins at the spawn point, also when the last-position file names a place.

#### Scenario: A position that is no number
- **WHEN** a player's stored record has `null` in its position and that player joins
- **THEN** the join goes on at the spawn point, with the rest of the record (inventory, health, experience) as saved, and the log names the field

#### Scenario: Saving a player at no number
- **WHEN** a player whose position is not finite is saved
- **THEN** the record has no position and no `null` number, and the last-position file keeps what it had

Evidence: crates/unastar/src/storage/provider.rs (`PlayerData::mend`, `PlayerData::place`, tests `a_number_that_is_not_finite_is_never_stored`, `a_record_with_no_number_for_a_position_loads_without_one`), crates/unastar/src/server/connect.rs (`load_player_data`, `resolve_spawn_in_world`, test `a_position_that_is_no_number_joins_at_the_spawn`), crates/unastar/src/server/game/mod.rs (`player_record`, `save_player_record`)

### Requirement: Player saves use one snapshot
Every player in the world SHALL be saved by each autosave pass and on shutdown, with the same `PlayerData` snapshot. When `players.save_previous_position` is true the save MUST also write `<players.data_dir>/<uuid>.toml` with the dimension and position used by spawn rules. A save is reported successful only if every configured store succeeds.

#### Scenario: Last position file
- **WHEN** a player at (33.25, 75, -8.5) with yaw 123 and pitch -12 is saved
- **THEN** both the LevelDB record and the per-player TOML hold that position and rotation

Evidence: crates/unastar/src/server/game/mod.rs (`player_record`, `save_all_players`), crates/unastar/src/server/game/types.rs (`PlayerStores::save`), crates/unastar/src/config/mod.rs (`PlayerDataStore`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`), crates/unastar/src/entity/player_life/tests/respawn.rs

### Requirement: A leaving player is saved with the world
The record of a player who leaves SHALL NOT be written on its own. It MUST be written by the next autosave pass in its closing tick, with the chunks that have what the player gave or took, or by the final save. Until storage has it, the record MUST be kept in memory, and a login of the account MUST get it instead of the stored one. `players.save_on_disconnect = false` MUST only cause a warning.

#### Scenario: Leave, then a kill
- **WHEN** a player puts diamonds into a chest, or takes them out, leaves, and the server is killed before the next pass
- **THEN** storage has them once, where they were at the last pass

#### Scenario: Leaving during an autosave
- **WHEN** a player leaves while an autosave is still writing an older copy of it
- **THEN** the next pass writes the state it left with

#### Scenario: Back before the pass
- **WHEN** a player leaves with hotbar slot 5 selected and the account logs in before the next pass, or while the disk is full
- **THEN** it has slot 5 selected again

#### Scenario: Left twice
- **WHEN** the account joins and leaves again while what it left with first is still being written
- **THEN** the end of that write does not drop the second record, and the pass after it writes that

Evidence: crates/unastar/src/server/autosave.rs (`player_left`, `Autosave::save_players`), crates/unastar/src/server/game/roster.rs (`OnlineRoster::leave_behind`, `AccountLease::left_behind`), crates/unastar/src/server/connect.rs (`player_data`), crates/unastar/src/server/game/mod.rs (`player_leaves`, `save_all_players`), crates/unastar/src/server/autosave/tests/leave.rs, crates/unastar/src/server/autosave/tests.rs (`what_a_leaver_put_away_or_took_is_stored_once_after_a_kill_at_once`, `a_leaving_players_last_state_is_what_storage_keeps`), crates/unastar/tests/account_lease.rs

### Requirement: Level data uses BDS's layout
The world's level data SHALL be stored as BDS 1.26.51 stores it: `level.dat` in the world directory (an `i32` storage version 10, an `i32` length of the rest, one rooted little-endian NBT compound with keys in byte order) and the records `scoreboard`, `mobevents`, `WorldClocks`, `tickingarea_<uuid>` and `structuretemplate_<name>` in the world database. Fields and records the server does not use MUST be written back unchanged.

#### Scenario: A world BDS saved is saved back as BDS wrote it
- **WHEN** a world BDS 1.26.51 saved is loaded and saved again with nothing changed
- **THEN** `level.dat` equals BDS's except `LastPlayed`, `worldStartCount` (one less) and `Difficulty` (the configuration's), the old file is kept as `level.dat_old`, and every level record equals BDS's bytes but the scoreboard's display slot order

#### Scenario: BDS reads what unastar writes
- **WHEN** BDS 1.26.51 opens a world whose level data unastar wrote and is asked for its game rules, clock, weather, scoreboard, ticking areas, mob events and structures
- **THEN** it answers what unastar answers for that world

Evidence: crates/unastar/src/storage/level/ (`dat.rs`, `records.rs`, `nbt.rs`), crates/unastar/src/world/level_data/tests.rs (`a_world_bds_saved_is_saved_back_as_bds_wrote_it`, `bds_reads_the_level_unastar_writes`), crates/unastar/tests/fixtures/bds_1_26_51_level_data.json

### Requirement: Level data is restored before players join
At startup, when a world provider is open, the server SHALL read `level.dat` (a new world gets BDS's fresh-world fields with the configured generator, seed, game mode and difficulty) and the level records, and restore the clock, the tick count, the game rules, the world spawn, the weather levels, the scoreboard, the mob event switches, the ticking areas and the `disk` structures before players join. The difficulty MUST come from the configuration.

#### Scenario: Restart round trip
- **WHEN** level data is changed with commands, the server saves and a new server opens the same directory
- **THEN** every query answers as before, except ticking areas listed in record-key order and `memory` structures, which are gone

#### Scenario: A world BDS saved
- **WHEN** a world BDS 1.26.51 saved is opened
- **THEN** the console answers the game rules, clock, weather, scoreboard, ticking area, mob event and structure queries as BDS answered after reloading it

Evidence: crates/unastar/src/world/level_data.rs (`open`, `LoadedLevel::apply`), crates/unastar/src/server/runtime.rs (`UnastarServer::new`), crates/unastar/src/world/level_data/tests.rs (`level_data_survives_a_restart`, `a_world_bds_saved_answers_like_bds_after_a_reload`)

### Requirement: Unreadable level data is never replaced
An unreadable `level.dat`, `scoreboard`, `mobevents` or `WorldClocks` record SHALL stop the server before it accepts players, and MUST be left unchanged. An unreadable ticking area or structure record MUST be skipped with a warning and left unchanged by later saves.

#### Scenario: Corrupt level.dat
- **WHEN** `level.dat` is truncated by one byte
- **THEN** opening the level data fails and the file keeps its bytes

#### Scenario: Corrupt ticking area
- **WHEN** a `tickingarea_` record does not decode
- **THEN** the other areas load, and the record is still there with its bytes after a save

Evidence: crates/unastar/src/world/level_data.rs (`decode`), crates/unastar/src/world/level_data/tests.rs (`unreadable_level_data_stops_the_start_and_stays_on_disk`)

### Requirement: Removed areas and structures are deleted
A save SHALL write one record per ticking area and per `disk` structure and MUST delete the records of areas and structures it loaded or wrote that no longer exist. When a save fails, the next one MUST delete them. `memory` structures MUST NOT be saved.

#### Scenario: Remove and delete
- **WHEN** two areas and two `disk` structures are saved, then one area is removed and one structure deleted, and the level data is saved again
- **THEN** one area record and one structure record remain

#### Scenario: The save that deletes fails
- **WHEN** an area is removed and the save that would delete its record fails
- **THEN** the next save deletes the record

Evidence: crates/unastar/src/world/level_data.rs (`capture`, `restore_deletes`), crates/unastar/src/world/level_data/tests.rs (`removed_areas_and_structures_are_deleted_and_memory_saves_are_not_kept`, `records_a_failed_save_was_to_delete_are_deleted_by_the_next`)

### Requirement: Scores are kept while their holders are away
A player's scores SHALL be stored under the id its player record keeps (`unique_id`, created at its first join) and a saved actor's under its unique id. A player who leaves and an actor whose chunk unloads MUST keep their scores, and get them back with the same scoreboard id when they return.

#### Scenario: A player leaves and returns
- **WHEN** a player with saved id 77 has score 5, leaves, and joins again with id 77
- **THEN** its score is 5 under the same scoreboard id

Evidence: crates/unastar/src/world/scoreboard.rs (`PlayerUniqueId`, `Scoreboard::bind`, `Scoreboard::unbind`), crates/unastar/src/world/level_data/tests.rs (`players_and_saved_actors_keep_their_scores_while_away`)

### Requirement: Changed data is saved while the server runs
Every `autosave.interval_seconds`, counted in ticks from the end of the last pass, the server SHALL run a save pass: every loaded chunk that changed, then every one holding mobs or with stored actors, then every player, then the level data, then a provider checkpoint. What a finished pass wrote MUST survive the process being killed.

#### Scenario: Crash after a pass
- **WHEN** a block is placed, a chest is filled, a game rule is changed and a player selects another slot, a pass ends, and the server is dropped without a shutdown
- **THEN** a server opened on the same directory has all four

#### Scenario: Mobs that stood still
- **WHEN** a clean chunk holds the same mobs in the same state as when a pass last wrote it
- **THEN** it is not written again, also when the mobs of another chunk were

#### Scenario: Only what changed is written on LevelDB
- **WHEN** a mob moves in a chunk that is stored, or a block is placed in one of its sections
- **THEN** the mob's record, or that section's (and the height map's, if the surface changed), is written, and no other section; a chunk that was never stored is written whole

#### Scenario: Two saves of a chunk at once on LevelDB
- **WHEN** a chunk is saved several times at once, each time with other changes
- **THEN** storage has all of what one of the saves had, not a mix of theirs

#### Scenario: Level records that did not change
- **WHEN** the level data is saved again and only the clock moved
- **THEN** `level.dat` and the `WorldClocks` record are written, and no other level record

#### Scenario: BlazeDB
- **WHEN** a pass ends on BlazeDB and the server is dropped without a shutdown, with its index file or with an empty one
- **THEN** a server opened on the same directory finds the columns the pass wrote

Evidence: crates/unastar/src/server/autosave.rs (`Autosave`, `Copied`, `actors_fingerprint`), crates/unastar/src/storage/provider.rs (`WorldProvider::checkpoint`, `ChunkColumn::terrain_stored`), crates/unastar/src/storage/leveldb_world.rs (`write_changed`, `LevelDBWorldProvider::saving`, tests `a_save_writes_only_the_records_that_changed`, `saves_of_a_chunk_at_once_do_not_mix`), crates/unastar/src/server/runtime.rs (`network_tick`), crates/unastar/src/server/autosave/tests.rs (`a_crash_after_an_autosave_loses_nothing_saved_by_it`, `a_crash_after_an_autosave_loses_nothing_on_blazedb`, `a_chunk_whose_mobs_stood_still_is_not_written_again`, `a_mobs_step_does_not_write_the_ground_again`, `a_write_knows_whether_storage_has_the_ground`), crates/unastar/src/entity/mob/persistence/tests.rs (`a_mob_that_did_not_change_is_encoded_to_the_same_bytes`), crates/unastar/src/world/level_data/tests.rs (`records_that_did_not_change_are_not_written_again`), docs/decisions/0073-autosave-in-budgeted-passes.md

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

### Requirement: Mobs and players are saved together when an item changes hands
A chunk SHALL count as changed when an actor stored with it died or despawned, when a mob or leash knot in it gave or took an item, a lead or its place in a bucket, spawn egg or built golem, or when what a mob holds, wears or carries changed. So does a loose actor that no save has copied yet, and a stack that lost or gained some. The chunk MUST then be copied in the pass's closing tick with the players, and with the changed chunks by the final save.

#### Scenario: Item passed to a mob during a pass
- **WHEN** a diamond passes between a player and a cow at any of the first ticks of a pass
- **THEN** after the pass storage has it once, with the player or with the cow

#### Scenario: Mob killed during a pass
- **WHEN** a mob is killed after its chunk was copied and before the closing tick
- **THEN** after the pass storage has no record of it

#### Scenario: Item thrown or picked up during a pass
- **WHEN** five diamonds are thrown, picked up as a whole or in part, or merged on the ground at any of the first ticks of a pass
- **THEN** after the pass storage has five, on the ground and with the player together

#### Scenario: Leash knot
- **WHEN** a knot is tied in a chunk that is saved and holds no mob
- **THEN** the next pass stores it, and the passes after that do not write the chunk again

Evidence: crates/unastar/src/entity/mob/persistence/mod.rs (`Exchanged`, `note_exchanges`, `unsaved_chunks`), crates/unastar/src/server/autosave/tests.rs (`an_item_passed_between_a_player_and_a_mob_is_stored_once`, `a_mob_killed_during_a_pass_is_not_stored_beside_its_loot`, `a_leash_knot_is_saved_once`), crates/unastar/src/server/autosave/tests/loose.rs (`an_item_thrown_or_picked_up_during_a_pass_is_stored_once`)

### Requirement: An item in a mob's care is saved with it
An item a mob took and has not put on yet, and a trade it owes, SHALL be saved with it.

#### Scenario: Piglin with a helmet in its hands
- **WHEN** a piglin that took a golden helmet and owes a trade is saved and loaded before it put it on
- **THEN** it still has the helmet to put on and still owes the trade

Evidence: crates/unastar/src/entity/mob/gear/persist.rs, crates/unastar/src/entity/mob/persistence/tests.rs (`an_item_in_a_mobs_care_survives_a_reload`)

### Requirement: A chunk with an unsaved exchange waits for the next pass
A chunk whose grace period is over SHALL stay loaded until a pass has copied it when, since its last copy, a block or container in it changed, an actor in it gave or took something, something dropped in it, or an actor stored with it died or was picked up. A chunk that only changed by itself (random ticks, liquids, fire, weather) MUST unload with a write of its own. The generated chunks written between passes MUST leave out one with such an exchange.

#### Scenario: Player who throws an item and walks away
- **WHEN** five diamonds are thrown into a chunk, or picked up from it, and its grace period runs out before the next pass
- **THEN** it does not unload and storage has the five diamonds where they were at the last pass, and after the next pass it unloads

#### Scenario: Chest of a player who left
- **WHEN** a player fills a chest and leaves, and nobody keeps the chunk loaded
- **THEN** the chunk unloads only after the pass that writes both

#### Scenario: Flowing water
- **WHEN** water flows in a chunk that is otherwise saved, and its grace period runs out
- **THEN** it is written and unloads at once

Evidence: crates/unastar/src/server/autosave.rs (`wait_for_pass`, `Autosave::save_untouched`), crates/unastar/src/world/ecs/components.rs (`ChunkFlags::EXCHANGED`), crates/unastar/src/world/ecs/systems.rs (`by_itself`), crates/unastar/src/entity/mob/persistence/mod.rs (`chunks_with_exchanges`), crates/unastar/src/server/autosave/tests/loose.rs (`a_chunk_with_a_thrown_item_unloads_after_the_next_pass`, `a_chunk_something_dropped_in_waits_for_the_pass_without_it`), crates/unastar/src/server/autosave/tests/leave.rs (`a_chest_a_leaver_used_waits_for_the_pass`, `a_chunk_that_changed_by_itself_does_not_wait`)

### Requirement: Who waits for a pass gets one
When more than 256 chunks or more than 256 records of players who left wait for a pass, or any while `autosave.interval_seconds` is 0, a pass SHALL start at once, or right after the one that runs. After a failed pass it MUST NOT start before the next is due, 10 seconds later without an interval.

#### Scenario: No interval
- **WHEN** the interval is 0 and a player leaves, or a chunk that somebody threw an item into runs out of its grace period
- **THEN** a pass writes it, and no other pass follows

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::ask`, `MANY_WAITING`), crates/unastar/src/server/autosave/tests/leave.rs (`a_leaver_asks_for_a_pass_when_none_is_due`), crates/unastar/src/server/autosave/tests/loose.rs (`without_an_interval_a_chunk_that_waits_asks_for_a_pass`)

### Requirement: The closing tick is bounded
The closing tick SHALL copy at most 64 of the chunks in which something may have changed hands, plus the chunks their mobs walked into. While more changed, the pass MUST copy them within the budget first, up to 8 times, and after that it closes without the rest.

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

### Requirement: What changed hands is copied right before the players
A pass SHALL copy the chunks in which something may have changed hands after all others and right before its closing tick, also one in which that happened while it was queued. A chunk that an actor left for one of them MUST wait with it.

#### Scenario: Chest among many chunks with mobs
- **WHEN** a pass has a chest to save that changed, and many chunks with mobs, and a block is placed in one of those before its turn
- **THEN** these two are written after all others

Evidence: crates/unastar/src/server/autosave.rs (`Autosave::close`, `Autosave::save_batch`), crates/unastar/src/server/autosave/tests.rs (`what_changed_hands_is_copied_right_before_the_players`, `a_chunk_a_mob_left_waits_for_the_one_it_went_into`)

### Requirement: A pass encodes a bounded number of actors a tick
Next to its closing tick, a pass SHALL encode at most 256 actors a tick, or one chunk with more mobs than that. The records of items and orbs MUST stay encoded, so that later copies only write the numbers that change into them, and the ones without such a record MUST be encoded over several ticks before their chunk is copied, also before the closing tick. A pass MAY give that up after 400 ticks.

#### Scenario: Pile of items
- **WHEN** 1000 items that nobody saved yet lie in one chunk
- **THEN** no tick of the pass encodes more than 256, and it stores all of them

Evidence: crates/unastar/src/server/autosave.rs (`MAX_ENCODED`, `Autosave::save_batch`, `Autosave::close`), crates/unastar/src/entity/mob/persistence/loose/kept.rs, crates/unastar/src/entity/mob/persistence/loose/tests.rs (`a_kept_record_is_the_one_encoded_now`), crates/unastar/src/server/autosave/tests/loose.rs (`a_pile_of_items_is_saved_bit_by_bit_and_then_left_alone`)

### Requirement: Items that lie there do not make a pass write
A chunk SHALL NOT be written because its items and orbs got older, except in every tenth pass. Their ages MUST be as they are in the save before an unload, in a hold's pass and in the final save.

#### Scenario: Pile left alone
- **WHEN** items lie in a chunk where nothing else changes for ten passes
- **THEN** the first and the tenth pass write it, and the ages stored are those of the last one

Evidence: crates/unastar/src/server/autosave.rs (`PASSES_PER_AGE`), crates/unastar/src/entity/mob/persistence/loose/kept.rs (`Ages`), crates/unastar/src/server/autosave/tests/loose.rs (`a_pile_of_items_is_saved_bit_by_bit_and_then_left_alone`)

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
From `/save hold` to `/save resume` a chunk that changed or that has mobs or stored actors SHALL stay loaded. A generated chunk nobody touched MUST unload without a write. The hold's pass MUST wait for the unload writes in flight. Players who leave MUST wait in memory like the chunks, and count with them towards the end of the hold.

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

### Requirement: A chunk keeps the structures it was generated with
A chunk SHALL carry the names and boxes of the generated structures that reach into it, saved beside it. A record MUST be bounded when read (32 structures, 255 pieces each, boxes within 512 blocks of the chunk). One that is missing or unreadable MUST NOT fail the load: the generator is asked instead, on the thread that loads. Learning them MUST NOT mark a chunk for saving.

#### Scenario: A chunk of an older world
- **WHEN** a chunk without the record is loaded
- **THEN** it knows what the generator says from the seed, and its files are not changed

#### Scenario: A damaged record
- **WHEN** the record is cut short or names a box far from its chunk
- **THEN** the chunk loads and the generator's answer is used

Evidence: crates/unastar/src/world/known_structures.rs, crates/unastar/src/storage/leveldb_world.rs, crates/unastar/src/storage/blazedb.rs, crates/unastar/src/world/generator/pipeline.rs (`complete`)

### Requirement: BDS finds the structures of our chunks
In LevelDB, the structures of the kinds seen in BDS's own record (tag 119) SHALL be saved in that record as BDS lays it out, cut to the chunk, and the other kinds in a record of ours that BDS ignores. No structure SHALL be written to both; where both name one, BDS's counts. BDS's record MUST keep its bytes when what the chunk knows is what it says, in whatever order. In BlazeDB, all are at the end of the chunk's entry.

#### Scenario: A fortress of ours
- **WHEN** a chunk our generator made with a fortress and a mineshaft is saved in LevelDB
- **THEN** BDS's record names the fortress, ours the mineshaft, and loading the chunk gives both

#### Scenario: BDS changed its record
- **WHEN** BDS took a structure out of its record
- **THEN** the chunk does not know it any more

Evidence: crates/unastar/src/storage/bds_structures.rs, crates/unastar/src/storage/leveldb_world.rs

### Requirement: BDS adds no structures to our chunks
BDS adds the structures of its own seed to a saved chunk without a record. A chunk of the Overworld or the Nether that BDS never saved and that has none of the kinds of BDS's record SHALL be saved with one whose only box is inside out, which BDS keeps. It MUST read as no structure. A chunk without the hash of BDS's metadata whose version is not ours is BDS's, and stays so after we saved it.

#### Scenario: BDS opens a world of ours
- **WHEN** a chunk our generator made without a fortress is saved, and BDS loads it under a seed that has one there
- **THEN** the chunk has a record, so that BDS adds no fortress to it

Evidence: crates/unastar/src/storage/bds_structures.rs, crates/unastar/src/storage/leveldb_world.rs

### Requirement: A chunk BDS made has the structures BDS saved
A chunk of a LevelDB world with no record of ours that BDS saved SHALL have the structures of BDS's own record (tag 119), bounded when read, or none when that is missing or unreadable. They MUST NOT be guessed from the seed, as another generator made the chunk. BDS's record MUST stay as it is when the chunk is saved, and one that cannot be read MUST NOT be written over or hidden by ours.

#### Scenario: A fortress of BDS
- **WHEN** a chunk with a fortress is loaded from a world BDS made
- **THEN** it knows the pieces BDS saved, not those of our generator

Evidence: crates/unastar/src/storage/bds_structures.rs, crates/unastar/src/storage/leveldb_world.rs
