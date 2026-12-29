## MODIFIED Requirements

### Requirement: Outbound packets are bounded per session
Each joined session SHALL have an outbound queue of 16,384 packets. `PlayerSession::send` and `PlayerSession::share` MUST never block the tick: when the queue is full they MUST drop the packet, count it, and warn on the first drop and every hundredth, unless it is one the session keeps for later. A sender that can try again later (terrain, a mob's whole state) MUST hold back while 1,024 packets wait. Queued packets MUST be flushed as one batch on each tick signal, and a packet that terminates the connection MUST end the network loop after it is sent.

#### Scenario: Slow client
- **WHEN** a session's outbound queue is full and the game sends another packet
- **THEN** `send` returns `false`, `packets_dropped` increases and the tick continues

#### Scenario: A busy tick
- **WHEN** one tick queues thousands of updates for a session
- **THEN** none is dropped, and terrain waits until fewer than 1,024 packets are queued

Evidence: crates/unastar/src/network/outbound.rs (`PACKETS`, `DEFERRABLE_PACKETS`, test `a_busy_tick_fits_and_what_can_wait_does`), crates/unastar/src/entity/components/player.rs (`PlayerSession::send`, `packets_dropped`), crates/unastar/src/network/mod.rs (`run_network_loop`, `terminates_connection`), crates/unastar/src/server/game/mod.rs (test `player_spawn_sets_join_chunk_gate_without_network_io`)

## ADDED Requirements

### Requirement: A packet for several players is encoded once
A packet that goes to several players SHALL be encoded once, off the tick, and its bytes MUST be the ones each session would have made by itself.

#### Scenario: Three viewers
- **WHEN** three sessions send one shared packet
- **THEN** all three put the same encoding into their batches

Evidence: crates/unastar/src/network/outbound.rs (`SharedPacket`, test `a_shared_packet_is_encoded_once_for_all_sessions`), crates/unastar/src/entity/mob/net/network.rs (test `viewers_of_one_cadence_share_a_move`)

### Requirement: A full outbound queue leaves no ghost block
A block or block actor whose change the outbound queue has no room for SHALL be told to the viewer once there is room, as it is then. One in a chunk the player no longer sees MUST NOT be told.

#### Scenario: Blocks change while the queue is full
- **WHEN** blocks change, some of them twice, while a viewer's queue is full
- **THEN** the viewer gets each once its queue drained, with what it became last

Evidence: crates/unastar/src/server/broadcast.rs (`send_owed_blocks`, test `a_full_queue_leaves_no_ghost_block`)

### Requirement: A full outbound queue leaves no item where it was
A viewer whose queue had no room for an update of an item, a falling block or an experience orb SHALL be told its whole state once there is room, and none of its updates before that.

#### Scenario: An item comes to rest while the queue is full
- **WHEN** an item moves for the last time and its count changes while a viewer's queue is full
- **THEN** the viewer gets both once its queue drained, one time

Evidence: crates/unastar/src/server/broadcast.rs (`sync_actor_viewers`, test `an_item_that_moved_past_a_full_queue_catches_up`)

### Requirement: Finding an actor's viewers does not look at every player
The players in range of an actor SHALL be found by its chunk. A tick in which no player joins, leaves or changes chunk MUST NOT allocate for it.

#### Scenario: A still crowd
- **WHEN** 500 players walk within their chunks among 1,000 actors
- **THEN** finding every actor's viewers allocates nothing

Evidence: crates/unastar/src/entity/send_range.rs (`Candidates`, test `crowds_change_as_by_list_search`), crates/unastar/tests/perf_budgets.rs (test `send_range_work_budget`)
