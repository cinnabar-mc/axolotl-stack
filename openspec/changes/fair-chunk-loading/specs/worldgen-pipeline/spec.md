## MODIFIED Requirements

### Requirement: Chunk pipeline stages and caches
`ChunkPipeline` SHALL produce each finished chunk from per-chunk proto stages plus decoration of the 3x3 origins around it, and MUST generate each proto at most once per position while it is cached. Independent replay MUST share active builds, retire results after all distinct consumers finish and limit idle results by count and bytes per dimension. `generate` MUST convert source-native blocks to Bedrock state ids exactly once, at the end, returning an `io::Error` when an actor is unrepresentable.

#### Scenario: Protos generated once
- **WHEN** a pipeline generates chunk (0,0) and then chunk (1,0)
- **THEN** the generator built 25 protos for the first chunk and only 5 more for the second

#### Scenario: Decoration spills into neighbours
- **WHEN** decoration of one origin writes across the +x/+z chunk border
- **THEN** the write appears in the neighbouring finished chunk

#### Scenario: Generators without decoration
- **WHEN** `decorates()` is false, including runtime packs with no bound rules
- **THEN** the 3x3 decoration stage is skipped and supplied column biomes take precedence over proto quarts

#### Scenario: Tiled replay
- **WHEN** a 101×101 tile is generated once
- **THEN** proto builds stay below 105% of the 105×105 footprint and completed interior journals are released

Evidence: crates/unastar/src/world/generator/pipeline.rs (`generate`, `generate_native`, `protos_are_generated_once_per_position`, `decoration_spills_into_neighbours_and_is_order_independent`, `heightmap_tracks_writes_in_the_region`, `tiled_replay_builds_each_proto_once_and_releases_consumed_journals`), `crates/unastar/src/world/generator/pipeline/replay.rs` (`duplicate_consumers_and_warmups_leave_other_slots_available`, `pressure_spares_builders_and_readers_and_releases_oversized_values`, `idle_bytes_bound_the_frontier_even_below_capacity`).
