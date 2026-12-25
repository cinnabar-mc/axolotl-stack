## ADDED Requirements

### Requirement: Autosave settings
`autosave.interval_seconds` (default 60; 0 turns the periodic save off) and `autosave.saves_per_tick` (default 4) SHALL reach the autosave unchanged. Validation MUST refuse `saves_per_tick = 0` with `ConfigError::Validation` naming the key. What they do is specified in `world-storage`; both values are unastar's, not BDS's.

#### Scenario: Budget of nothing
- **WHEN** `[autosave] saves_per_tick = 0` is loaded
- **THEN** loading returns `ConfigError::Validation` naming `autosave.saves_per_tick`

#### Scenario: Periodic save off
- **WHEN** `[autosave] interval_seconds = 0` is loaded
- **THEN** no pass starts by itself; `/save hold` and `/save resume` still run theirs

Evidence: crates/unastar/src/config/mod.rs (`AutosaveConfig`, `UnastarConfig::validate`), crates/unastar/src/server/autosave.rs (`Autosave::new`), crates/unastar/src/config/tests.rs (`autosave_settings_load_and_need_a_budget`), crates/unastar/src/server/autosave/tests.rs (`without_an_interval_only_a_hold_and_a_resume_save`)

## MODIFIED Requirements

### Requirement: Unknown keys are rejected at every level
Parsing SHALL reject any key not defined by the schema, in the root and in `[server]`, `[world]`, `[world.bounds]` (for each `mode`), `[world.generator]` (for each `kind`), `[gameplay]`, `[autosave]`, `[players]`, `[[spawn_rules]]` and spawn `location`, with `ConfigError::Parse`. Unit variants (`mode = "infinite"`, `kind = "super_flat"`) MUST also reject stray options. The unsupported `[world.storage]` table MUST fail to parse.

#### Scenario: Typos and stray options
- **WHEN** a config contains `[server] online_mod = false`, `[world.bounds] mode = 'infinite'` with `radius_chunks = 2`, `[world.generator] kind = 'super_flat'` with `seed = 42`, or `[world.storage] data_dir = 'custom-worlds'`
- **THEN** loading returns `ConfigError::Parse`

Evidence: crates/unastar/src/config/mod.rs (`deny_unknown_fields`, `deserialize_empty_variant`), crates/unastar/src/world/mod.rs (`WorldBounds`, `WorldGenerator`, `WorldConfig`), crates/unastar/src/config/tests.rs (`unknown_config_keys_are_rejected_instead_of_silently_ignored`, `strict_world_variants_still_load_valid_options`)
