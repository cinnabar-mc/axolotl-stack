## ADDED Requirements

### Requirement: Query compiled server capabilities
`unastar --capabilities` SHALL print one compact JSON object to stdout and exit with status 0 before loading configuration or starting the server. It MUST report the protocol number, game version and the generator and transport names accepted by this build.

#### Scenario: Probe an unconfigured server
- **WHEN** `UNASTAR_CONFIG` points into a missing directory and the binary receives `--capabilities`
- **THEN** it creates no files and reports `protocol`, `game_version`, `runtime_data`, `generators` and `transports`
- **AND** the generators are `super_flat`, `void_spawn_platform`, `runtime_overworld` and `bedrock`, plus `java` with `java-worldgen`

Evidence: crates/unastar/src/main.rs, crates/unastar/tests/capabilities.rs

## MODIFIED Requirements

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
