## RENAMED Requirements

- FROM: `### Requirement: Client packets reach game state only through domain queues`
- TO: `### Requirement: What a player does reaches the world only through its queue`

## MODIFIED Requirements

### Requirement: What a player does reaches the world only through its queue
`GameServer::route_packet` SHALL resolve the sending session to its player entity and put each input, attack, use, click and hotbar switch into that player's queue, which only the packet system empties. A packet from an unknown session MUST be dropped. `MovePlayer` and every packet the router does not recognise MUST be ignored.

#### Scenario: Ignored client movement packet
- **WHEN** a client sends `MovePlayer`
- **THEN** the packet is dropped and the player's position changes only through `PlayerAuthInput`

#### Scenario: Unrouted packet
- **WHEN** a client sends a packet type the router has no arm for
- **THEN** it is logged at debug level and no game state changes

#### Scenario: Routing an action does not carry it out
- **WHEN** an attack is routed and the tick has not run yet
- **THEN** it is in its player's queue and its target is unharmed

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

### Requirement: Placement uses the server's held stack
A placement SHALL take the block from the server's stack in the hotbar slot the click names, if the named item is there, else in the selected slot; never from the item named in the packet. It MUST be refused when that slot is empty, over its stack size, not a block, or when the block would intersect the placing player. In survival an accepted placement MUST consume exactly one item. The world and inventory MUST change only after plugin dispatch, with inventory and game mode re-checked at commit.

#### Scenario: No owned item
- **WHEN** a client sends a placement while its selected slot is empty on the server
- **THEN** no block is placed and corrections are sent

#### Scenario: Replayed commit
- **WHEN** the same accepted survival placement event is committed twice
- **THEN** the block is placed once and exactly one item is consumed

Evidence: crates/unastar/src/server/game/blocks.rs (`held_block`, `commit_block_event`, tests `placement_without_owned_item_is_rejected`, `placing_inside_the_player_is_rejected`, `allowed_survival_place_consumes_exactly_one_and_cannot_replay_over_block`, `deferred_place_revalidates_inventory_and_mode_before_commit`, `placement_waits_for_plugins_before_world_or_inventory_changes`), [docs/parity/systems.toml](../../../../../docs/parity/systems.toml) (`player.block_placing`)

## ADDED Requirements

### Requirement: What a player does has its turn in the order it was sent
Each tick the server SHALL empty each player's queue up to its last `PlayerAuthInput`, in the order it was sent, so that an action happens before the input sent after it, with the position, state and held item that what was sent before it left. What was sent after the last input MUST wait for the next one. Commands, chat, swings, item stack requests and opening the inventory SHALL take effect on arrival.

#### Scenario: An attack waits for the attacker's next input
- **WHEN** a player sends an attack and then no `PlayerAuthInput` for five ticks
- **THEN** the attack has no effect until the tick in which that player's next input is applied

#### Scenario: A command after an attack is in place for it
- **WHEN** a player sends an attack and then a command, followed by an input, in one tick
- **THEN** the command takes effect before the attack is carried out

#### Scenario: A switch between two attacks
- **WHEN** a player sends an attack that names its held slot, a switch to another slot, an attack that names the first slot again, and an input
- **THEN** the first attack hits and the second does not

#### Scenario: A command after an input
- **WHEN** a player sends the input that starts breaking a block and then, in the same tick, a `/setblock` of another block there
- **THEN** the break begins on the block the command set

#### Scenario: Queued inputs are all consumed
- **WHEN** a player's twelve inputs arrive in one tick
- **THEN** all twelve are applied in that tick, in the order sent, each after the actions sent before it

#### Scenario: Attacks saved up without inputs
- **WHEN** a client sends attacks ten ticks apart and no input, then one input
- **THEN** all of them are carried out in that tick and at most one of them hurts, since the hurt window counts from the tick an attack is carried out in

Evidence: crates/unastar/src/server/game/packet_apply.rs, crates/unastar/src/server/game/packet_order_replay.rs, crates/unastar/src/server/game/testdata/pvp-race-*.jsonl

### Requirement: A use and a click are done with the slot they name
A use of an item in the air and a click on a block SHALL be done with the server's stack in the hotbar slot the packet names, if the named item is there. Otherwise a use SHALL be done with the held item, and a click MUST place nothing. An attack that names another slot or item than the held one MUST do nothing.

