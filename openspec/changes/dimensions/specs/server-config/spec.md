# Spec Delta

## MODIFIED Requirements

### Requirement: Storage and player settings reach the runtime
`world.storage_provider`, `world.blazedb_cache_chunks` (default 4096), `world.dimension` (default 0; 1 or 2 runs only that dimension, for worlds saved that way), `world.generation_threads` (default 0) and the `[players]` keys `data_dir` (default `playerdata`), `leveldb_enabled`, `save_on_disconnect` and `save_previous_position` (each default `true`) SHALL reach the runtime unchanged. `[world.nether]` and `[world.the_end]` SHALL each accept `enabled` (default `true`), `generator` and `bounds`; without `generator` the dimension uses the one that belongs to `world.generator`, and without `bounds` the End uses `world.bounds` and the Nether the same divided by 8, rounded outwards. Either table together with a `world.dimension` other than 0 MUST be a configuration error. What each one does is specified in `world-storage`.

#### Scenario: Non-default storage
- **WHEN** a config sets `storage_provider = 'blaze_db'`, `blazedb_cache_chunks = 73`, `data_dir = 'custom-playerdata'` and the three player flags to `false`
- **THEN** `server_config().world` and `players` carry exactly those values

#### Scenario: Old config file
- **WHEN** a config written before this change is loaded
- **THEN** it loads, the Overworld is configured as before, and the Nether and the End are enabled

#### Scenario: Nether switched off
- **WHEN** `[world.nether] enabled = false` is set and a player steps into an obsidian frame with flint and steel
- **THEN** no portal appears, and `/execute in nether` finds nothing loaded

Evidence: crates/unastar/src/config/mod.rs (`PlayerStorageConfig`, `UnastarConfig::server_config`), crates/unastar/src/world/mod.rs (`WorldConfig::default`), crates/unastar/src/config/tests.rs (`storage_settings_reach_runtime_configuration`)

### Requirement: Spawn rules are evaluated in order
`resolve_spawn_location` SHALL walk `[[spawn_rules]]` top to bottom. A `previous_position` rule MUST use the saved record, then the last-position file, only when the server runs its dimension; the player then joins in that dimension. All other rules place the player in the Overworld, or in the one dimension of a single-dimension server. A rule with `always_at_location` and a `location` MUST return that location. With no answer, the first rule `location` MUST be used, else the generator's spawn search inside `world.bounds` (pool generators) or the template spawn. Startup MUST fail if the resolved world spawn is outside `world.bounds`.

#### Scenario: Returning player
- **WHEN** a player saved at (33.25, 75, -8.5) in a dimension the server runs rejoins with the default rule
- **THEN** the resolved spawn is that position in that dimension

#### Scenario: Template spawn outside the bounds
- **WHEN** a void world whose template spawn is at the origin has `rect` bounds x 10..=12, z 10..=12 and no rule gives a location
- **THEN** `UnastarServer::run` returns an error saying the world spawn is outside `world.bounds`

Evidence: crates/unastar/src/server/connect.rs (`resolve_spawn_location`, tests `spawn_rules_are_evaluated_top_to_bottom`, `without_an_answering_rule_the_first_location_then_the_template_is_used`, `the_generated_spawn_is_inside_the_world_bounds` with `java-worldgen`), crates/unastar/src/server/runtime.rs (`run`), crates/unastar/src/world/generator/spawn.rs (test `the_spawn_search_stays_inside_the_world_bounds`), crates/unastar/src/config/mod.rs (`SpawnRule`, `SpawnLocation`, `PlayerDataStore`), crates/unastar/tests/spawn_bounds.rs (`startup_fails_when_the_world_spawn_is_outside_the_bounds`), crates/unastar/tests/persistence.rs (`disconnect_reconnect_restores_inventory_and_player_state`)
