# Spec Delta

## ADDED Requirements

### Requirement: Portals are remembered in the world database
The portals of every dimension SHALL be kept in one level record, in the form BDS 1.26.51 gives it, and MUST be written with the other level records. A record that cannot be read MUST stop the start and MUST be left as it is. A portal whose blocks are gone MUST NOT be used as a destination, and its entry MUST be removed when that is found.

#### Scenario: Restart
- **WHEN** a player builds a portal pair, the server restarts and the player goes through again
- **THEN** it arrives at the same portal and no new one is built

#### Scenario: A portal broken while its chunk was not loaded by this server
- **WHEN** the record names a portal whose blocks are not there
- **THEN** the entry is removed and the next portal in range, or a new one, is used

### Requirement: The dragon fight is saved, and won once
The state of the dragon fight SHALL be saved in the record `TheEnd` in BDS's form, and a world saved by BDS SHALL go on with its fight. After a stop or a crash at any moment the End SHALL have either one dragon of the fight or an open exit portal once a player is in it, never both and never neither, except while a dragon is on its way back; the first reward and the egg MUST NOT be given a second time. A record that is not understood SHALL stop the start instead of being replaced.

#### Scenario: Stopped while the dragon dies
- **WHEN** the server stops ten ticks before a dying dragon is gone, and starts again
- **THEN** it dies on with the experience it had not left yet, and then the portal opens

#### Scenario: A record older than the chunks
- **WHEN** the exit portal is open in the saved chunks and the saved record has the dragon alive
- **THEN** no dragon comes, the fight counts as won, and there is no second egg

#### Scenario: A record from before the arrival
- **WHEN** the arena and its dragon were saved and the record that names them was not
- **THEN** the same portal and the same dragon go on, and nothing is built twice

#### Scenario: Stopped while a dragon is called back
- **WHEN** the server stops during the respawn, and starts again with the four crystals standing
- **THEN** the respawn starts over; without them the exit portal opens

## MODIFIED Requirements

### Requirement: Provider selection and location
At startup the server SHALL open exactly one world provider chosen by `world.storage_provider` (`level_db` by default, or `blaze_db` with `world.blazedb_cache_chunks`) at `worlds/default/db` relative to the working directory, for every dimension the server runs; each call to the provider names the dimension. When the world database, or the player database while `players.leveldb_enabled` is true, cannot be opened, startup MUST fail with an error naming the path; the server MUST NOT run without persistence.

#### Scenario: Default provider
- **WHEN** the server starts with the default configuration
- **THEN** a LevelDB world database is opened at `worlds/default/db` and shared by the chunk managers of all dimensions

#### Scenario: World database open failure
- **WHEN** `worlds/default/db` cannot be opened (a second instance holds the LevelDB lock, or a regular file sits at that path)
- **THEN** `UnastarServer::new` returns `Failed to open world storage at worlds/default/db: ...` and the server does not start

#### Scenario: Player database open failure
- **WHEN** `players.leveldb_enabled` is true and `<players.data_dir>/db` cannot be opened
- **THEN** `UnastarServer::new` returns `Failed to open player storage at <path>: ...` and the server does not start

Evidence: crates/unastar/src/server/runtime.rs (`UnastarServer::new`, `open_world_provider`, tests `a_locked_world_leveldb_fails_to_open`, `an_unopenable_world_blazedb_fails_to_open`), crates/unastar/src/world/mod.rs (`StorageProvider`, `WorldConfig`), crates/unastar/src/config/tests.rs (`storage_settings_reach_runtime_configuration`), crates/unastar/tests/startup_storage.rs (`startup_fails_when_the_world_database_cannot_be_opened`), crates/unastar/tests/startup_player_storage.rs (`startup_fails_when_the_player_database_cannot_be_opened`)