#### Scenario: A placement names another slot than the held one
- **WHEN** a player sends a click that names a slot holding planks and that item, with cobblestone in the selected slot, and an input
- **THEN** planks are placed and one of the planks is used up

#### Scenario: A switch between a click and its placement
- **WHEN** a player clicks with cobblestone and selects another slot before the plugins have seen the placement
- **THEN** the cobblestone is placed and taken from the slot it was clicked with

Evidence: crates/unastar/src/server/game/packet_order_replay.rs (`uses_and_placements_take_the_slot_they_name_like_on_bds`), crates/unastar/src/server/game/packet_apply_tests.rs (`a_switch_after_a_click_takes_nothing_else`)

### Requirement: What waits is bounded and ends with its player
At most 64 actions SHALL wait for a player's next input, for at most 600 ticks; the newest over that MUST be dropped and never applied. A waiting action MUST NOT keep the item data its client named. A player's death MUST discard its waiting attacks, uses and clicks; its leaving or changing dimension MUST discard everything that waits. An action that is discarded MUST NOT have moved an item. One player's queue MUST NOT delay another's.

#### Scenario: Actions without inputs do not pile up
- **WHEN** a client sends 70 attacks over several ticks and no `PlayerAuthInput`, then one input
- **THEN** the first 64 are carried out with that input and the other 6 are never applied

#### Scenario: Attack held at death
- **WHEN** a player sends an attack, dies before its next input and respawns
- **THEN** that attack is never applied

#### Scenario: A silent player among others
- **WHEN** one player has sent attacks and no input, and another an attack and an input
- **THEN** the second player's attack is carried out in that tick

Evidence: crates/unastar/src/server/game/packet_apply_tests.rs, crates/unastar/src/entity/player_life/tests/pvp.rs (`a_silent_attacker_holds_up_nobody_and_hits_once`)

### Requirement: A client is told of what was dropped
When an action that waited is dropped, the server SHALL send its client what it may show wrongly: the blocks where it clicked and beside them, its inventory and its selected slot. It MUST do so in the tick in which nothing of that player waits any more or its next input comes, and once.

#### Scenario: A client hangs for half a minute
- **WHEN** a player places a block and selects another slot, and its client then sends no input for more than 600 ticks
- **THEN** neither is ever applied, and the player sees the block vanish, the item back in its slot and the old slot selected

#### Scenario: More than the limit
- **WHEN** a client sends clicks over the limit and then an input
- **THEN** with that input it is sent the blocks it clicked at as they are, and its inventory; before it nothing

Evidence: crates/unastar/src/server/game/packet_apply_tests.rs (`a_client_is_told_of_what_was_dropped`, `a_flood_is_answered_once`)

### Requirement: Packets no capture has placed are explicit
A packet kind no BDS capture has placed SHALL be classified as unmeasured. It MUST be applied on arrival, unless it acts with what the player holds, when it MUST wait with the other actions. After a malformed `PlayerAuthInput` every later packet of that player MUST be skipped.

#### Scenario: A bow let go after a switch
- **WHEN** a player sends a hotbar switch and then an item release, followed by an input
- **THEN** the switch is applied before the release

#### Scenario: Packets after a malformed input
- **WHEN** a player sends a chat line, a malformed `PlayerAuthInput` and a second chat line in one tick
- **THEN** the first chat line is sent, the client is told its input was malformed, and the second line is ignored

Evidence: crates/unastar/src/server/game/packet_order_tests.rs (`what_a_player_does_waits_and_the_rest_does_not`), crates/unastar/src/server/game/packets.rs (`refuse_malformed_input`)

### Requirement: Packet application is deterministic
The order in which packets are applied SHALL depend only on the routed packets, their sessions and the player order, and MUST NOT depend on system scheduling or thread timing. Each pass MUST visit players in one fixed order per tick. That order is documented in `packet_order.rs`. Two runs of the same packets in the same order MUST produce the same game state and the same outbound packets.

#### Scenario: Replay is reproducible
- **WHEN** the same sequence of routed packets is replayed twice into identical worlds
- **THEN** the resulting game state and the packets sent are identical

#### Scenario: Two players hit each other in one tick
- **WHEN** two players at one health attack each other and both attacks resolve in the same player pass
- **THEN** exactly one player dies, the one the player order resolves second, and the dead player's held attack is dropped
