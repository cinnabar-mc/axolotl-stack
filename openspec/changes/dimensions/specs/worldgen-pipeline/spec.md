# Spec Delta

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
One `ChunkGenerationWorker` SHALL serve every dimension of a server on a fixed number of worker threads with 16 MiB stacks, and MUST generate a chunk only after an explicit storage miss; a storage read error MUST be returned to the caller and never replaced by generated terrain. A missing chunk outside the bounds of its dimension MUST be generated as all air. A configured thread count of 0 MUST mean half the available cores clamped to `1..=16`.

#### Scenario: Missing chunk is generated
- **WHEN** the pool is asked for a chunk with no provider
- **THEN** it returns a column for that position with the "loaded" flag `false`

#### Scenario: Missing chunk outside the bounds
- **WHEN** a pool built with `radius` bounds of 1 chunk is asked for chunks inside and outside them
- **THEN** chunks inside are terrain and chunks outside are all air

#### Scenario: Automatic thread count
- **WHEN** `generation_threads(0)` and `generation_threads(3)` are called
- **THEN** the first is within `1..=16` and the second is `3`

#### Scenario: Requests of two dimensions
- **WHEN** the columns (0, 0) of the Overworld and of the Nether are requested together
- **THEN** each request returns a column of its own dimension, and neither is held back because the other is in flight

Evidence: crates/unastar/src/world/ecs/generation_worker.rs (`generation_threads`, `run_worker`, `pool_generates_requested_chunks`, `pool_generates_air_outside_world_bounds`, `auto_thread_count_is_bounded`), crates/unastar/src/world/generator/pipeline.rs (`ChunkPipeline::generate_within`), crates/unastar/src/world/ecs/manager.rs
