# worldgen-pipeline Specification

## Purpose
World generation for `unastar`: the Java-style and Bedrock-style generators behind one `Generator` trait and `ChunkPipeline` (`crates/unastar/src/world/generator/`), runtime and ahead-of-time (AOT) Java data (`crates/unastar_noise`) and runtime and AOT BDS packs (`crates/unastar_bedrock_codegen`). It covers build inputs, compilation, generator selection, determinism, caching and the fixture, hash and performance gates. What vanilla worldgen does is catalogued in `docs/parity/worldgen.toml`, `docs/quirks/java.md` and `docs/quirks/bds.md`; the reasons are decisions 0001-0005, 0017-0019, 0026-0032 and 0034 (proposed) in `docs/decisions/`. How `world.bounds` is configured is specified in `server-config`. The parity catalog itself is specified in `parity-catalog`.

## Requirements

### Requirement: Generator selected by world config
`world.generator.kind` SHALL select `super_flat` (default), `void_spawn_platform`, `java`, `runtime_overworld` or `bedrock`. Unknown kinds and fields MUST fail to parse. `WorldGenerator::build` MUST return the chosen generator as `Arc<dyn Generator>`. Every kind runs through the same `ChunkPipeline` (decision 0018).

#### Scenario: Every kind round-trips through TOML
- **WHEN** a `WorldConfig` with each of `SuperFlat`, `VoidSpawnPlatform { platform_radius_chunks: 2 }`, `Java { seed: 42 }`, `RuntimeOverworld { seed: 42 }` and `WorldGenerator::bedrock(42)` is serialised to TOML and parsed back
- **THEN** the parsed config equals the original

#### Scenario: Expensive generators use the generation pool
- **WHEN** `uses_generation_pool` is asked for each kind
- **THEN** it is `true` for `java`, `runtime_overworld` and `bedrock` and `false` for `super_flat` and `void_spawn_platform`

Evidence: crates/unastar/src/world/mod.rs (`WorldGenerator`, `build`, `uses_generation_pool`), crates/unastar/src/config/tests.rs (`strict_world_variants_still_load_valid_options`), docs/decisions/0018-ship-java-style-and-bedrock-style-generators.md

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

### Requirement: Runtime Overworld terrain and Bedrock decoration
A runtime Overworld SHALL compile Java 1.21.11 density functions, splines and noise for its seed from `java_data_dir` or `java_server_jar`. When neither is set, it MUST use `UNASTAR_JAVA_DATA_DIR` and `UNASTAR_JAVA_SERVER_JAR`. The verified game JAR supplies registries when present. A climate report supplies 3D biomes. Without one the generator uses plains. Settlement, generation and spawn search MUST share live tables only for matching inputs and seed.

#### Scenario: Launcher probes a default build
- **WHEN** `unastar --capabilities` runs without installed packs
- **THEN** it reports `super_flat`, `void_spawn_platform`, `runtime_overworld` and `bedrock`
- **AND** builds with `java-worldgen` also advertise `java`

#### Scenario: Combined runtime world
- **WHEN** a new `bedrock` Overworld has runtime BDS packs and Java inputs
- **THEN** the pack applies supported surfaces, ores, features and structure templates over the Java terrain, and spawn search uses the finished chunks within bounds
- **AND** the Nether and End do not use Overworld density tables

#### Scenario: One data source
- **WHEN** a new runtime `bedrock` world has no Java inputs
- **THEN** the server logs the choice and uses standalone BDS terrain

#### Scenario: Java terrain alone
- **WHEN** a config selects `runtime_overworld`
- **THEN** startup requires Java inputs and produces undecorated Overworld terrain

#### Scenario: Failed startup
- **WHEN** the selected runtime inputs are invalid, or a saved runtime Bedrock Overworld would switch between standalone and Java terrain
- **THEN** startup fails before writing a generator record

