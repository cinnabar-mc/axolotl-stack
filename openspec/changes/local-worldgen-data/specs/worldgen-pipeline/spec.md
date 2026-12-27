## MODIFIED Requirements

### Requirement: Config validation refuses generators the build cannot run
`UnastarConfig::validate` SHALL reject a `bedrock` generator when the binary was built without the `bedrock-worldgen` feature, and a `java` generator when the binary was built without `java-worldgen`. The error text MUST name the missing build feature and its local inputs, so a server never starts a world its build cannot generate.

#### Scenario: Bedrock world without the feature
- **WHEN** a config selecting `bedrock` is validated in a build without `bedrock-worldgen`
- **THEN** validation fails with a message naming `--features bedrock-worldgen`, `UNASTAR_JAVA_DATA_DIR` and `UNASTAR_BDS_DIR`
- **AND** with the feature, the same config validates

#### Scenario: Default Java world without templates
- **WHEN** a config that explicitly selects the default Java preset is loaded in a build without `java-worldgen`
- **THEN** loading fails with `ConfigError::Validation` whose message names `java-worldgen`, `UNASTAR_JAVA_DATA_DIR` and `UNASTAR_JAVA_SERVER_JAR`

#### Scenario: Flat world from before generator records
- **WHEN** a legacy flat world opens with implicit secondary dimensions
- **THEN** its Nether and End keep Java terrain with seed 0
- **AND** a build without `java-data` refuses the world before writing a record

#### Scenario: Non-flat BDS world without a generator record
- **WHEN** the server opens a non-flat BDS world with the default config
- **THEN** it uses the Bedrock generator and the seed from `level.dat`
- **AND** a build without `bedrock-worldgen` refuses the world before writing a record

#### Scenario: Legacy Java world without a generator record
- **WHEN** the default config opens non-flat Unastar terrain in any primary dimension
- **THEN** the server restores the Java generator with the seed from `level.dat`
- **AND** a build without `java-worldgen` refuses the world before writing a record

#### Scenario: Saved terrain without level data
- **WHEN** the default config finds saved chunks without a generator record, `level.dat` or a recognizable flat floor
- **THEN** startup fails before writing a generator record

Evidence: crates/unastar/src/config/mod.rs (`validate`), crates/unastar/src/world/mod.rs (`BEDROCK_BUILD_REQUIREMENT`), crates/unastar/src/config/tests.rs (`bedrock_config_requires_the_build_time_pack_feature`, `java_world_requires_the_java_worldgen_feature`, `generated_and_shipped_configs_load_with_the_same_safe_defaults`), crates/unastar/src/world/made_by/tests.rs (`a_legacy_flat_world_keeps_its_java_dimensions`, `a_non_flat_bds_world_requires_the_bedrock_generator`, `legacy_java_terrain_keeps_the_saved_seed_in_every_dimension`, `incomplete_legacy_terrain_stays_unrecorded`, `terrain_without_level_data_refuses_the_flat_default`)

### Requirement: Worldgen data compiles ahead of time into OUT_DIR
Worldgen derived from data SHALL be compiled by build scripts into Rust under `OUT_DIR` and included from there; generated worldgen code MUST NOT be committed and there MUST be no runtime interpreter for vanilla worldgen data. The build scripts MUST declare `rerun-if-changed` for every input they read and `rerun-if-env-changed` for the install variables (decisions 0001, 0002, 0004, 0017).

#### Scenario: Data-free build
- **WHEN** neither terrain generator nor `java-data` is enabled
- **THEN** flat and void worlds run without local game data

#### Scenario: Java toolchain output
- **WHEN** `unastar_noise` builds with `java-data`, including through either terrain generator
- **THEN** its build script parses `worldgen_data/` and `java_data/` under `UNASTAR_JAVA_DATA_DIR`, writes the generated modules and `OUT_DIR/mod.rs`, and the crate includes `OUT_DIR/mod.rs`
- **AND** a missing directory fails the build with a message naming `UNASTAR_JAVA_DATA_DIR`

#### Scenario: Bedrock toolchain output
- **WHEN** `unastar` builds with `bedrock-worldgen`
- **THEN** its build script writes `OUT_DIR/bedrock_worldgen.rs` from `unastar_bedrock_codegen::emit::generate` and `world::generator::bedrock` includes it
- **AND** without the feature the build script does nothing

Evidence: crates/unastar_noise/build.rs, crates/unastar_noise/codegen/emitter/mod.rs (`emit_all`), crates/unastar_noise/src/lib.rs, crates/unastar/build.rs, crates/unastar/src/world/generator/bedrock/mod.rs, docs/decisions/0001-compile-density-functions-to-rust-at-build-time.md, docs/decisions/0002-generate-worldgen-code-in-build-script.md, docs/decisions/0017-compile-worldgen-ahead-of-time-end-to-end.md
