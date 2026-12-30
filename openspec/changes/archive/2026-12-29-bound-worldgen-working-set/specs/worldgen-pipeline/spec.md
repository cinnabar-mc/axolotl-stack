# Spec Delta

## ADDED Requirements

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