Evidence: crates/unastar/src/world/generator/bedrock/runtime/tests.rs, crates/unastar/src/world/generator/runtime.rs, crates/unastar_noise/tests/runtime.rs

### Requirement: Startup cache
After a successful start the server SHALL keep the Overworld resources of a verified Java JAR and the spawn found in generated terrain in `UNASTAR_CACHE_DIR`, by default `.unastar-cache` beside the world. An empty variable MUST turn this off. A kept value MUST be used only for the same inputs, configuration and server binary, and MUST give what an uncached start gives. The state of the cache MUST NOT stop a start.

#### Scenario: Unchanged inputs
- **WHEN** a server starts again with the same JAR, packs, configuration and binary
- **THEN** it reads the cached files instead of the JAR and the terrain search, and does not write them again

#### Scenario: Changed input
- **WHEN** the JAR, a pack file, a Java resource, the seed, the generator's version, the bounds or the binary changed
- **THEN** the server derives the value anew and replaces the file, after verifying the SHA-256 of a JAR it reads

#### Scenario: Unusable cache
- **WHEN** a cache file is damaged, cut off or larger than expected, or the folder cannot be written
- **THEN** the server starts as without a cache, and logs a warning when it cannot write

#### Scenario: Whole file with unusable resources
- **WHEN** kept Java resources pass their checksum but do not compile
- **THEN** the server logs a warning, reads and verifies the JAR, and replaces the file

#### Scenario: Failed startup
- **WHEN** startup fails, or `unastar --capabilities` runs
- **THEN** no cache file was written

Evidence: crates/unastar-packs/src/cache.rs, crates/unastar_noise/src/runtime/input.rs (`kept_resources_make_the_same_terrain_bit_for_bit`, `a_changed_jar_is_verified_again`, `a_damaged_cache_falls_back_to_the_jar`, `kept_resources_that_do_not_compile_are_read_from_the_jar_again`), crates/unastar/src/world/generator/runtime.rs (`a_kept_spawn_follows_the_terrain_the_seed_and_the_bounds`), crates/unastar/src/world/generator/bedrock/runtime/tests.rs (`each_version_of_a_seed_keeps_its_own_spawn`), crates/unastar/tests/startup_cache.rs, crates/unastar/tests/capabilities.rs

### Requirement: Unknown Java data constructs fail the build
The Java toolchain SHALL parse vanilla data into closed, typed IR and MUST fail generation on an unknown feature type, placement modifier, config field, structure field, density-function reference or block actor id, never skipping it or substituting a default. A density input that would lose its vertical coordinate in a 2D cache MUST fail rather than sample at Y=0 (decision 0003).

#### Scenario: Unknown feature data
- **WHEN** the feature parser reads an unknown feature type, an unknown placement modifier or an unknown config field
- **THEN** parsing returns an error naming the offending item

#### Scenario: Missing density reference
- **WHEN** a density function references a name that does not exist
- **THEN** emission fails instead of emitting a zero-valued node

#### Scenario: Blended noise in a 2D cache
- **WHEN** `OldBlendedNoise` would be lowered into a flat or column cache, directly or inline
- **THEN** emission fails

Evidence: crates/unastar_noise/codegen/parser/feature.rs, crates/unastar_noise/codegen/parser/structure.rs, crates/unastar_noise/tests/feature_ir.rs (`unknown_feature_type_is_rejected`, `unknown_placement_modifier_is_rejected`, `unknown_config_field_is_rejected`, `inline_object_errors_keep_their_cause`), crates/unastar_noise/tests/density_ir.rs (`missing_density_reference_is_not_fabricated_as_zero`, `blended_flat_cache_rejects_lost_vertical_coordinates`, `blended_column_cache_rejects_lost_vertical_coordinates`), crates/unastar_noise/tests/template_block_entities.rs (`unknown_actor_and_malformed_lifted_fields_fail_clearly`), docs/decisions/0003-drive-java-worldgen-from-pinned-data.md

