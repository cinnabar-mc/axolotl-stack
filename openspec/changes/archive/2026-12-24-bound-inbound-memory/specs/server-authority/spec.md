## MODIFIED Requirements

### Requirement: Inbound packets are bounded per session and per tick
Each joined session SHALL have its own inbound queue of 512 packets. The tick loop MUST route at most 64 packets per session per tick, in arrival order, and MUST defer the rest to later ticks, never drop them. The session routed first MUST rotate each tick. A session whose queue is full MUST stop reading until a tick makes room. A client that has sent over 512 packets more than 64 per 50 ms of real time MUST be sent `Disconnect` (`Kicked`, "Too many packets.").

#### Scenario: Burst over the per-tick budget
- **WHEN** one session delivers 70 packets before a tick
- **THEN** the first 64 are routed that tick and the remaining 6 are routed, in order, on the next tick

#### Scenario: Each session has its own budget and queue
- **WHEN** one session's queue is full and another session sends a packet
- **THEN** only the full session waits, and the other session's packet is routed

#### Scenario: Rotating first session
- **WHEN** two sessions both have queued packets on consecutive ticks
- **THEN** the session routed first alternates between them

#### Scenario: Flooding client
- **WHEN** a client sends 700 packets at once
- **THEN** the server logs `Too many inbound packets; closing noisy connection` and the client receives a `Disconnect` with reason `Kicked` and message "Too many packets."

#### Scenario: Slow server
- **WHEN** the tick loop stands still for a minute while a client sends 3 packets every 50 ms
- **THEN** the client is not a flooder: its session stops reading once 512 packets wait, and they are routed in order when the ticks come back

Evidence: crates/unastar/src/network/inbound.rs (`INBOUND_PACKETS_PER_SESSION`, `MAX_PACKETS_PER_SESSION_PER_TICK`, `InboundQueues::drain_tick`, `InboundGate::receive`, `FloodGauge`), crates/unastar/src/network/inbound/tests.rs (`a_burst_over_the_tick_budget_is_deferred_in_order_not_dropped`, `each_session_gets_its_own_budget`, `the_first_session_of_a_tick_rotates`, `a_full_queue_holds_back_its_own_session_only`, `a_slow_tick_holds_an_honest_client_back_without_a_flood`, `a_flood_is_judged_by_the_clock`), crates/unastar/src/network/tests.rs (`a_flood_of_packets_is_refused_with_a_reason`), crates/unastar/tests/flood_loopback.rs (`a_flooding_client_is_disconnected_with_a_reason`)

## ADDED Requirements

### Requirement: Inbound memory is bounded in bytes
Before decoding a client packet the server SHALL charge its session the most memory the packet can decode to, and MUST hold that charge until the game tick that applied the packet has ended or the session is gone. A session MUST NOT hold over 4 MiB of its own reserve plus 96 MiB (and 2 KiB) of a pool of 256 MiB shared by all sessions. A session without room MUST stop reading, keep sending, and stay connected. A packet that could never fit MUST end the session.

#### Scenario: Flood of large packets
- **WHEN** six clients send the largest packets as fast as they are read, for 40 ticks
- **THEN** none holds more than its limit, and the packets another player sends for a tick are all routed in that tick

#### Scenario: Stalled tick
- **WHEN** a client sends eight 600 KB packets while no tick runs
- **THEN** three are decoded, the session stays connected and still sends to its client, and all eight are routed in order once ticks run

#### Scenario: A session ends
- **WHEN** a session with queued packets ends
- **THEN** its share of the pool is free again after that tick

#### Scenario: Clients that leave while ticks stall
- **WHEN** a connection ends and no tick has run since
- **THEN** it still counts against the player limit, until the tick loop has saved and despawned its player

#### Scenario: Large honest packets
- **WHEN** a client sends a skin change with a 512x512 image and 300 KiB of other skin data, or one request for every sub-chunk at render distance 32
- **THEN** the packet fits in a batch and in the session's budget

#### Scenario: A packet that never fits
- **WHEN** a client sends a packet whose charge is over 96 MiB and 2 KiB
- **THEN** it is not decoded, and the client receives a `Disconnect` with reason `Badpacket` and message "Packet too large."

Evidence: crates/unastar/src/network/inbound.rs (`packet_cost`, `SessionBudget`, `InboundGate`, `InboundQueues::release_routed`, `connection_options`, `raknet_config`), crates/unastar/src/network/inbound/tests.rs (`floods_stay_within_the_budget_and_other_sessions_are_routed_each_tick`, `a_session_that_ends_gives_back_its_room`, `honest_large_packets_fit`), crates/unastar/src/network/tests.rs (`a_stalled_tick_stops_reads_and_keeps_the_connection`, `packets_that_can_never_fit_are_refused_with_a_reason`), crates/unastar/src/server/runtime.rs (`a_leaving_session_keeps_its_place_until_it_is_despawned`), crates/unastar/tests/inbound_packet_cost.rs (`the_charge_covers_the_memory_of_every_kind_of_packet`), [decision 0078](../../../../../../docs/decisions/0078-bound-inbound-memory-by-decoded-size.md)

### Requirement: Batches and packets are bounded in size
A server connection SHALL accept batches of at most 3.5 MiB decompressed, before and after the login is answered. A packet over 2 MiB MUST end the session, except a `SubClientLogin`: a split-screen guest's login is as large as its host's and holds nothing that grows when decoded, so it is charged four bytes per byte.

#### Scenario: A split-screen guest
- **WHEN** a client in play sends a `SubClientLogin` of 3 MB (a 512x512 skin with a cape, geometry and animations)
- **THEN** it fits like the host's own login did, and the host stays connected

#### Scenario: A large packet of another kind
- **WHEN** a client in play sends a sub-chunk request of 3 MB
- **THEN** it is not decoded, and the client receives a `Disconnect` with message "Packet too large."

Evidence: crates/unastar/src/network/inbound.rs (`BATCH_BYTES`, `LARGEST_PACKET_BYTES`, `packet_cost`, `connection_options`), crates/unastar/src/network/inbound/tests.rs (`honest_large_packets_fit`), crates/unastar/src/network/tests.rs (`packets_that_can_never_fit_are_refused_with_a_reason`, `a_guests_large_login_does_not_end_its_hosts_session`), crates/unastar/tests/inbound_packet_cost.rs (`the_charge_covers_the_memory_of_every_kind_of_packet`)

### Requirement: What a client's packet makes others receive is bounded
A packet the server relays from one client to others waits in the send queue of each of them, after the sender's own budget has been given back. The server SHALL NOT relay an `EmoteList` of more than 64 emotes, an `Emote` whose text fields together exceed 256 bytes, or an arm swing whose source exceeds 64 bytes. The limits are ours; BDS's are not measured.

#### Scenario: Emotes of an honest client
- **WHEN** a client sends its emote list, an emote or an arm swing within the limits
- **THEN** the players who see it receive it, as BDS relays it

#### Scenario: Oversized list or text
- **WHEN** a client sends a list of 65 emotes, an emote with 257 bytes of text or a swing with a source of 65 bytes
- **THEN** nobody receives it and the sender stays connected

Evidence: crates/unastar/src/server/game/client_packets.rs (`relay_emote`, `relay_emote_list`), crates/unastar/src/server/broadcast.rs (`relay_player_swing`, `forged_or_non_swing_animations_are_ignored`), crates/unastar/src/server/game/client_packets/tests.rs (`oversized_emotes_and_emote_lists_are_not_relayed`, `emotes_reach_the_other_players_with_the_server_flag_like_bds`, `emote_lists_reach_the_other_players_unchanged_like_bds`)
