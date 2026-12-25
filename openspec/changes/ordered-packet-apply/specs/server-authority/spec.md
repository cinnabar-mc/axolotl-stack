## RENAMED Requirements

- FROM: `### Requirement: Client packets reach game state only through domain queues`
- TO: `### Requirement: Client packets reach game state only through the packet log`

## MODIFIED Requirements

### Requirement: Client packets reach game state only through the packet log
`GameServer::route_packet` SHALL resolve the sending session to its player entity and append each recognised packet, with its session and entity, to one per-tick client packet log in arrival order. Only the exclusive packet system that consumes the log, through one handler per packet kind, changes game state. A packet from an unknown session MUST be dropped. `MovePlayer` and every packet the router does not recognise (for example client game-mode or ability requests) MUST be ignored.

#### Scenario: Ignored client movement packet
- **WHEN** a client sends `MovePlayer`
- **THEN** the packet is dropped and the player's position changes only through `PlayerAuthInput`

#### Scenario: Unrouted packet
- **WHEN** a client sends a packet type the router has no arm for
- **THEN** it is logged at debug level and no game state changes

#### Scenario: Routing does not change state
- **WHEN** a packet is routed and the tick has not run yet
- **THEN** the packet is in the client packet log and no component or resource other than the log has changed

### Requirement: Inbound packets are bounded per session and per tick
Each joined session SHALL have its own inbound queue of 512 packets. The tick loop MUST route at most 64 packets per session per tick, in arrival order, and MUST defer the rest to later ticks, never drop them. Sessions MUST be visited latest joiner first on every tick, the order of the player pass. A session whose queue is full MUST stop reading until a tick makes room. A client that has sent over 512 packets more than 64 per 50 ms of real time MUST be sent `Disconnect` (`Kicked`, "Too many packets.").

#### Scenario: Burst over the per-tick budget
- **WHEN** one session delivers 70 packets before a tick
- **THEN** the first 64 are routed that tick and the remaining 6 are routed, in order, on the next tick

#### Scenario: Each session has its own budget and queue
- **WHEN** one session's queue is full and another session sends a packet
- **THEN** only the full session waits, and the other session's packet is routed

#### Scenario: Rotating first session
- **WHEN** two sessions both have queued packets on consecutive ticks
- **THEN** the first session does not rotate: the one that joined last is routed first on each of those ticks

#### Scenario: Flooding client
- **WHEN** a client sends 700 packets at once
- **THEN** the server logs `Too many inbound packets; closing noisy connection` and the client receives a `Disconnect` with reason `Kicked` and message "Too many packets."

#### Scenario: Slow server
- **WHEN** the tick loop stands still for a minute while a client sends 3 packets every 50 ms
- **THEN** the client is not a flooder: its session stops reading once 512 packets wait, and they are routed in order when the ticks come back

Evidence: crates/unastar/src/network/inbound.rs (`INBOUND_PACKETS_PER_SESSION`, `MAX_PACKETS_PER_SESSION_PER_TICK`, `InboundQueues::drain_tick`, `InboundGate::receive`, `FloodGauge`), crates/unastar/src/network/inbound/tests.rs (`a_burst_over_the_tick_budget_is_deferred_in_order_not_dropped`, `each_session_gets_its_own_budget`, `a_full_queue_holds_back_its_own_session_only`, `a_slow_tick_holds_an_honest_client_back_without_a_flood`, `a_flood_is_judged_by_the_clock`), crates/unastar/src/network/tests.rs (`a_flood_of_packets_is_refused_with_a_reason`), crates/unastar/tests/flood_loopback.rs (`a_flooding_client_is_disconnected_with_a_reason`)

## ADDED Requirements

### Requirement: The network pass applies or queues each packet in arrival order
Each tick the packet system SHALL first take each session's logged packets oldest first. It MUST apply a packet whose kind takes effect on arrival at once, MUST queue a `PlayerAuthInput` for its player, and MUST hold an attack or item use in the air until that player's next `PlayerAuthInput`, queued with that input. The kinds and their timing are listed in `crates/unastar/src/server/game/packet_order.rs`, following the BDS 1.26.51 captures recorded in `docs/quirks/bds.md`.

#### Scenario: An attack waits for the attacker's next input
- **WHEN** a player sends an attack and then no `PlayerAuthInput` for five ticks
- **THEN** the attack has no effect until the tick in which that player's next input is applied

