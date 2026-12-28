## MODIFIED Requirements

### Requirement: Inbound packets are bounded per session and per tick
Each joined session SHALL have 2,048 inbound packet slots. The tick MUST rotate the first session, route each session's complete batches in order and stop starting batches at 256 routed packets. A full queue MUST suspend reads. A session MAY release an unfinished prefix only to make progress while waiting for decoded bytes. More than 3,200 packets ahead of 1,280 packets per second of real time MUST cause a `Disconnect` (`Kicked`, "Too many packets.").

#### Scenario: Burst over the per-tick budget
- **WHEN** batches of 200, 1,600 and one packet are ready
- **THEN** the first tick routes 1,800 packets and the next routes one

#### Scenario: Tick during admission
- **WHEN** only part of a batch has been admitted and bytes are available
- **THEN** the tick routes none of that batch

#### Scenario: A batch cannot fit its own budget
- **WHEN** admitting the next packet requires bytes held by the current batch
- **THEN** a tick can route the prefix and release its charge before the rest arrives

#### Scenario: Each session has its own budget and queue
- **WHEN** one session's queue is full and another session sends a packet
- **THEN** only the full session waits, and the other session's packet is routed

#### Scenario: Rotating first session
- **WHEN** two sessions both have queued packets on consecutive ticks
- **THEN** the session routed first alternates between them

#### Scenario: Flooding client
- **WHEN** a client exceeds the burst of 3,200 plus the sustained allowance
- **THEN** the server logs `Too many inbound packets; closing noisy connection` and the client receives a `Disconnect` with reason `Kicked` and message "Too many packets."

#### Scenario: Slow server
- **WHEN** the tick loop stands still for a minute while a client sends 3 packets every 50 ms
- **THEN** the client is not a flooder: its session queues 2,048 packets before suspending reads and resumes in order when ticks return

Evidence: crates/unastar/src/network/inbound.rs (`INBOUND_PACKETS_PER_SESSION`, `PACKETS_PER_SESSION_PER_TICK`, `InboundQueues::drain_tick`, `InboundGate::receive`, `FloodGauge`), crates/unastar/src/network/inbound/tests.rs (`a_burst_over_the_tick_budget_is_deferred_in_order_not_dropped`, `each_session_gets_its_own_budget`, `the_first_session_of_a_tick_rotates`, `a_full_queue_holds_back_its_own_session_only`, `a_slow_tick_holds_an_honest_client_back_without_a_flood`, `a_flood_is_judged_by_the_clock`, `a_tick_during_enqueue_sees_only_complete_batches`, `a_batch_can_release_the_bytes_its_next_frame_needs`), crates/unastar/src/network/tests.rs (`a_full_wire_batch_reaches_one_tick`, `a_combat_batch_reaches_one_tick`, `a_flood_of_packets_is_refused_with_a_reason`), crates/unastar/tests/flood_loopback.rs (`a_flooding_client_is_disconnected_with_a_reason`)

### Requirement: A leaving session keeps its last routed packets
When a session's network task ends, the tick SHALL route that session's packets within the tick's budget, drop whatever it still has queued (logging the count at debug), run the game tick, and only then take the player's record for its save (`world-storage`) and despawn it. A client `Disconnect` packet MUST NOT despawn the player itself; the leave path above does that.

#### Scenario: Leaver with a queued backlog
- **WHEN** a session disconnects with batches of 200, 100 and one packet queued
- **THEN** its first 300 packets are applied by the game tick and are part of its save, the rest are dropped, and the player is despawned

#### Scenario: Client Disconnect packet
- **WHEN** a client sends a `Disconnect` packet and its connection ends
- **THEN** the player is saved and then despawned

Evidence: crates/unastar/src/server/runtime.rs (`network_tick`, tests `a_leaving_session_is_saved_after_its_budgeted_packets_and_the_rest_are_dropped`, `a_client_disconnect_packet_still_saves_the_player`), crates/unastar/src/network/inbound.rs (`InboundQueues::close`, test `closing_a_session_drops_its_remaining_packets_then_forgets_it`), crates/unastar/src/server/game/packets.rs (`route_packet`)