### Requirement: Bedrock data comes from a local BDS install and fails closed
With `bedrock-worldgen`, the build SHALL read feature rules, features and biomes from the BDS 1.26.51 install named by `UNASTAR_BDS_DIR` and block identities from the protocolgen native data. A missing variable, unreadable layout, missing native data, unknown key or pass, unknown legacy block value, or reachable built-in feature with no Rust implementation MUST fail the build with a message (decision 0026).

#### Scenario: Variable not set
- **WHEN** `unastar` is built with `bedrock-worldgen` and `UNASTAR_BDS_DIR` unset
- **THEN** the build panics with a message naming `UNASTAR_BDS_DIR` and the expected server directory layout

#### Scenario: Unknown feature-rule key
- **WHEN** a feature rule has an unknown key under `conditions` or an unknown `placement_pass`
- **THEN** `FeatureRule::parse` returns an error naming the key

#### Scenario: Install tests without an install
- **WHEN** `cargo test -p unastar_bedrock_codegen` runs without `UNASTAR_BDS_DIR`
- **THEN** the install tests print a skip message and pass; with it, every document parses, every reachable feature resolves and the whole stack compiles to parseable Rust

Evidence: crates/unastar/build.rs, crates/unastar_bedrock_codegen/src/model.rs (`reachable_features`), crates/unastar_bedrock_codegen/src/builtin.rs, crates/unastar_bedrock_codegen/src/ir.rs (`unknown_keys_and_passes_are_rejected`), crates/unastar_bedrock_codegen/src/blocks.rs (`unknown_legacy_values_fail`), crates/unastar_bedrock_codegen/tests/bds_install.rs (`resolves_the_1_26_51_stack`, `every_document_parses_and_every_reachable_feature_resolves`, `the_whole_stack_compiles_to_parseable_rust`), docs/decisions/0026-bedrock-features-from-the-bds-install.md

### Requirement: Local game assets stay out of the repository
Java structure templates SHALL be embedded only by `java-templates` (forwarded by `java-worldgen`). Runtime Java terrain MUST NOT require embedded templates. Neither AOT nor runtime inputs from game installations may be committed.

#### Scenario: Templates feature without a jar
- **WHEN** `unastar_noise` builds with `java-templates` and `UNASTAR_JAVA_SERVER_JAR` unset
- **THEN** the build panics with a message naming the variable and the Java 1.21.11 server jar

#### Scenario: Build without templates
- **WHEN** `unastar_noise` builds without `java-templates`
- **THEN** the embedded template table is empty and `TEMPLATES_EMBEDDED` is `false`

Evidence: crates/unastar_noise/build.rs, crates/unastar_noise/codegen/templates.rs, crates/unastar_noise/Cargo.toml, crates/unastar/Cargo.toml, docs/decisions/0024-do-not-commit-eula-derived-artefacts.md

### Requirement: Chunk pipeline stages and caches
`ChunkPipeline` SHALL produce each finished chunk from per-chunk proto stages plus decoration of the 3x3 origins around it, and MUST generate each proto at most once per position while it is cached. The proto and decoration caches MUST be bounded single-flight FIFO caches (default capacity 1024). `generate` MUST convert source-native blocks to Bedrock state ids exactly once, at the end, returning an `io::Error` when an actor is unrepresentable.

#### Scenario: Protos generated once
- **WHEN** a pipeline generates chunk (0,0) and then chunk (1,0)
- **THEN** the generator built 25 protos for the first chunk and only 5 more for the second

#### Scenario: Decoration spills into neighbours
- **WHEN** decoration of one origin writes across the +x/+z chunk border
- **THEN** the write appears in the neighbouring finished chunk

#### Scenario: Generators without decoration
- **WHEN** `decorates()` is false, including runtime packs with no bound rules
- **THEN** the 3x3 decoration stage is skipped and supplied column biomes take precedence over proto quarts