### Requirement: Data3D biomes use the BDS layout
Biomes SHALL be saved as a Data3D value: a 512-byte height map, its heights relative to the lowest block of the dimension, then the biome storages from there up, as many as the dimension has sections (24 in the Overworld, 8 in the Nether, 16 in the End), every section stored up to the last one whose biomes differ from the section below and only the sections above it written as `0xFF` (repeat the previous section), as BDS writes them (quirk "World / storage"). Loading MUST also accept `0xFF` anywhere, and unastar's older network biome layout for values shorter than 512 bytes when it parses exactly. A value of the Nether or the End with more storages than the dimension has sections is one unastar wrote before it ran several dimensions: it MUST be read as 24 sections from y -64, and written in the layout above by the next save. Any other malformed value MUST fail the load.

#### Scenario: Legacy network layout
- **WHEN** a Data3D record holds the LevelChunk network biome encoding
- **THEN** the column loads with those biomes

#### Scenario: Short garbage
- **WHEN** a Data3D record holds 30 bytes that are neither layout
- **THEN** `load_column` returns `Err(StorageError::Deserialization(_))`

#### Scenario: Repeat markers only on top
- **WHEN** a chunk's biomes repeat over some sections and then change above them
- **THEN** every section up to the last change is stored and only the sections above it are `0xFF`

#### Scenario: Nether column saved by BDS
- **WHEN** a Nether column BDS 1.26.51 saved is loaded and saved again unchanged
- **THEN** its biomes at every y are those BDS shows, and the saved value has 8 sections

#### Scenario: Nether column saved by an older unastar
- **WHEN** a Data3D record of dimension 1 has 24 storages
- **THEN** the biomes at y 0 to 127 are those of the fifth to the twelfth storage

Evidence: crates/unastar/src/world/chunk.rs (`encode_biomes_disk`, `decode_biomes_disk`, `DATA3D_HEIGHTMAP_LEN`, tests `data3d_decode_hand_made_blob_with_copy_marker`, `data3d_decode_rejects_malformed_values`, `data3d_round_trips_mixed_biomes_and_writes_heights`, `data3d_has_the_sections_and_heights_of_its_dimension`), crates/unastar/src/storage/leveldb_world.rs (tests `legacy_network_data3d_loads_with_its_biomes`, `short_garbage_data3d_is_an_error`), docs/solutions/storage/data3d-copy-markers-below-a-stored-section-stop-bds.md

### Requirement: Player data is restored before spawn
When `players.leveldb_enabled` is true, player records SHALL be stored in a LevelDB database at `<players.data_dir>/db`, keyed by the 16 UUID bytes, as JSON `PlayerData`. A record MUST be loaded and validated during login and applied when the player entity spawns, before the initial inventory is sent: position, rotation, dimension, game mode, every inventory with the cursor and UI slots, held slot, enchanting seed, health, hunger, experience and air. The dimension saved MUST be the one the player is in, and the spawn point MUST be saved with its own dimension. Fields added later MUST default when missing.

#### Scenario: Disconnect and reconnect
- **WHEN** a player's position, rotation, adventure mode, inventory slot 8 (17 diamonds), damaged helmet, offhand torches, held slot, health 13/24, hunger and experience are saved and the player joins again
- **THEN** every value is restored and the first main-inventory `InventoryContent` shows 17 items in slot 8

#### Scenario: First join
- **WHEN** no record exists for the UUID
- **THEN** `load_player_data` returns `Ok(None)` and first-join defaults apply

#### Scenario: Air supply
- **WHEN** a player saved with 39 ticks of air joins on land
- **THEN** its join `SetActorData` says 300 and the first update after it carries `BREATHING` and 43

#### Scenario: Saved in the Nether
- **WHEN** a player leaves in the Nether and joins again
- **THEN** `StartGame` names the Nether and the player stands where it left

Evidence: crates/unastar/src/storage/leveldb_player.rs, crates/unastar/src/storage/provider.rs (`PlayerData`, `StoredItemStack::restore`), crates/unastar/src/server/connect.rs (`load_player_data`), crates/unastar/src/server/game/mod.rs (`spawn_player`, `restore_items`, `player_record`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`), crates/unastar/src/server/game/inventory/stations/tests/world.rs (`a_leaving_player_gets_its_station_items_and_seed_back`), crates/unastar/src/entity/player_life/tests/actor_data.rs (`a_rejoining_player_keeps_its_air`, `the_saved_record_keeps_the_air`)
