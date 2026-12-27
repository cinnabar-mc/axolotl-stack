## MODIFIED Requirements

### Requirement: Config validation refuses generators the build cannot run
`UnastarConfig::validate` SHALL require a local BDS directory or ZIP for `bedrock` unless baked data is available. An explicit `world.generator.bds_dir` MUST select runtime packs even in a baked build. Only a build without baked data uses `UNASTAR_BDS_DIR` as a default. The `java` kind MUST require `java-worldgen`.

#### Scenario: Bedrock without a pack
- **WHEN** a default build validates `bedrock` without a runtime source
- **THEN** validation names `bds_dir`, `UNASTAR_BDS_DIR` and `bedrock-worldgen`

#### Scenario: Base data and runtime terrain together
- **WHEN** startup has a base data directory and a runtime BDS source
- **THEN** validation checks the path and the server installs base data before binding worldgen biome IDs

#### Scenario: Standalone Nether or End
- **WHEN** a standalone runtime Bedrock dimension has a generator record from a build that used Overworld terrain
- **THEN** startup refuses to replace its terrain or rewrite the record

#### Scenario: Explicit Java world without templates
- **WHEN** a build without `java-worldgen` loads a config selecting `java`
- **THEN** validation names the feature and its Java inputs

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

Evidence: crates/unastar/src/config/mod.rs (`validate`), crates/unastar/src/world/mod.rs (`BEDROCK_BUILD_REQUIREMENT`), crates/unastar/src/config/tests.rs (`bedrock_without_packs_requires_the_build_time_feature`, `java_world_requires_the_java_worldgen_feature`, `generated_and_shipped_configs_load_with_the_same_safe_defaults`), crates/unastar/src/world/made_by/tests.rs (`a_legacy_flat_world_keeps_its_java_dimensions`, `a_non_flat_bds_world_requires_the_bedrock_generator`, `legacy_java_terrain_keeps_the_saved_seed_in_every_dimension`, `incomplete_legacy_terrain_stays_unrecorded`, `terrain_without_level_data_refuses_the_flat_default`)

### Requirement: Worldgen data compiles ahead of time into OUT_DIR
AOT features SHALL compile data into Rust under `OUT_DIR` and declare their file and environment inputs to Cargo. Generated modules MUST stay out of the repository. Runtime generators bind local data at startup independently of those features.

#### Scenario: Data-free build
- **WHEN** no AOT features are enabled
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