Evidence: crates/unastar/src/world/generator/pipeline.rs (`ChunkCache`, `DEFAULT_PROTO_CACHE`, `generate`, `generate_native`, `protos_are_generated_once_per_position`, `decoration_spills_into_neighbours_and_is_order_independent`, `heightmap_tracks_writes_in_the_region`)

### Requirement: Independent generators are a pure function of seed and position
Generators whose `decorates_in_order()` is false (Bedrock-style, flat, void) SHALL produce finished chunks that depend only on the seed and chunk position: request order, cache state and worker count MUST NOT change blocks or block actors. This is what makes parallel generation safe for them (decision 0031).

#### Scenario: Reverse request order
- **WHEN** two fresh pipelines for the same Bedrock-style seed generate chunks (6,-4) and (7,-4) in opposite orders
- **THEN** every block of both chunks is identical between the pipelines

#### Scenario: Neighbour actors merge in any order
- **WHEN** chunks (-1,-1) and (0,0) of a generator that places block actors are requested forwards and backwards
- **THEN** both orders give the same actors at the same positions, and repeating a request gives the same result

Evidence: crates/unastar/src/world/generator/pipeline.rs (`decoration_spills_into_neighbours_and_is_order_independent`, `pipeline_merges_proto_and_cached_neighbor_actors_independent_of_request_order`), crates/unastar/tests/bedrock_worldgen.rs (`bedrock_decoration_is_independent_of_chunk_request_order`), docs/decisions/0031-parallel-chunk-generation-is-allowed.md

### Requirement: Java-style decoration runs in one native session
The Java-style generator SHALL report `decorates_in_order()` true and MUST decorate through one mutex-guarded native session where each FEATURES origin completes at most once and sees the writes of origins completed before it. A finished chunk MUST complete its own origin and its eight neighbours first, then promote pending block actors as Java's FULL status does. Output depending on request history is an accepted trade-off (0031); the session's chunks are never evicted (0034, proposed).

#### Scenario: Finished chunk completes its halo
- **WHEN** `generate_native` is called for a chunk of a native generator
- **THEN** the target origin and its eight neighbouring origins are decorated (each once) before the chunk is snapshotted

#### Scenario: FULL actor promotion
- **WHEN** a native chunk with pending actors is finished
- **THEN** its saved actors match the captured Java 1.21.11 FULL-status boundaries in `native_pending_full_actor_save_boundaries_1_21_11.json`

#### Scenario: Request order is part of the output
- **WHEN** the same Java-style seed is generated by two servers that request chunks in different orders or with different worker counts
- **THEN** their chunks may differ, and only the same request order reproduces the same output

Evidence: crates/unastar/src/world/generator/terrain.rs (`decorates_in_order`), crates/unastar/src/world/generator/pipeline.rs (`decorate_origin`, `generate_native`, `native_full_snapshot`), crates/unastar/src/world/generator/pipeline/native.rs (`NativeSession`, `finished_native_actor_saves_match_actual_full_promotion`), crates/unastar/tests/fixtures/native_pending_full_actor_save_boundaries_1_21_11.json, docs/decisions/0031-parallel-chunk-generation-is-allowed.md, docs/decisions/0034-bound-the-java-native-session.md

### Requirement: Generation pool loads before it generates
`ChunkGenerationWorker` SHALL run on a fixed number of worker threads with 16 MiB stacks, and MUST generate a chunk only after an explicit storage miss; a storage read error MUST be returned to the caller and never replaced by generated terrain. A missing chunk outside `world.bounds` MUST be generated as all air. A configured thread count of 0 MUST mean every available core but one, clamped to `1..=32`.

#### Scenario: Missing chunk is generated
- **WHEN** the pool is asked for a chunk with no provider
- **THEN** it returns a column for that position with the "loaded" flag `false`

#### Scenario: Missing chunk outside the bounds
- **WHEN** a pool built with `radius` bounds of 1 chunk is asked for chunks inside and outside them
- **THEN** chunks inside are terrain and chunks outside are all air

