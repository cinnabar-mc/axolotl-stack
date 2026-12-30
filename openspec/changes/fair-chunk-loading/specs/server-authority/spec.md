## ADDED Requirements

### Requirement: Fair chunk admission and encoding
Within each load budget Unastar SHALL admit requested columns, views, prefetches and kept terrain in that order. Views MUST share slots by distance and take turns across ticks on ties. Loads without view demand MUST skip network encoding and hashing.

#### Scenario: Short refills
- **WHEN** disjoint stationary views repeatedly share fewer available generation slots than players
- **THEN** all inner 3×3 views complete within nine generations per player plus the pool's outstanding allowance

#### Scenario: A player visits a ticking area
- **WHEN** players enter a previously unviewed ticking area
- **THEN** they share the current revision's network encoding and the column releases it after the last viewer leaves

#### Scenario: A blocked or returning viewer
- **WHEN** a player enters resident terrain without cached network bytes
- **THEN** a full session or transport starts no encodes, and pending snapshots fit the remaining send window and a per-player limit

#### Scenario: Delivery at the end of unload grace
- **WHEN** a column is sent on the final grace tick
- **THEN** it remains loaded through viewer registration and answers the next subchunk request with its terrain

Evidence: `crates/unastar/src/world/ecs/systems.rs` (`short_refills_finish_every_inner_view_before_distant_terrain`, `short_read_refills_rotate_ties_across_ticks`, `a_nearer_admission_preserves_the_turn_among_tied_players`, `stopping_with_one_slot_still_admits_the_centre`, `a_ticking_area_encodes_once_when_two_viewers_arrive`, `blocked_uncached_views_start_no_encodes`, `returning_view_bounds_snapshots_until_they_land`), `crates/unastar/src/server/game/chunks.rs` (`returning_viewer_gets_terrain_after_the_last_grace_tick`), `crates/unastar/tests/perf_budgets.rs` (`blocked_view_work_budget`).
