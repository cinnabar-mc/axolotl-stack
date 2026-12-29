# Spec Delta

## ADDED Requirements

### Requirement: Bedrock-style Nether and End follow BDS
The Bedrock-style generators of the Nether and the End SHALL shape terrain and biomes as BDS 1.26.51 does at the same seed, from the world seed's own random, and MUST NOT use the Java-exact noise backend of the Overworld (decision 0053). Nether biomes MUST be stored per block column. A chunk of either dimension MUST be a pure function of the seed and its position, whatever was generated before it.

#### Scenario: Terrain at the measured seed
- **WHEN** the 100 Nether and 100 End chunks of the seed-12345 fixtures are generated
- **THEN** at most 9 Nether blocks are rock where BDS has open space or the reverse before caves, and at most 5 End blocks of the main island, its rim and the bare outer island differ

#### Scenario: Biome borders
- **WHEN** the biomes of the 384 Nether chunks in the fixture are generated
- **THEN** at most 15 of their 98,304 block columns have another biome than on BDS

#### Scenario: Any order
- **WHEN** neighbouring chunks are generated forwards in one pipeline and backwards in another that keeps nine chunks
- **THEN** both give the same blocks

Evidence: crates/unastar/src/world/generator/bedrock/nether_noise.rs (`the_terrain_is_that_of_bds`, `the_biomes_are_those_of_bds_to_the_block`), crates/unastar/tests/bedrock_dimensions.rs (`the_end_is_that_of_bds`, `both_dimensions_are_the_same_in_every_order`), docs/decisions/0053-bedrock-terrain-uses-java-exact-noise.md

## MODIFIED Requirements

### Requirement: Generator selected by world config
The world config SHALL select one generator per dimension. `world.generator.kind` selects the Overworld's: `super_flat`, `void_spawn_platform` (with `platform_radius_chunks`), `java` (with `seed`) or `bedrock` (with `seed`). `world.nether.generator` and `world.the_end.generator` take the same kinds; without them the Nether and the End use the generator of the same style and seed, a `super_flat` world the `java` kind with seed 0, and a `void_spawn_platform` world the same platform. A generated column MUST NOT have blocks outside the build range of its dimension. Unknown kinds and unknown fields MUST fail to parse. `WorldGenerator::build` MUST return the chosen generator as `Arc<dyn Generator>`, and every kind MUST run through the same `ChunkPipeline` (decision 0018).

#### Scenario: Every kind round-trips through TOML
- **WHEN** a `WorldConfig` with each of `SuperFlat`, `VoidSpawnPlatform { platform_radius_chunks: 2 }`, `Java { seed: 42 }` and `Bedrock { seed: 42 }` is serialised to TOML and parsed back
- **THEN** the parsed config equals the original

#### Scenario: Expensive generators use the generation pool
- **WHEN** `uses_generation_pool` is asked for each kind
- **THEN** it is `true` for `java` and `bedrock` and `false` for `super_flat` and `void_spawn_platform`

#### Scenario: Nether of a Java-style world
- **WHEN** a Nether column of a `java` world with seed 42 is generated
- **THEN** it equals the Java-style generator's Nether column for seed 42 converted to Bedrock blocks, without the blocks from y 128 up

Evidence: crates/unastar/src/world/mod.rs (`WorldGenerator`, `build`, `uses_generation_pool`), crates/unastar/src/config/tests.rs (`strict_world_variants_still_load_valid_options`), docs/decisions/0018-ship-java-style-and-bedrock-style-generators.md

### Requirement: Generation pool loads before it generates
One `ChunkGenerationWorker` SHALL serve every dimension of a server on a fixed number of worker threads with 16 MiB stacks, and MUST generate a chunk only after an explicit storage miss; a storage read error MUST be returned to the caller and never replaced by generated terrain. A missing chunk outside the bounds of its dimension MUST be generated as all air. A configured thread count of 0 MUST mean every available core but one, clamped to `1..=32`.

#### Scenario: Missing chunk is generated
- **WHEN** the pool is asked for a chunk with no provider
- **THEN** it returns a column for that position with the "loaded" flag `false`

#### Scenario: Missing chunk outside the bounds
- **WHEN** a pool built with `radius` bounds of 1 chunk is asked for chunks inside and outside them
- **THEN** chunks inside are terrain and chunks outside are all air

#### Scenario: Automatic thread count
- **WHEN** `generation_threads(0)` and `generation_threads(3)` are called
- **THEN** the first is one less than the available cores, within `1..=32`, and the second is `3`

#### Scenario: Requests of two dimensions
- **WHEN** the columns (0, 0) of the Overworld and of the Nether are requested together
- **THEN** each request returns a column of its own dimension, and neither is held back because the other is in flight

Evidence: crates/unastar/src/world/ecs/generation_worker.rs (`generation_threads`, `run_worker`, `pool_generates_requested_chunks`, `pool_generates_air_outside_world_bounds`, `auto_thread_count_leaves_a_core_to_the_tick`), crates/unastar/src/world/generator/pipeline.rs (`ChunkPipeline::generate_within`), crates/unastar/src/world/ecs/manager.rs