#### Scenario: Automatic thread count
- **WHEN** `generation_threads(0)` and `generation_threads(3)` are called
- **THEN** the first is one less than the available cores, within `1..=32`, and the second is `3`

Evidence: crates/unastar/src/world/ecs/generation_worker.rs (`generation_threads`, `run_worker`, `pool_generates_requested_chunks`, `pool_generates_air_outside_world_bounds`, `auto_thread_count_leaves_a_core_to_the_tick`), crates/unastar/src/world/generator/pipeline.rs (`ChunkPipeline::generate_within`), crates/unastar/src/world/ecs/manager.rs

### Requirement: Generation workers do not wait for a tick
A generation worker SHALL take its next request as soon as it finished the last. Every tick MUST rank the requests that still wait by how near a player wants the chunk, and workers MUST serve them in that order. A request without a rank, or that nobody waits for any more, MUST be dropped without being generated. The columns a dimension has waiting, generating or generated but not spawned MUST stay within one fixed bound, whether a tick, a storage miss or the game asked for them.

#### Scenario: More chunks than workers in one tick
- **WHEN** one tick asks for 400 chunks of a world with two workers and no other tick follows
- **THEN** the workers generate 256 of them, and no more until finished columns are spawned

#### Scenario: Chunk that left every view
- **WHEN** a waiting chunk is no longer in or ahead of a player's view, kept or asked for by the game
- **THEN** it is not generated, and it can be asked for again

#### Scenario: Requested chunk without room
- **WHEN** the game asks for a missing chunk while the bound is reached
- **THEN** the request stays loading, and the chunk is queued before those of the views once there is room

#### Scenario: World dropped with chunks waiting
- **WHEN** a world is dropped while its chunks wait and the runtime goes on
- **THEN** no waiting chunk is generated and the workers end

Evidence: crates/unastar/src/world/ecs/generation_worker.rs (`Rank`, `rank`, `waiting_requests_follow_the_latest_ranking`), crates/unastar/src/world/ecs/loader.rs (`ranks_follow_the_view_then_the_way_ahead`), crates/unastar/src/world/ecs/streaming.rs (`MAX_GENERATIONS_AHEAD`), crates/unastar/src/world/ecs/systems.rs (`one_tick_keeps_the_generation_pool_busy_for_hundreds_of_chunks`, `columns_that_left_every_view_are_not_generated`, `missing_columns_of_a_stored_world_stay_within_the_bound`, `requested_columns_wait_for_room_and_come_before_the_views`, `a_dropped_world_leaves_its_waiting_columns_ungenerated`)

### Requirement: The spawn search stays inside the world bounds
For the Java-style and Bedrock-style generators, `ChunkPipeline::find_spawn_within` SHALL centre the spawn search on the chunk inside `world.bounds` nearest to the climate start, and MUST search only chunks from `generate_within`, so chunks outside the bounds are air and the spawn is inside the bounds. Flat and void return a fixed spawn; `server-config` refuses startup when it is outside the bounds.

#### Scenario: Climate start far outside the bounds
- **WHEN** the Java spawn search starts at block (2000, -2000) with `radius` bounds of 2 chunks
- **THEN** the returned spawn lies in a chunk inside the bounds

Evidence: crates/unastar/src/world/generator/pipeline.rs (`find_spawn_within`, `generate_within`), crates/unastar/src/world/generator/spawn.rs (`java_spawn`, test `the_spawn_search_stays_inside_the_world_bounds`), crates/unastar/src/world/mod.rs (`WorldBounds::clamp`), crates/unastar/src/server/connect.rs (test `the_generated_spawn_is_inside_the_world_bounds`, with `java-worldgen`)

