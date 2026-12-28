## MODIFIED Requirements

### Requirement: Generation workers do not wait for a tick
A generation worker SHALL take its next request as soon as it finished the last. Every tick MUST rank the requests that still wait by how near a player wants the chunk, and workers MUST serve them in that order, except that a worker MAY pass over requests that share decorations with a chunk being generated for another of the next 64 requests of equal need. A request MUST NOT be passed over for one that is needed less. A request without a rank, or that nobody waits for any more, MUST be dropped without being generated. The columns a dimension has waiting, generating or generated but not spawned MUST stay within one fixed bound, whether a tick, a storage miss or the game asked for them.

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

#### Scenario: Neighbouring chunks in one queue
- **WHEN** eight workers take requests from rows of adjacent chunks of equal need, and the next 64 requests hold one at least three chunks from every chunk being generated for each of them
- **THEN** no two of them are less than three chunks apart, and a chunk passed over is served first once its neighbours are done, also if their generation panicked

#### Scenario: Only close chunks of the highest need
- **WHEN** each of the next 64 requests of the highest need lies less than three chunks from one being generated
- **THEN** the first of them is served, neither one further back nor one that is needed less

Evidence: crates/unastar/src/world/ecs/generation_worker.rs (`Rank`, `rank`, `pick`, `pick_skips_requests_sharing_decorations_with_in_flight_work`, `waiting_requests_follow_the_latest_ranking`, `concurrent_workers_take_independent_columns_of_the_most_needed`), crates/unastar/src/world/ecs/loader.rs (`ranks_follow_the_view_then_the_way_ahead`), crates/unastar/src/world/ecs/streaming.rs (`MAX_GENERATIONS_AHEAD`), crates/unastar/src/world/ecs/systems.rs (`one_tick_keeps_the_generation_pool_busy_for_hundreds_of_chunks`, `columns_that_left_every_view_are_not_generated`, `missing_columns_of_a_stored_world_stay_within_the_bound`, `requested_columns_wait_for_room_and_come_before_the_views`, `a_dropped_world_leaves_its_waiting_columns_ungenerated`)