#### Scenario: A command after an attack is in place for it
- **WHEN** a player sends an attack and then a command, followed by an input, in one tick
- **THEN** the command takes effect before the attack is resolved

Evidence: crates/unastar/src/server/game/packet_order.rs (`PlayerQueue`, `timing`), crates/unastar/src/server/game/packet_order_tests.rs, crates/unastar/src/server/game/testdata/pvp-race-*.jsonl

### Requirement: The player pass resolves held actions before their input
After the network pass the packet system SHALL take every queued input of each player oldest first. For each input it MUST resolve the actions held for it with the player's state from before that input, and only then apply the input's flags, rotation and movement.

#### Scenario: An attack uses the state from before its input
- **WHEN** a sprinting player sends an attack and then, in the same tick, an input that stops sprinting
- **THEN** the hit is resolved with the player sprinting

#### Scenario: Queued inputs are all consumed
- **WHEN** a player's twelve inputs arrive in one tick
- **THEN** all twelve are applied in that tick's player pass, in the order sent, each after the actions held for it

Evidence: crates/unastar/src/server/game/packet_order_tests.rs (`a_held_attack_uses_the_sprint_state_from_before_its_input_like_bds`)

### Requirement: Held actions are bounded and end with their player
At most 64 actions SHALL wait for a player's next input, each with the tick it arrived in; the newest over that MUST be dropped and never applied. A player's death MUST discard every action held for that player, queued with an input or not, and a leaving player's held actions MUST go with it.

#### Scenario: A held attack keeps its arrival tick
- **WHEN** an attack on a player arrives in one tick and is resolved with an input that arrives five ticks later
- **THEN** the victim's hurt window counts from the tick the attack arrived in, not from the tick of the input

#### Scenario: Attacks without inputs do not pile up
- **WHEN** a client sends 70 attacks over several ticks and no `PlayerAuthInput`, then one input
- **THEN** the first 64 attacks are resolved with that input and the other 6 are never applied

#### Scenario: Attack held at death
- **WHEN** a player sends an attack, dies before its next input and respawns
- **THEN** that attack is never applied

#### Scenario: Attack held on leaving
- **WHEN** a player leaves with an attack waiting for its next input and joins again
- **THEN** that attack is never applied

Evidence: crates/unastar/src/server/game/packet_order.rs (`MAX_HELD_ACTIONS`, `Held`, `PlayerQueue::drop_held`), crates/unastar/src/server/game/packet_order_tests.rs (`held_actions_wait_for_the_next_input_and_keep_their_arrival_tick`, `a_client_that_sends_no_inputs_has_a_limited_number_of_actions_waiting`, `a_dead_players_held_actions_are_dropped_and_its_inputs_stay`)

### Requirement: Packets the passes do not place are explicit
A packet kind no BDS capture has placed SHALL be classified as unmeasured, never as applied on arrival, and MUST keep the place relative to its player's inputs that it had before the passes. After a malformed `PlayerAuthInput` every later packet of that player MUST be skipped, while the packets sent before it still apply.

#### Scenario: Unmeasured packet kind
- **WHEN** a player sends a packet whose timing no capture has placed
- **THEN** it is classified as unmeasured, not as applied on arrival

#### Scenario: Packets after a malformed input
- **WHEN** a player sends a chat line, a malformed `PlayerAuthInput` and a second chat line in one tick
- **THEN** the first chat line is sent, the client is told its input was malformed, and the second line is ignored

Evidence: crates/unastar/src/server/game/packet_order.rs (`Timing::Unmeasured`), crates/unastar/src/server/game/packet_order_tests.rs (`a_packet_kind_no_capture_placed_is_unmeasured`), crates/unastar/src/server/game/packets.rs (`refuse_malformed_input`)

### Requirement: Packet application is deterministic
The order in which packets are applied SHALL depend only on the logged packets, their sessions and the player order, and MUST NOT depend on system scheduling or thread timing. Each pass MUST visit players in one fixed order per tick. That order is documented in `packet_order.rs`. Two runs of the same packets in the same order MUST produce the same game state and the same outbound packets.

#### Scenario: Replay is reproducible
- **WHEN** the same sequence of routed packets is replayed twice into identical worlds
- **THEN** the resulting game state and the packets sent are identical

#### Scenario: Two players hit each other in one tick
- **WHEN** two players at one health attack each other and both attacks resolve in the same player pass
- **THEN** exactly one player dies, the one the player order resolves second, and the dead player's held attack is dropped