### Requirement: Exact output hashes gate optimisations
For each feature-enabled generator, `worldgen_output_hash` SHALL hash every fixture chunk (seed 12345, the 68 positions of `bds_1_26_51_seed_12345.json`) and compare with the committed goldens. A change that alters generated bytes MUST fail it; goldens MUST be updated only with separate correctness evidence, never as a performance exception.

#### Scenario: What the hash covers
- **WHEN** a fixture chunk is hashed
- **THEN** the SHA-256 covers the coordinates, all 24 length-framed disk subchunks and the disk and network biome bytes, and a second SHA-256 covers block actors sorted by position with canonical NBT key order

#### Scenario: Changed bytes
- **WHEN** a change alters any generated block, biome or actor in a fixture chunk
- **THEN** `java_fixture_chunk_bytes_are_unchanged` (with `java-worldgen`) or `bedrock_fixture_chunk_bytes_are_unchanged` (with `bedrock-worldgen`) fails and prints the new hashes

Evidence: crates/unastar/tests/worldgen_output_hash.rs (`java_fixture_chunk_bytes_are_unchanged`, `bedrock_fixture_chunk_bytes_are_unchanged`), crates/unastar/tests/fixtures/worldgen_output_hash_java.json, crates/unastar/tests/fixtures/worldgen_output_hash_bedrock.json
Verified by: `cargo test -p unastar --features java-worldgen,bedrock-worldgen --test worldgen_output_hash` (needs local installs; not run in CI)

### Requirement: Parity metrics ratchet against each generator's own reference
Each generator SHALL be measured against fixtures from its own truth source (Java 1.21.11 worlds for Java-style, BDS 1.26.51 worlds for Bedrock-style), and each metric MUST only move one way: a floor may only rise and an error ceiling only fall, in the same commit as the improvement (decision 0019). Only biome placement of the Java-style generator is gated against the BDS fixture.

#### Scenario: Java-style floors
- **WHEN** `java_style_vs_java_reference` measures seed 12345 finished chunks
- **THEN** it fails if any of `terrain_exact`, `terrain_within_2`, `surface_exact`, `surface_block` or `surface_biome` falls below its floor, or `terrain_mean_abs_error` or `histogram_l1` rises above its ceiling

#### Scenario: Java-style spawn
- **WHEN** the Java-style generator for seed 12345 finds the world spawn
- **THEN** it is exactly (96, 136, -32), the Java reference world's spawn

#### Scenario: Bedrock-style ratchets
- **WHEN** `bedrock_style_vs_bds_reference_ratchets` measures the BDS seed-12345 fixture
- **THEN** it fails if a terrain/surface/biome floor is undercut or the terrain or histogram error ceiling is exceeded

Evidence: crates/unastar/tests/worldgen_parity.rs (`java_style_vs_java_reference`, `java_style_biomes_vs_bds_reference`, `java_style_protos_vs_java_reference`, `java_style_spawn_matches_java_reference`), crates/unastar/tests/bedrock_worldgen.rs (`bedrock_style_vs_bds_reference_ratchets`, `foundation_matches_observed_bds_layer_boundaries`, `frozen_ocean_temperature_patches_ratchet_against_bds`), crates/unastar/src/world/generator/parity.rs, crates/unastar/tests/fixtures/java_1_21_11_seed_12345.json, crates/unastar/tests/fixtures/bds_1_26_51_seed_12345.json, docs/decisions/0019-gate-generators-with-fixtures-and-ratchets.md
Verified by: `cargo run -p unastar --example worldgen_parity_report`; Bedrock reference controls are produced with `tools/bds-worldgen-controls`

### Requirement: Allocation ratchet for generation performance
`worldgen_bench --ratchet <file>` SHALL compare a serial, stage-enabled run (`worldgen-profile`) against a committed ceiling and MUST fail if the total or any stage's allocation count or requested bytes increase. The ceiling MUST match kind, seed, chunk count, build profile and stage mode, or the comparison is refused. Wall time MUST be recorded but never gated.

