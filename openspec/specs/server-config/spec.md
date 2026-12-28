# server-config Specification

## Purpose
How the `unastar` server binary reads its configuration: the `unastar.toml` file, its embedded default, strict parsing, validation after parsing, and how each table reaches the runtime (`crates/unastar/src/config/`, `crates/unastar/src/server/config.rs`, `crates/unastar/src/world/mod.rs`). Generator selection and the build features generators need are specified in `worldgen-pipeline`; storage behaviour behind the storage keys in `world-storage`; operator and chunk-radius enforcement in `server-authority`. The parity row is `platform.server_config` in `docs/parity/systems.toml`.

## Requirements

### Requirement: Config file location and embedded default
The server SHALL read its configuration from the path in `UNASTAR_CONFIG`, or `unastar.toml` in the working directory when the variable is unset. When that file does not exist, `UnastarConfig::load_or_create` MUST write `DEFAULT_CONFIG_TOML` (the crate's `unastar.toml`, embedded at build time) to the path and load it. A read error other than "not found" MUST fail with `ConfigError::Read`, and a failed write with `ConfigError::WriteDefault`.

#### Scenario: First run
- **WHEN** the config path does not exist and there is no `server.properties`
- **THEN** the file is created with exactly the embedded template and the loaded config equals `UnastarConfig::default()`

Evidence: crates/unastar/src/main.rs, crates/unastar/src/config/mod.rs (`DEFAULT_CONFIG_TOML`, `UnastarConfig::load_or_create`, `ConfigError`), crates/unastar/unastar.toml, crates/unastar/src/config/tests.rs (`generated_and_shipped_configs_load_with_the_same_safe_defaults`)

### Requirement: Shipped samples load as the Rust defaults
The generated file, the crate sample `crates/unastar/unastar.toml`, the workspace-root sample `unastar.toml` and an empty file SHALL all load to the same effective configuration as `UnastarConfig::default()`. A field omitted from any table MUST take its `Default` value. The root sample MUST be a byte-for-byte copy of the crate sample.

#### Scenario: Every sample
- **WHEN** each of the root sample, the crate sample and an empty string is written to the config path and loaded
- **THEN** each serialises identically to `UnastarConfig::default()` and has `server.online_mode = true`

#### Scenario: Root sample is a copy
- **WHEN** the workspace-root `unastar.toml` is compared with the embedded template
- **THEN** the two are byte-identical, comments included

Evidence: crates/unastar/src/config/tests.rs (`generated_and_shipped_configs_load_with_the_same_safe_defaults`, `root_sample_is_a_copy_of_the_embedded_template`), unastar.toml, crates/unastar/unastar.toml

### Requirement: Unknown keys are rejected at every level
Parsing SHALL reject any key not defined by the schema, in the root and in `[server]`, `[world]`, `[world.bounds]` (for each `mode`), `[world.generator]` (for each `kind`), `[gameplay]`, `[autosave]`, `[players]`, `[[spawn_rules]]` and spawn `location`, with `ConfigError::Parse`. Unit variants (`mode = "infinite"`, `kind = "super_flat"`) MUST also reject stray options. The unsupported `[world.storage]` table MUST fail to parse.

#### Scenario: Typos and stray options
- **WHEN** a config contains `[server] online_mod = false`, `[world.bounds] mode = 'infinite'` with `radius_chunks = 2`, `[world.generator] kind = 'super_flat'` with `seed = 42`, or `[world.storage] data_dir = 'custom-worlds'`
- **THEN** loading returns `ConfigError::Parse`

Evidence: crates/unastar/src/config/mod.rs (`deny_unknown_fields`, `deserialize_empty_variant`), crates/unastar/src/world/mod.rs (`WorldBounds`, `WorldGenerator`, `WorldConfig`), crates/unastar/src/config/tests.rs (`unknown_config_keys_are_rejected_instead_of_silently_ignored`, `strict_world_variants_still_load_valid_options`)

### Requirement: Enumerated values parse strictly
`server.default_gamemode` (`survival`, `creative`, `adventure`, `spectator`; default `survival`), `server.difficulty` (`peaceful`, `easy`, `normal`, `hard`), `server.block_network_ids` (`hashed`, `sequential`), `world.storage_provider` (`level_db`, `blaze_db`), `world.bounds.mode` and `world.generator.kind` SHALL accept only their listed lower-case snake_case values and MUST fail to parse with `ConfigError::Parse` otherwise.

#### Scenario: Unknown difficulty
- **WHEN** `[server] difficulty = 'brutal'` is loaded
- **THEN** loading returns `ConfigError::Parse`

#### Scenario: Misspelt or capitalised game mode
- **WHEN** `[server] default_gamemode` is `'creativ'`, `'Creative'`, `'1'` or `''`
- **THEN** loading returns `ConfigError::Parse`

#### Scenario: Game mode reaches the runtime
- **WHEN** `default_gamemode = 'adventure'` is loaded
- **THEN** `server_config().default_gamemode` is `GameMode::Adventure`

#### Scenario: Difficulty reaches the runtime
- **WHEN** no difficulty is set, and then `difficulty = 'hard'`
- **THEN** `server_config().difficulty` is `Easy`, and then `Hard`

Evidence: crates/unastar/src/config/mod.rs (`ServerConfigFile`, `UnastarConfig::server_config`), crates/unastar/src/world/mod.rs (`StorageProvider`), crates/unastar/src/entity/components/player.rs (`GameMode`), crates/unastar/src/config/tests.rs (`default_gamemode_parses_strictly_and_reaches_runtime_configuration`, `difficulty_defaults_to_easy_and_reaches_runtime_configuration`, `storage_settings_reach_runtime_configuration`)

### Requirement: Validation runs after parsing
After a successful parse `load_or_create` SHALL call `UnastarConfig::validate` and return `ConfigError::Validation` on failure. Validation MUST require at least one `[[spawn_rules]]` entry, `server.max_chunk_radius >= 1`, `server.compression_level` in `0..=9`, a non-empty `rect` bound and every spawn rule `location` inside `world.bounds`, and MUST refuse generators the build cannot run (see `worldgen-pipeline`). The unused `server.default_chunk_radius` MUST still load.

#### Scenario: Uncompressed outbound batches
- **WHEN** `compression_level = 0` is configured
- **THEN** validation succeeds and outbound batches use the uncompressed marker after negotiation
- **AND** levels above 9 fail validation

#### Scenario: Radius above the maximum
- **WHEN** a file written before the view distance grant sets `default_chunk_radius = 4` and `max_chunk_radius = 12` (or a default above the maximum)
- **THEN** it loads, `server_config().max_chunk_radius` is 12 (a player gets the radius it requests up to that), and startup logs a warning that `default_chunk_radius` is ignored; `max_players` is not range-checked

#### Scenario: Empty rect bounds
- **WHEN** `[world.bounds] mode = 'rect'` has `min_x = 5` and `max_x = -5`
- **THEN** loading returns `ConfigError::Validation` naming `world.bounds`

#### Scenario: Fixed spawn outside the bounds
- **WHEN** bounds are `radius` with `radius_chunks = 2` and a spawn rule has `location = { x = 48.0, y = 17.0, z = 0.5 }`
- **THEN** loading returns `ConfigError::Validation` naming `world.bounds`

#### Scenario: Default world without Java templates
- **WHEN** the default config is loaded by a build without `java-worldgen`
- **THEN** it validates and selects `super_flat`

#### Scenario: Explicit Java world without Java templates
- **WHEN** a config with `world.generator.kind = 'java'` is loaded by a build without `java-worldgen`
- **THEN** loading returns `ConfigError::Validation` whose message names `java-worldgen`, `UNASTAR_JAVA_DATA_DIR` and `UNASTAR_JAVA_SERVER_JAR`

Evidence: crates/unastar/src/config/mod.rs (`UnastarConfig::validate`, `ServerConfigFile::default_chunk_radius`), crates/unastar/src/server/runtime.rs (`UnastarServer::new`), crates/unastar/src/config/tests.rs (`compression_level_accepts_zero_and_rejects_ten`, `legacy_default_chunk_radius_still_loads`, `java_world_requires_the_java_worldgen_feature`, `bedrock_without_packs_requires_the_build_time_feature`, `empty_rect_world_bounds_are_refused`, `fixed_spawn_locations_outside_the_world_bounds_are_refused`)

### Requirement: Online mode is on unless explicitly disabled
`server.online_mode` SHALL default to `true` in the Rust default, the embedded template and the root sample; offline mode MUST require an explicit `online_mode = false`. `online_mode`, `allow_legacy_auth` (default `true`), `encryption_enabled` (default `true`) and `require_resource_packs` (default `false`) MUST be passed unchanged to the jolyne listener.

#### Scenario: Explicit opt-out
- **WHEN** `[server] online_mode = false` is loaded
- **THEN** `server.online_mode` is `false`

Evidence: crates/unastar/src/config/mod.rs (`ServerConfigFile::default`), crates/unastar/src/server/runtime.rs (`run`, `BedrockListenerConfig`), crates/unastar/src/config/tests.rs (`offline_mode_requires_an_explicit_opt_out`, `generated_and_shipped_configs_load_with_the_same_safe_defaults`)

### Requirement: Listener address and player limit
The RakNet listener SHALL bind `server.bind_address`, which MUST default to the loopback address `127.0.0.1:19132` so a default run opens no public port. `server.motd` and `server.max_players` MUST be advertised in the server status; `max_players` (at least 1) also MUST size the connection gate, which with the per-session inbound queues in `server-authority` caps queued inbound packets at `max_players × 512`.

#### Scenario: Default bind
- **WHEN** the server starts with the default configuration
- **THEN** it listens on `127.0.0.1:19132` and advertises `Unastar Server` with a limit of 20

Evidence: crates/unastar/src/config/mod.rs (`ServerConfigFile::default`), crates/unastar/src/server/config.rs (`ServerConfig::default`), crates/unastar/src/server/runtime.rs (`run`), crates/jolyne/tests/raknet_listener.rs (`listener_advertises_status_and_enforces_max_players`)

### Requirement: World bounds are inclusive chunk ranges
`world.bounds` SHALL be `infinite`, `radius` (`radius_chunks`: every chunk with `|x|` and `|z|` at most the radius) or `rect` (`min_x..=max_x`, `min_z..=max_z`), all in chunk coordinates and inclusive. Every generator, inline or on the generation pool, MUST produce an all-air chunk for a position outside the bounds instead of terrain. A chunk already in storage MUST load as stored, inside or outside the bounds.

#### Scenario: Radius bounds
- **WHEN** bounds are `radius` with `radius_chunks = 2`
- **THEN** chunk (2, -2) is inside and chunk (3, 0) is outside

#### Scenario: Pool generator outside the bounds
- **WHEN** a `java` or `bedrock` world's generation pool is asked for a chunk outside the bounds that is not in storage
- **THEN** it returns an all-air chunk

Evidence: crates/unastar/src/world/mod.rs (`WorldBounds::contains`, `contains_block`), crates/unastar/src/world/generator/pipeline.rs (`ChunkPipeline::generate_within`), crates/unastar/src/world/ecs/manager.rs (`generate_chunk`, test `inline_generation_is_air_outside_world_bounds`), crates/unastar/src/world/ecs/generation_worker.rs (`run_worker`, test `pool_generates_air_outside_world_bounds`), crates/unastar/src/config/tests.rs (`world_bounds_contain_their_inclusive_chunk_ranges`, `strict_world_variants_still_load_valid_options`), crates/unastar/unastar.toml (`[world.bounds]` comments)

### Requirement: Storage and player settings reach the runtime
`world.storage_provider`, `world.blazedb_cache_chunks` (default 4096), `world.dimension` (default 0), `world.generation_threads` (default 0) and the `[players]` keys `data_dir` (default `playerdata`), `leveldb_enabled`, `save_on_disconnect` (ignored) and `save_previous_position` (each default `true`) SHALL reach the runtime unchanged. What each one does is specified in `world-storage`.

#### Scenario: Non-default storage
- **WHEN** a config sets `storage_provider = 'blaze_db'`, `blazedb_cache_chunks = 73`, `data_dir = 'custom-playerdata'` and the three player flags to `false`
- **THEN** `server_config().world` and `players` carry exactly those values

Evidence: crates/unastar/src/config/mod.rs (`PlayerStorageConfig`, `UnastarConfig::server_config`), crates/unastar/src/world/mod.rs (`WorldConfig::default`), crates/unastar/src/config/tests.rs (`storage_settings_reach_runtime_configuration`)

### Requirement: BDS's server.properties fills in what unastar.toml leaves out
Each key of a `server.properties` in the working directory that has a meaning here SHALL set the matching key of `unastar.toml`, unless that file sets it itself. A new `unastar.toml` MUST have those keys as comments. A value its key cannot have MUST fail with `ConfigError::Property`. Other keys MUST be named in the log and change nothing, and `default-player-permission-level=operator` MUST NOT be followed. `docs/guides/server-properties.md` lists the keys.

#### Scenario: Ours wins
- **WHEN** `unastar.toml` has `max_players = 3` and `server.properties` has `max-players=50` and `tick-distance=8`
- **THEN** the server takes 3 players and ticks 8 chunks around each

#### Scenario: First run beside a server.properties
- **WHEN** there is no `unastar.toml` and `server.properties` has `max-players=50`
- **THEN** the new `unastar.toml` has `max_players` as a comment and the limit is 50

#### Scenario: Only the port
- **WHEN** `unastar.toml` sets no `bind_address` and `server.properties` has `server-port=19140`
- **THEN** the server listens on `127.0.0.1:19140`, and on no other address of the machine

#### Scenario: Sign-in off
- **WHEN** `server.properties` turns `online-mode` off, or `unastar.toml` does
- **THEN** every start warns that anybody can join under any name, and names that file

#### Scenario: A guard is overruled
- **WHEN** `unastar.toml` overrules `online-mode`, `allow-list` or `default-player-permission-level`
- **THEN** the log has a warning; other overruled keys and every value taken are told as information

#### Scenario: Everybody an operator
- **WHEN** `server.properties` has `default-player-permission-level=operator`
- **THEN** newcomers are members and the log says so

Evidence: crates/unastar/src/config/properties.rs, crates/unastar/src/config/properties/tests.rs, crates/unastar/tests/packs_loopback.rs

### Requirement: level-seed is for a new world
`level-seed` of `server.properties` SHALL give a world its seed only when `unastar.toml` has none and the world has no `level.dat`; a world that exists MUST keep the seed saved there.

#### Scenario: Another seed for an old world
- **WHEN** a world saved with seed 5 starts with `level-seed=77`
- **THEN** its seed is 5

#### Scenario: Empty seed
- **WHEN** `level-seed` is empty and the world is new
- **THEN** a seed is drawn and written to `level.dat` before the server runs, and later starts use it

Evidence: crates/unastar/src/server/world_seed.rs (test `a_world_keeps_the_seed_it_was_made_with`), crates/unastar/src/server/runtime.rs (`UnastarServer::new`)

### Requirement: World name, tick distance and idle players
`server.level_name` (default `default`) SHALL name the world's folder below `worlds/` and MUST be refused when it is not the name of one folder. `server.tick_distance` (default 6) MUST be 4 to 12. A player who does nothing for `server.player_idle_timeout` minutes (default 0: never) MUST be disconnected with reason `Kickedforidle`.

#### Scenario: A name that leads elsewhere
- **WHEN** `level_name` is empty, `..` or contains a slash
- **THEN** loading fails

Evidence: crates/unastar/src/config/mod.rs (`check_level_name`), crates/unastar/src/config/properties/tests.rs (`a_value_a_key_cannot_have_stops_the_start`), crates/unastar/src/server/game/idle.rs, crates/unastar/src/entity/player_life/tests/idle.rs (`who_does_nothing_for_the_timeout_is_kicked`)

### Requirement: Values the file does not expose use fixed defaults
`UnastarConfig::server_config` SHALL take `chunk_unload_ticks` (100 ticks) from `ServerConfig::default()`; the file MUST NOT be able to set it. `server.operators` (default empty) MUST be the starting operator list, matched by proven XUID as specified in `server-authority`, and an entry that is not all digits MUST fail validation; `/op` and `/deop` are not written back to the file.

#### Scenario: Operators from the file
- **WHEN** `operators = ["2535400000000042"]`
- **THEN** a player whose login proved that XUID is an operator when it joins

#### Scenario: A name among the operators
- **WHEN** `operators = ["MobBot"]`
- **THEN** loading the config fails with an error that names `MobBot` and the console's `op` command

Evidence: crates/unastar/src/config/mod.rs (`UnastarConfig::server_config`, `UnastarConfig::validate`), crates/unastar/src/config/tests.rs (`operators_that_are_not_xuids_are_refused`), crates/unastar/src/server/config.rs (`ServerConfig::default`), crates/unastar/src/command/exec/op.rs, crates/unastar/src/server/game/mod.rs (test `configured_operators_are_granted_on_join_by_proven_xuid`)

### Requirement: Spawn rules are evaluated in order
`resolve_spawn_location` SHALL walk `[[spawn_rules]]` top to bottom. A `previous_position` rule MUST use the saved record, then the last-position file, only when its dimension is the world's. A rule with `always_at_location` and a `location` MUST return that location. With no answer, the first rule `location` MUST be used, else the generator's spawn search inside `world.bounds` (pool generators) or the template spawn. Startup MUST fail if the resolved world spawn is outside `world.bounds`.

#### Scenario: Returning player
- **WHEN** a player saved at (33.25, 75, -8.5) in the world's dimension rejoins with the default rule
- **THEN** the resolved spawn is that position

#### Scenario: Template spawn outside the bounds
- **WHEN** a void world whose template spawn is at the origin has `rect` bounds x 10..=12, z 10..=12 and no rule gives a location
- **THEN** `UnastarServer::run` returns an error saying the world spawn is outside `world.bounds`

Evidence: crates/unastar/src/server/connect.rs (`resolve_spawn_location`, tests `spawn_rules_are_evaluated_top_to_bottom`, `without_an_answering_rule_the_first_location_then_the_template_is_used`, `the_generated_spawn_is_inside_the_world_bounds` with `java-worldgen`), crates/unastar/src/server/runtime.rs (`run`), crates/unastar/src/world/generator/spawn.rs (test `the_spawn_search_stays_inside_the_world_bounds`), crates/unastar/src/config/mod.rs (`SpawnRule`, `SpawnLocation`, `PlayerDataStore`), crates/unastar/tests/spawn_bounds.rs (`startup_fails_when_the_world_spawn_is_outside_the_bounds`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`)

### Requirement: Autosave settings
`autosave.interval_seconds` (default 60; 0 turns the periodic save off) and `autosave.saves_per_tick` (default 4) SHALL reach the autosave unchanged. Validation MUST refuse `saves_per_tick = 0` with `ConfigError::Validation` naming the key. What they do is specified in `world-storage`; both values are unastar's, not BDS's.

#### Scenario: Budget of nothing
- **WHEN** `[autosave] saves_per_tick = 0` is loaded
- **THEN** loading returns `ConfigError::Validation` naming `autosave.saves_per_tick`

#### Scenario: Periodic save off
- **WHEN** `[autosave] interval_seconds = 0` is loaded
- **THEN** no pass starts by itself; `/save hold` and `/save resume` still run theirs

Evidence: crates/unastar/src/config/mod.rs (`AutosaveConfig`, `UnastarConfig::validate`), crates/unastar/src/server/autosave.rs (`Autosave::new`), crates/unastar/src/config/tests.rs (`autosave_settings_load_and_need_a_budget`), crates/unastar/src/server/autosave/tests.rs (`without_an_interval_only_a_hold_and_a_resume_save`)
