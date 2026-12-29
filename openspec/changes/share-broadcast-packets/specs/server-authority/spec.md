## MODIFIED Requirements

### Requirement: Outbound packets are bounded per session
Each joined session SHALL have an outbound queue of 16,384 packets. `PlayerSession::send` and `PlayerSession::share` MUST never block the tick: when the queue is full they MUST drop the packet, count it, and warn on the first drop and every hundredth, unless it is one the session keeps for later. A sender that can try again later (terrain, blobs, owed blocks, a mob's whole state) MUST hold back while 1,024 packets wait, and MUST lose nothing by it. Queued packets MUST be flushed as one batch on each tick signal, and a packet that terminates the connection MUST end the network loop after it is sent.

#### Scenario: Slow client
- **WHEN** a session's outbound queue is full and the game sends another packet
- **THEN** `send` returns `false`, `packets_dropped` increases and the tick continues

#### Scenario: A busy tick
- **WHEN** one tick queues thousands of updates for a session
- **THEN** none is dropped, and terrain waits until fewer than 1,024 packets are queued

#### Scenario: A long backlog
- **WHEN** 1,023 packets wait and columns, blobs or thousands of owed blocks could follow
- **THEN** one of them does, a disconnect or an inventory still finds room, and the rest follows over the next ticks

Evidence: crates/unastar/src/network/outbound.rs (`PACKETS`, `DEFERRABLE_PACKETS`, test `a_busy_tick_fits_and_what_can_wait_does`), crates/unastar/tests/outbound_backpressure.rs (tests `columns_leave_room_for_what_cannot_wait`, `a_backlog_of_blocks_leaves_room_for_what_cannot_wait`), crates/unastar/src/server/game/client_packets.rs (test `blobs_leave_room_for_what_cannot_wait`), crates/unastar/src/entity/components/player.rs (`PlayerSession::send`, `packets_dropped`), crates/unastar/src/network/mod.rs (`run_network_loop`, `terminates_connection`), crates/unastar/src/server/game/mod.rs (test `player_spawn_sets_join_chunk_gate_without_network_io`)

## ADDED Requirements

### Requirement: A packet for several players is encoded once
A packet that goes to several players SHALL be encoded once, off the tick, and its bytes MUST be the ones each session would have made by itself.

#### Scenario: Three viewers
- **WHEN** three sessions send one shared packet
- **THEN** all three put the same encoding into their batches

Evidence: crates/unastar/src/network/outbound.rs (`SharedPacket`, test `a_shared_packet_is_encoded_once_for_all_sessions`), crates/unastar/src/entity/mob/net/network.rs (test `viewers_of_one_cadence_share_a_move`)

### Requirement: A full outbound queue leaves no ghost block
A block or block actor whose change the outbound queue has no room for SHALL be told to the viewer once there is room, as it is then and as its own senders tell it: what a container holds and what a vault has yet to give MUST NOT be sent. The same holds for what changed under a blob since the client was told of it. One in a chunk the player no longer sees, or in a dimension it left, MUST be forgotten.

#### Scenario: Blocks change while the queue is full
- **WHEN** blocks change, some of them twice, while a viewer's queue is full
- **THEN** the viewer gets each once its queue drained, with what it became last

#### Scenario: A chest changes while the queue is full
- **WHEN** a full chest is placed or paired while a viewer's queue is full
- **THEN** the viewer is told later exactly what the others were told, not what is in it

#### Scenario: A chest is filled under a blob
- **WHEN** the news of an empty chest placed under a blob has no room, and the chest is filled before there is some
- **THEN** the client is told what others are told of a chest, and nothing if it no longer sees it

#### Scenario: The player leaves the dimension
- **WHEN** a player that is owed blocks goes to another dimension
- **THEN** nothing is told at their places there

Evidence: crates/unastar/src/server/broadcast.rs (`send_owed_blocks`, test `a_full_queue_leaves_no_ghost_block`), crates/unastar/src/server/game/block_actors.rs (`shown`), crates/unastar/src/server/game/containers/tests.rs (test `a_full_queue_tells_nobody_what_a_container_holds`), crates/unastar/src/server/game/utility/tests/vaults.rs (test `a_full_queue_tells_nobody_what_a_vault_will_give`), crates/unastar/src/server/game/client_packets.rs (tests `a_blob_tells_nobody_what_a_chest_holds`, `a_blob_brings_no_news_of_a_chunk_out_of_view`), crates/unastar/src/dimension/travel/tests.rs (test `blocks_it_was_not_told_of_stay_behind`)

### Requirement: A full outbound queue leaves no item where it was
A viewer whose queue had no room for an update of an item, a falling block or an experience orb SHALL be told its whole state once there is room, and none of its updates before that.

#### Scenario: An item comes to rest while the queue is full
- **WHEN** an item moves for the last time and its count changes while a viewer's queue is full
- **THEN** the viewer gets both once its queue drained, one time

Evidence: crates/unastar/src/server/broadcast.rs (`sync_actor_viewers`, test `an_item_that_moved_past_a_full_queue_catches_up`)

### Requirement: Finding an actor's viewers does not look at every player
The players in range of an actor SHALL be found by its chunk, without a look at any player. A tick in which no player joins, leaves or changes chunk MUST NOT allocate for it.

#### Scenario: A still crowd
- **WHEN** 500 players walk within their chunks among 1,000 actors
- **THEN** finding every actor's viewers allocates nothing

Evidence: crates/unastar/src/entity/send_range.rs (`Candidates`, tests `finding_viewers_looks_at_no_player`, `crowds_change_as_by_list_search`), crates/unastar/tests/perf_budgets.rs (test `send_range_work_budget`)
