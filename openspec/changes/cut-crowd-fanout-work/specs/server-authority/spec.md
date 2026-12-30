## ADDED Requirements

### Requirement: Viewers share what reads the same for all of them
A `PlayerLocation`, a changed skin, the state of a jukebox, the news of a lodestone and the removal of a painting or a leash knot SHALL be encoded once for all the players that get it in a tick. Its bytes and its place among a player's other packets MUST be those it would have if it were made for that player alone.

#### Scenario: A player far from many others
- **WHEN** a player that eight others see on their locator bars moves, or is hidden
- **THEN** each of the eight gets its `PlayerLocation`, and it is encoded once

#### Scenario: A small skin changes
- **WHEN** a player changes its skin and four others are told in one tick
- **THEN** each of them gets the skin, and it is encoded once

Evidence: crates/unastar/src/server/game/locator/tests.rs (test `viewers_share_the_place_of_a_player`), crates/unastar/src/entity/player_life/tests/appearance.rs (test `a_skin_is_encoded_once_for_everybody_told_in_a_tick`), crates/unastar/src/server/game/jukebox/tests.rs (test `viewers_share_the_state_of_a_jukebox`), crates/unastar/src/server/game/lodestone/tests.rs (test `players_who_know_a_lodestone_share_the_news_of_it`), crates/unastar/src/entity/painting/tests.rs (test `viewers_share_the_packets_of_a_painting`)

### Requirement: A settled locator bar searches for nobody
Bringing a player's locator bar up to date SHALL look at one waypoint for each other player once the bar has all of them, also after players joined, left or changed their place in the order. What the client is told, and in which order, MUST NOT depend on how the waypoints are kept.

#### Scenario: One of 100 players changes its place in the order
- **WHEN** a player's components change so that it is gone through at another place
- **THEN** from the next tick on each bar again looks at one waypoint for each player

Evidence: crates/unastar/src/server/game/locator/tests.rs (tests `a_settled_bar_finds_each_player_at_once`, `a_bar_keeps_up_with_players_in_any_order`, `other_players_show_on_the_locator_bar_like_bds`)

### Requirement: A network task lets the packets of a tick gather
A session's network task SHALL take the first packet of an idle queue at once and then let the queue fill for 10 ms before it looks again, unless the tick signal comes first. It MUST take what waits without a tick signal too, and all packets of a tick MUST leave as they were queued, in one batch. Nothing gathers after a tick.

#### Scenario: Packets queued one by one
- **WHEN** a packet follows one the task has just taken
- **THEN** it waits until 10 ms have passed or the tick ends, and goes out in the same batch, after the first

#### Scenario: A disconnect between ticks
- **WHEN** a packet that ends the connection is queued and no tick follows
- **THEN** the client still gets it and what was queued before it, at the latest once the queue was let fill

Evidence: crates/unastar/src/network/mod.rs (`GATHER`, `run_network_loop`), crates/unastar/src/network/tests.rs (tests `packets_queued_one_by_one_are_taken_together`, `an_end_while_packets_gather_needs_no_tick`, `nothing_gathers_after_a_tick`, `traffic_has_what_is_sent_as_the_connection_closes`)

### Requirement: A server that stops loses no queued packet
When the tick signal or a session's inbound queue closes, the session's network task SHALL send what is queued, up to a packet that ends the connection, in order, and then close. It MUST NOT wait for the client to say something or for the queue to fill. Sending and closing together MUST NOT take longer than the 5 s of any close.

#### Scenario: The server stops while packets gather
- **WHEN** the tick signal or the inbound queue closes while a packet and a disconnect wait, and the client is silent
- **THEN** the client gets both, in order, without waiting for the rest of the 10 ms

#### Scenario: The server stops while a client takes nothing
- **WHEN** what waits fills a batch that the transport does not take
- **THEN** the session's task ends after 5 s and gives its place back

Evidence: crates/unastar/src/network/mod.rs (`run_network_loop`), crates/unastar/src/network/inbound.rs (`InboundSender::closed`), crates/unastar/src/network/tests.rs (tests `ticks_that_end_while_packets_gather_lose_none`, `an_inbound_queue_that_closes_while_packets_gather_loses_none`, `a_stalled_client_does_not_hold_a_stopped_server`)