#### Scenario: Allocation regression
- **WHEN** a change makes any stage allocate more often or request more bytes than `tools/worldgen-perf/ratchet-java.json` (or `ratchet-bedrock.json`)
- **THEN** `worldgen_bench --kind java --json --ratchet tools/worldgen-perf/ratchet-java.json` fails

Evidence: crates/unastar/examples/worldgen_bench.rs, tools/worldgen-perf/ratchet-java.json, tools/worldgen-perf/ratchet-bedrock.json, tools/worldgen-perf/README.md
Verified by: `tools/worldgen-perf`

### Requirement: Single native Java-exact numeric backend
The AOT noise layer SHALL provide the native Java-exact numeric backend (`NoiseRegistry::with_router_settings`). The Java-style generator and the Bedrock-style shared terrain MUST both use the native backend; the Bedrock-style core skips Java's structure starts and beardifier and keeps its own biome lookup (decision 0053, superseding 0032; the retired calibrated backend has been removed).

#### Scenario: Native backend matches captured Java bits
- **WHEN** the native registry samples legacy climate, blended noise or modern octave sums at the pinned seeds and positions
- **THEN** scalar and SIMD results equal the captured Java 1.21.11 bit patterns

#### Scenario: Backend per generator
- **WHEN** a `JavaGenerator` is built with `JavaGenerator::new(seed)` or `JavaGenerator::for_bedrock_shared_terrain(seed)`
- **THEN** both use the native backend from `NoiseRegistry::with_router_settings`; the first decorates in order, the second generates no Java structure starts

Evidence: crates/unastar/src/world/generator/density/types.rs (`with_router_settings`, `NativeNoiseRegistry`, `legacy_java_climate_matches_native_scalar_and_simd_bits`, `java_blended_simd_preserves_scalar_bits_across_smear_and_height_boundaries`, `native_modern_router_uses_exact_octave_persistence`), crates/unastar/src/world/generator/terrain.rs (`TerrainBackend`, `for_bedrock_shared_terrain`), crates/unastar/src/world/generator/terrain/native.rs (`overworld_native_cells`), crates/unastar_noise/src/native_density.rs (`native_float_spline_segments_preserve_measured_bits`), docs/decisions/0053-bedrock-terrain-uses-java-exact-noise.md

### Requirement: Runtime packs release binding data
After binding, the runtime generator SHALL release source feature documents, the parsing palette and templates unused by bound features.

#### Scenario: Large unused feature field
- **WHEN** a warmed server binds a second one-biome pack containing a 256 KiB unused feature field
- **THEN** the install retains less than 64 KiB across loader threads

#### Scenario: Unused structure
- **WHEN** a validated install contains a marker feature and a structure used only by an unused pool
- **THEN** only the marker template remains and it still places after the pack files are removed

Evidence: crates/unastar/tests/perf_budgets.rs (`runtime_pack_retained_bytes`), crates/unastar/src/world/generator/bedrock/runtime/tests.rs (`validated_assets_survive_removal_and_decorate_supplied_terrain`)

### Requirement: Finished columns count until spawn
Direct requests, views, prefetches and ticking areas SHALL count ready columns without a generation slot against the read budget until dequeue. Spawning MUST stop before starting another column after 4 ms and resume in FIFO order.

#### Scenario: No time left to spawn
- **WHEN** all read slots were used for inline generation and every column awaits spawn
- **THEN** the next streaming pass starts no more reads
- **AND** taking one column admits one replacement

#### Scenario: A direct request waits for a read slot
- **WHEN** the game requests a column with all read slots occupied
- **THEN** the request waits and takes the first free slot before a competing view

Evidence: crates/unastar/src/world/ecs/systems.rs (`ready_columns_keep_their_read_budget_until_spawn`, `requested_reads_wait_for_room_and_come_before_views`), crates/unastar/src/world/ecs/streaming.rs (`spawn_budget_preserves_fifo_and_pool_slots`)
