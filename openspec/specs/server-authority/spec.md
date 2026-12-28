# server-authority Specification

## Purpose
What `unastar` re-checks on the server instead of trusting the client: how client packets reach game state (`crates/unastar/src/network/mod.rs`, `src/network/inbound.rs`, `src/server/runtime.rs`, `src/server/game/packets.rs`), the limits on inbound and outbound traffic, and the checks applied to movement, block breaking and placing, inventory requests, item use, chunk radius and commands. It states our contracts only; which vanilla rules the checks reproduce is tracked in `docs/parity/systems.toml` and `docs/parity/commands.toml`, and odd BDS behaviour we copy is in `docs/quirks/bds.md`. Plugin cancellation of block and chat events is specified in `plugin-host`.

## Requirements

### Requirement: Client packets reach game state only through domain queues
`GameServer::route_packet` SHALL resolve the sending session to its player entity and push each recognised packet onto one domain queue (movement, blocks, inventory, item use, mob actions, chat and commands, chunks, respawn); only the systems that drain those queues change game state. A packet from an unknown session MUST be dropped. `MovePlayer` and every packet the router does not recognise (for example client game-mode or ability requests) MUST be ignored.

#### Scenario: Ignored client movement packet
- **WHEN** a client sends `MovePlayer`
- **THEN** the packet is dropped and the player's position changes only through `PlayerAuthInput`

#### Scenario: Unrouted packet
- **WHEN** a client sends a packet type the router has no arm for
- **THEN** it is logged at debug level and no game state changes

Evidence: crates/unastar/src/server/game/packets.rs (`route_packet`, `route_owned_packet`), crates/unastar/src/server/game/packet_queues.rs

### Requirement: Inbound packets are bounded per session and per tick
Each session SHALL have 2,048 slots and suspend reads when full. Ticks MUST rotate the first session, route batches in order and stop starting batches at 256 packets per session. A partial batch MAY drain only if it fills every slot, admission needs bytes or a stalled write holds shared bytes. More than 3,200 packets ahead of 1,280 per second of real time MUST cause a `Disconnect` (`Kicked`, "Too many packets.").

#### Scenario: Burst over the per-tick budget
- **WHEN** batches of 200, 1,600 and one packet are ready
- **THEN** the first tick routes 1,800 packets and the next routes one

#### Scenario: Tick during admission
- **WHEN** only part of a batch has been admitted, room remains and writes can progress
- **THEN** the tick routes none of that batch

#### Scenario: A batch cannot fit its own budget
- **WHEN** admitting the next packet requires bytes held by the current batch
- **THEN** a tick can route the prefix and release its charge before the rest arrives

#### Scenario: A custom batch exceeds queue capacity
- **WHEN** a stream allows a batch of 2,049 packets
- **THEN** one tick can route the first 2,048 packets and free a slot for the last

#### Scenario: A write stalls during admission
- **WHEN** a session holds shared bytes in a partial batch and its outbound flush stalls
- **THEN** the tick can route the prefix and release those bytes while the flush remains blocked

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

Evidence: crates/unastar/src/network/inbound.rs (`INBOUND_PACKETS_PER_SESSION`, `PACKETS_PER_SESSION_PER_TICK`, `InboundQueues::drain_tick`, `InboundGate::receive`, `FloodGauge`), crates/unastar/src/network/inbound/tests.rs (`a_burst_over_the_tick_budget_is_deferred_in_order_not_dropped`, `each_session_gets_its_own_budget`, `the_first_session_of_a_tick_rotates`, `a_full_queue_holds_back_its_own_session_only`, `a_slow_tick_holds_an_honest_client_back_without_a_flood`, `a_flood_is_judged_by_the_clock`, `a_tick_during_enqueue_sees_only_complete_batches`, `a_batch_can_release_the_bytes_its_next_frame_needs`, `unfinished_batches_can_release_a_full_shared_pool`), crates/unastar/src/network/tests.rs (`a_full_wire_batch_reaches_one_tick`, `a_combat_batch_reaches_one_tick`, `a_custom_batch_larger_than_the_queue_makes_progress`, `a_stalled_flush_releases_shared_bytes_mid_batch`, `a_flood_of_packets_is_refused_with_a_reason`), crates/unastar/tests/flood_loopback.rs (`a_flooding_client_is_disconnected_with_a_reason`)

### Requirement: A leaving session keeps its last routed packets
When a session's network task ends, the tick SHALL route that session's packets within the tick's budget, drop whatever it still has queued (logging the count at debug), run the game tick, and only then take the player's record for its save (`world-storage`) and despawn it. A client `Disconnect` packet MUST NOT despawn the player itself; the leave path above does that.

#### Scenario: Leaver with a queued backlog
- **WHEN** a session disconnects with batches of 200, 100 and one packet queued
- **THEN** its first 300 packets are applied by the game tick and are part of its save, the rest are dropped, and the player is despawned

#### Scenario: Client Disconnect packet
- **WHEN** a client sends a `Disconnect` packet and its connection ends
- **THEN** the player is saved and then despawned

Evidence: crates/unastar/src/server/runtime.rs (`network_tick`, tests `a_leaving_session_is_saved_after_its_budgeted_packets_and_the_rest_are_dropped`, `a_client_disconnect_packet_still_saves_the_player`), crates/unastar/src/network/inbound.rs (`InboundQueues::close`, test `closing_a_session_drops_its_remaining_packets_then_forgets_it`), crates/unastar/src/server/game/packets.rs (`route_packet`)

### Requirement: Outbound packets are bounded per session
Each joined session SHALL have an outbound queue of 1024 packets. `PlayerSession::send` MUST never block the tick: when the queue is full it MUST drop the packet, count it, and warn on the first drop and every hundredth. Queued packets MUST be flushed as one batch on each tick signal, and a packet that terminates the connection MUST end the network loop after it is sent.

#### Scenario: Slow client
- **WHEN** a session's outbound queue is full and the game sends another packet
- **THEN** `send` returns `false`, `packets_dropped` increases and the tick continues

Evidence: crates/unastar/src/entity/components/player.rs (`PlayerSession::send`, `packets_dropped`), crates/unastar/src/server/runtime.rs (`OUTBOUND_CHANNEL_CAPACITY`), crates/unastar/src/network/mod.rs (`run_network_loop`, `terminates_connection`), crates/unastar/src/server/game/mod.rs (test `player_spawn_sets_join_chunk_gate_without_network_io`)

### Requirement: A full outbound queue leaves no stale actor
A `RemoveActor` the outbound queue has no room for SHALL be kept, once per actor, and MUST go out before any later packet, in the first tick with room. A viewer that missed an update of a mob MUST be told the mob's whole state at once when its queue has room for all of it, none of its updates before that, and what it wears on its body after it; the viewers that got the update MUST NOT be told again.

#### Scenario: An actor goes while the queue is full
- **WHEN** an actor leaves a viewer's send range or despawns while the viewer's queue is full
- **THEN** the viewer gets its `RemoveActor` once the queue drained, and before an `AddActor` that shows it again

#### Scenario: A mob changes while the queue is full
- **WHEN** a mob's actor data, attributes, equipment or position change while one viewer's queue is full
- **THEN** that viewer gets them all once its queue drained, and no other viewer gets them twice

#### Scenario: A full queue that drains one packet a tick
- **WHEN** a moving mob changed while a viewer's queue was full, and one packet leaves that queue a tick
- **THEN** the viewer gets the mob's state once, when it has room for all of it

#### Scenario: Body armour while the queue is full
- **WHEN** a harness or horse armour is put on or taken off while a viewer's queue is full, or the viewer catches up with a mob that wears one
- **THEN** the viewer sees on the mob what it wears once its queue drained

Evidence: crates/unastar/src/entity/components/player.rs (`PlayerSession::send_owed`, `PlayerSession::send_all`, tests `a_removal_waits_for_room_and_goes_first`, `packets_sent_together_need_room_for_all`, `a_closed_queue_forgets_what_it_owes`), crates/unastar/src/server/player_view.rs (test `a_full_queue_leaves_no_ghost`), crates/unastar/src/entity/mob/net/network.rs (`MobNetState::missed_by`, `CATCH_UP_ROOM`, tests `a_viewer_with_a_full_queue_catches_up`, `a_viewer_with_one_free_slot_a_tick_catches_up`, `body_armour_outlives_a_full_queue`, `a_new_pilot_that_catches_up_is_not_moved`), crates/unastar/src/entity/mob/mounts/storage.rs (`ArmourShown`)

### Requirement: Player movement is simulated and judged by the server
The server SHALL keep its own copy of each player's movement, simulate every `PlayerAuthInput` on it unless the player rides, and judge the reported position with the acceptance rules in `docs/quirks/bds.md` (Entities / player movement authority, pull, horizontal take), answering a refused report with a `CorrectPlayerMovePrediction` of the copy's state. The copy MUST be the player's position for viewers, falls, `MOVING` and exhaustion. An input with a non-finite value MUST be rejected whole.

#### Scenario: Teleport-sized jump
- **WHEN** a `PlayerAuthInput` reports a position 100 blocks from the server's copy of a standing player
- **THEN** the player stays where the copy is and the client is corrected to it

#### Scenario: Too fast
- **WHEN** a client walking forward reports positions 0.4 blocks a tick ahead (authority capture phase `speed`)
- **THEN** the copy walks at walking speed and the client is corrected on the inputs BDS corrected, to BDS's position and velocity

#### Scenario: Through a wall
- **WHEN** a client reports moving 0.2 blocks a tick through a stone wall (phase `phase_wall`)
- **THEN** the copy stops at the wall and the client is corrected as BDS corrected it

#### Scenario: Claiming the ground while falling
- **WHEN** a client falling 10 blocks reports vertical collision on every input (phase `nofall`)
- **THEN** the copy falls, lands and deals the 7 damage BDS dealt

#### Scenario: A close position is taken
- **WHEN** a standing client reports a position 0.09 blocks from the copy (phase `offset_z_0_09`)
- **THEN** the copy takes that position and no correction is sent

#### Scenario: A number that is none
- **WHEN** a client sends an input with a NaN or infinite number anywhere but in the rotation of a vehicle
- **THEN** the input is dropped before it counts as one: it moves and turns nobody, carries out no block action, advances no break, takes none of the player's time and is not answered
- **AND** the next good input goes on with the speed the player had

Evidence: crates/unastar-rules/src/movement/mod.rs (`step`), crates/unastar-rules/src/movement/authority.rs (`Authority::judge`), crates/unastar/src/entity/player_life/authority.rs (`PlayerMotion::input`), crates/unastar/src/server/game/movement.rs (`process_auth_input`), crates/unastar/src/server/game/packets.rs (`has_no_number`), crates/unastar/src/entity/player_life/tests/no_number.rs (`an_input_with_a_number_that_is_none_advances_nothing`, `inputs_with_a_number_that_is_none_cost_no_time`), crates/unastar/src/entity/player_life/tests/authority.rs (`the_copy_moves_and_corrects_like_bds`, `close_positions_bds_keeps_are_taken`, `cheated_falls_hurt_like_bds`, `a_teleport_sized_jump_is_corrected`), crates/unastar/src/entity/player_life/testdata/bds-1.26.51-authority.json

### Requirement: A server teleport is enforced on the next input
When the server moves a player (a command, a plugin, an ender pearl or chorus fruit), it SHALL NOT simulate the player's next input: the copy MUST stay at rest at the destination, and a reported position beyond the acceptance threshold MUST be corrected to it, whether or not the input says `HandledTeleport` and even when that input would otherwise be trusted. A respawn MUST NOT count as a teleport: the next input is simulated from the spawn point.

#### Scenario: An input sent before the teleport
- **WHEN** `/tp` moves a player 8 blocks and its next input still reports the old position
- **THEN** that input is corrected to the destination with zero velocity and on the ground, and the player stays at the destination

#### Scenario: A client that never follows
- **WHEN** a client ignores a teleport and every correction (phase `tp_ignore_uncorrected`)
- **THEN** the copy stays at the destination and the client is corrected on the inputs BDS corrected

#### Scenario: A respawn the client ignores
- **WHEN** a respawned client's next input still reports where it died
- **THEN** that input is corrected to the copy simulated from the spawn point through that input

Evidence: crates/unastar/src/entity/player_life/authority.rs (`PlayerMotion::teleported`, `PlayerMotion::respawned`), crates/unastar/src/command/exec/teleport.rs, crates/unastar/src/server/game/item_use/mod.rs (`teleport`), crates/unastar/src/server/game/plugins.rs, crates/unastar/src/entity/player_life/respawn.rs, crates/unastar/src/server/game/command_tests.rs (`a_teleport_cannot_be_undone_by_the_input_already_on_its_way`), crates/unastar/src/entity/player_life/tests/authority.rs (`the_copy_moves_and_corrects_like_bds`), crates/unastar/src/entity/player_life/tests/respawn.rs (`the_copy_of_the_player_respawns_with_it`)

### Requirement: Movement the simulation does not cover is trusted
The server SHALL take a client's state without judging it where the simulation does not reproduce vanilla: flight in a game mode that can fly, nearby blocks with rules of their own, movement enchantments where they act, a crawl space, a client only slower than the copy's simulation of its keys, or the first input after a join or respawn near the spawn point. Each trust MUST be bounded by the move it allows.

#### Scenario: Replayed vanilla movement
- **WHEN** the BDS movement capture's phases (walking, sprinting, sneaking, jumps, swims, glides, falls onto slime, beds, hay, water and powder snow, fire, lava, knockback) are replayed
- **THEN** the server sends no correction BDS did not send, and every correction it sends carries BDS's position and velocity

#### Scenario: Flying
- **WHEN** a flying creative player reports a position 10 blocks above the copy
- **THEN** the copy takes it and no correction is sent

#### Scenario: Teleport-sized jump while flying
- **WHEN** a flying creative player reports a position 100 blocks from the copy, twice
- **THEN** both inputs are rejected with the warning `Rejected implausible PlayerAuthInput movement delta`, the copy stays where it was and no correction is sent

#### Scenario: Claimed flight
- **WHEN** a survival client sends `StartFlying` with a position 5 blocks above the copy
- **THEN** the flag is ignored and the input is judged and corrected

#### Scenario: Situations the simulation does not cover
- **WHEN** a standing player sends an input next to falling water, on powder snow in leather boots, under a block at eye height
- **THEN** the input is trusted and no correction is sent

#### Scenario: Enchanted gear and weaving
- **WHEN** a client reports, input by input, the positions of any BDS trace of `corpus-gear.json`, wearing what the scenario wears when it wears it: depth strider in water, soul speed on soul sand and soil, swift sneak, or under weaving in cobwebs
- **THEN** each input is judged, not trusted, and no correction is sent, but in powder snow
- **AND** a client that is hit and stands still in any of them is corrected as on plain stone

#### Scenario: A sprint is what the client says it does
- **WHEN** a client holds the sprint key or sends `StartSprinting`, and does not send `Sprinting`
- **THEN** its copy walks, as on BDS
- **AND** one that sends `Sprinting` and never `StartSprinting` sprints, and the player with it: in what it is told, in its speed attribute and in the food it costs

#### Scenario: A riptide spin
- **WHEN** a client starts a riptide spin twice after one draw of the trident in water
- **THEN** the copy gets the push of the trident's level once, on top of its own velocity, and both inputs are judged

#### Scenario: Situations the movement differential confirmed
- **WHEN** a standing player sends an input under slowness or levitation, next to scaffolding, a lava source or a bubble column, or in flowing water
- **THEN** the input is judged, not trusted

#### Scenario: A swimmer's height the simulation is not sure of
- **WHEN** a player swims with the jump key held, or at the surface, whatever its speed and however it turns its look, or goes under again after its swim stopped there
- **THEN** the copy follows the height and vertical velocity it reports as far as the rules in question can take them, and judges the input as any other
- **AND** a knockback it refuses is corrected

#### Scenario: A false height repeated
- **WHEN** a client reports the highest position it can, the same position again or a false velocity, for 400 inputs, swimming or in a bubble column
- **THEN** a swimmer rises no more than 1.5 blocks over the water, a rider higher than an honest one only by the tenth of a block an input that is accepted of anyone, and both fall back

#### Scenario: A position a little inside a block
- **WHEN** a client reports a position up to 0.005 blocks inside a floor, a roof or a wall, again and again
- **THEN** the copy stays on its side of that block
- **AND** a client the wire's rounding puts 0.000015 blocks into the floor it stands on is not corrected

#### Scenario: A closed room
- **WHEN** a client in a room without an opening, up to 100,000 blocks from the origin, presses anything, swims, glides, changes its pose, bends its positions or is trusted, while blocks in the room come and go
- **THEN** the copy stays in the room, also in one only a crawling player fits

#### Scenario: Movement BDS made itself
- **WHEN** a client reports, input by input, the positions of any committed BDS trace of the movement corpus
- **THEN** no correction is sent
- **AND** of the measured traces only the players of those listed by the rule still missing are corrected, none of them for turning its look while it surfaces

#### Scenario: The movement attribute under effects
- **WHEN** a player sprints under slowness II
- **THEN** its movement attribute is 0.091 with the `MovementSlowdown` modifier (-0.3) listed before the sprint's

#### Scenario: A slower client
- **WHEN** a client eats while it walks, or holds the sprint key at 6 food, and so moves slower than the copy's simulation of its keys
- **THEN** each such input is taken and no correction is sent

#### Scenario: A knockback refused
- **WHEN** a client stands still after the server knocks it back
- **THEN** its inputs are judged, not taken as slower, and it is corrected

#### Scenario: A riptide spin with nothing drawn
- **WHEN** a client with a riptide trident by water that it has not drawn says it starts a spin
- **THEN** its input is judged: only a velocity the server gives the player throws it

#### Scenario: Out of a near trust's reach
- **WHEN** a client next to a ladder reports a position 10 blocks away or inside the wall beside it, or claims a crawl space 5 blocks away
- **THEN** the input is judged and corrected

#### Scenario: A bounded velocity
- **WHEN** a flying player's input reports a velocity of 1e30 blocks a tick
- **THEN** the copy's velocity is 4 blocks a tick on that axis

#### Scenario: Judging resumes where the client is
- **WHEN** a client starts sprinting during trusted inputs and keeps sprinting after they end
- **THEN** the copy follows it exactly, at sprint speed, without a correction

Evidence: crates/unastar/src/entity/player_life/authority.rs (`MotionTable`, `Trust`, `Situation`, `PlayerMotion::input`), crates/unastar/src/server/game/movement.rs (`judge_position`, `situation_of`, test `moves_within_the_delta_are_accepted_and_larger_ones_rejected`), crates/unastar/src/entity/player_life/tests/authority.rs (`flight_is_trusted_within_64_blocks`, `a_trusted_velocity_is_bounded`, `a_survival_client_cannot_fly`, `situations_the_simulation_does_not_cover_are_trusted`, `a_slower_client_is_taken`, `a_knockback_must_be_followed`, `near_trusts_do_not_reach_far`, `a_riptide_pushes_the_copy_once`, `a_riptide_started_too_soon_pushes_the_next_input`, `a_worn_out_elytra_glides_nowhere`, `no_word_about_a_glide_spares_a_fall`, `a_push_carries_no_claimed_velocity_along`, `a_sprint_goes_on_after_trusted_inputs`, `waterlogged_blocks_are_water_and_falling_water_is_trusted`), crates/unastar/src/server/game/attributes.rs (`effect_modifiers_are_listed_as_bds_sends_them`), crates/unastar-rules/src/movement/authority.rs (`follow`), crates/unastar-rules/src/movement/tests.rs (`a_dishonest_swimmer_gains_nothing_by_repeating`, `a_dishonest_rider_gains_nothing_by_repeating`, `a_swimmer_cannot_refuse_a_knockback`), crates/bds-sweep/tests/movement_diff.rs (`unastar_moves_like_bds_in_every_scenario`, `a_player_moving_as_bds_did_is_never_corrected`, `a_player_moving_as_bds_measured_is_corrected_only_where_listed`), crates/unastar/src/entity/player_life/tests/movement.rs (`assert_corrections_like_bds`), [docs/parity/systems.toml](../../../docs/parity/systems.toml) (`player.movement`)

### Requirement: A trust gives a client nothing it could not do
For every trust but flight the copy SHALL simulate the input and follow the client no farther than it could have come itself with what the trust is about: in position, along a way the player's box fits through; in velocity; and in ground contact. What is left MUST be judged like any other input. A knockback SHALL keep half of the copy's velocity, never of the reported one.

#### Scenario: A slower client that reports a high speed
- **WHEN** a client walks one input a little short, reports a velocity of 4 blocks a tick, and agrees with the copy on the next
- **THEN** the first is taken, and the copy moves less than 0.3 blocks on the second

#### Scenario: Ground in the air
- **WHEN** a falling client reports a vertical collision, a jump and any vertical velocity, input after input
- **THEN** the copy has no ground contact, does not jump and falls as an honest player's does
- **AND** so does one beside a wall that reports a position up to 0.003 blocks inside it

#### Scenario: A knockback ignored where the client is trusted
- **WHEN** a client in powder snow in leather boots, falling water or a crawl space is hit 20 times in 200 inputs and stands still, or shows only the height of each knockback
- **THEN** it is corrected, and its copy moves most of the way an honest player's does

#### Scenario: A knockback turned around by the reported velocity
- **WHEN** the first input after each hit reports an honest position, ground contact and a velocity of 64 blocks a tick towards the attacker, in any of those places
- **THEN** the hits push the client back as far as one that reports the truth and presses the same keys, or lets go of them for that input, but for 6 blocks in 400 inputs

#### Scenario: A fall into powder snow
- **WHEN** a client that does not know of the snow falls 10 blocks into it (`powder_snow_10`, input 903)
- **THEN** the copy stops at the snow's 0.9 and sinks in from there, and the correction carries BDS's position and velocity

#### Scenario: A glide that ends
- **WHEN** a gliding client presses the jump key, its elytra is taken off, or the server ends the glide
- **THEN** its copy falls, from the input of the press or from the next one on
- **AND** a client that sends `StartGliding` or `StopGliding` without the key starts and ends nothing, and one that holds the key has pressed it once
- **AND** a press in an input that is not played counts with the next one that is
- **AND** a press less than 11 inputs after the one that opened the elytra closes nothing, as on BDS

#### Scenario: Several glides in one tick
- **WHEN** a client's inputs open and close its elytra several times and reach the server within one tick
- **THEN** the player and its viewers are told of each opening and closing with the input that did it
- **AND** each closing starts the 20 ticks to the next point of wear anew

#### Scenario: An elytra and creative flight
- **WHEN** a creative player starts to fly out of a glide, or ends its flight with a double tap of the jump key and `StopFlying`
- **THEN** the glide ends with the flight's first input, and one begins with the input that ends the flight, as on BDS

#### Scenario: An elytra that is worn out
- **WHEN** a client whose elytra has one durability left presses the jump key again and again, 60 blocks up
- **THEN** neither its copy nor the player glides, and it falls as without an elytra

#### Scenario: A glide that saves nobody
- **WHEN** a client says it starts a glide with its jump, or opens its elytra 1 to 4 inputs above the ground after a fall of 15 to 60 blocks, or reports each height up to 0.099 too high
- **THEN** the fall hurts it as much as without, as the copy did not glide or came into each tick faster than 0.5 blocks

#### Scenario: A knockback shown late in a fall
- **WHEN** a client beside falling water is hit at the edge of a cliff 15 blocks high and shows it 5 to 19 inputs later, or never
- **THEN** the fall counts for 14 blocks or more

#### Scenario: Throws that add up
- **WHEN** the server adds 3 blocks a tick to a gliding player's own velocity every 10 inputs
- **THEN** the player gets no faster than 4 blocks a tick

#### Scenario: Angles no head can have
- **WHEN** a gliding client sends a pitch of -320 with every input, or for 60 inputs and then -40 for 80, which BDS takes as sent and lets gain speed from nothing
- **THEN** it glides as at a pitch of 40, the one from -90 to 90 with the same sine, gets no faster than an honest glide and never above where it began
- **AND** a yaw or head yaw more than a whole turn off is wrapped, and throws, shots, clicks and viewers go by the same angles

#### Scenario: A body that is very fast
- **WHEN** a copy has any velocity, up to the largest number there is
- **THEN** one input moves it at most 32 blocks along an axis and reads a bounded number of blocks

#### Scenario: A place behind a wall
- **WHEN** a client that just joined reports a free place behind a wall one block thick
- **THEN** the copy stays before the wall

#### Scenario: Something moves a player
- **WHEN** a piston, its blocks or the lid of a shulker or of its box move a player
- **THEN** the server moves its own copy in the same tick, as far as there is room, whatever the client reports
- **AND** a client that is still where it was, or between two pushes, is not corrected for up to 20 inputs, and then it is
- **AND** that covers the push alone: a client that is late for what the copy does after it by its own speed (the flight slime gives it, the fall off a carried block) is corrected onto it, as on BDS

#### Scenario: Something in the way of a push
- **WHEN** a piston or a lid moves a player against a block, the head of a piston at rest, an open lid or an actor that carries players
- **THEN** its copy stops there and does not come out behind it

#### Scenario: Standing on an actor
- **WHEN** a player stands on a boat, a chest boat, a shulker or a happy ghast, or on the head of a piston
- **THEN** its copy has ground there, and a place its client claims a little inside of it is not taken

#### Scenario: A block set into a player
- **WHEN** a block that is no door, trapdoor or fence gate is set into a player at its feet
- **THEN** its copy is pushed out as BDS pushes its own, and a client that moves so is not corrected

#### Scenario: The best hostile sequence
- **WHEN** a client plays the best of the lies, angles no head can have, hits, teleports, rockets, throws and keys a search finds, for 400 inputs
- **THEN** no trust carries it farther or higher than an honest player gets there or the judgement alone lets it, give or take a tenth
- **AND** the judgement alone gives it no more than a tenth and 5 blocks a second over the honest player

#### Scenario: Honest players
- **WHEN** a player eats, is too hungry to sprint, or hears of hits, effects and corrections up to 10 inputs late
- **THEN** it is corrected in no more of 100 random worlds than when its state was taken as reported
- **AND** one that hears of everything in time and presses what the copy knows of is never corrected, also in enchanted boots and leggings, wading, or opening and closing an elytra

Evidence: crates/unastar-rules/src/movement/server.rs (`Motion::input`, `Allowance`, `Way::take`), crates/unastar-rules/src/movement/server/tests.rs (`a_slower_client_gains_no_speed`, `a_slower_client_in_the_air_has_no_ground`, `a_wall_beside_a_slower_client_is_no_ground`, `a_knockback_cannot_be_ignored_where_a_client_is_trusted`, `a_hit_cannot_be_turned_around_by_what_is_said_of_the_velocity`, `a_fall_into_powder_snow_sinks_from_its_top_as_on_bds`, `a_glide_ends_when_anybody_ends_it`, `a_worn_out_elytra_starts_no_glide`, `an_elytra_does_not_close_right_after_it_opened`, `a_glide_that_ended_between_two_ticks_is_told`, `the_copy_says_what_a_fall_is_counted_by`, `what_the_server_gives_does_not_add_up`, `no_trust_gains_speed`, `powder_snow_is_ground_only_in_leather_boots`, `a_spawn_gives_no_speed_and_no_ground`, `nothing_is_taken_through_a_wall`, `a_pitch_no_head_can_have_carries_no_glide`, `angles_no_head_can_have_are_brought_into_range`, `no_speed_makes_an_input_slow`, `a_long_way_reads_the_blocks_along_it`), crates/unastar-rules/src/movement/server/attack.rs (`no_hostile_sequence_beats_the_judgement`), crates/bds-sweep/tests/movement_server.rs (`honest_players_in_random_worlds_are_corrected_no_more_than_before`), crates/bds-sweep/tests/movement_diff.rs (`unastar_closes_an_elytra_like_bds`, `an_elytra_opens_and_closes_like_bds`), crates/unastar/src/entity/player_life/tests/movement.rs (`a_glide_in_one_batch_is_told_input_by_input`), crates/unastar/src/entity/player_life/tests/authority.rs (`a_sprint_nobody_named_costs_as_much`), crates/unastar/src/server/game/movement.rs (`process_auth_input`, test `angles_no_head_can_have_are_brought_into_range`), [docs/decisions/0135](../../../docs/decisions/0135-bound-every-trust-by-the-copys-own-simulation.md)

### Requirement: A client's inputs are held to the server's time
The server SHALL simulate no more movement inputs of a player than 20 for each second of real time. A client that was silent MUST be able to catch up on up to 100 inputs, and on all it played while the server itself stood still. An input past that MUST NOT be played: the copy stays, and a client that says it is elsewhere is corrected, at most every sixth input, never disconnected. Of such an input only rotation, toggles and block actions count.

#### Scenario: More inputs than time
- **WHEN** a client sends 40, 60 or 400 inputs a second, honest ones or lies, hit or not
- **THEN** its player gets no farther than one that sends 20 a second, and it is corrected

#### Scenario: A lag spike
- **WHEN** a client is silent for up to five seconds and then sends all it played meanwhile at once
- **THEN** every input is simulated and no correction is sent

#### Scenario: A server that stood still
- **WHEN** the server does nothing for ten seconds and 200 inputs of a client wait for it
- **THEN** all of them are simulated, also if up to three in four of the packets read with them are others
- **AND** so are those of a lag of up to five seconds before it
- **AND** what is left of that time a tick for every 16 inputs later is gone, whatever the client sends

#### Scenario: A slow server
- **WHEN** a server manages 5 ticks a second and a client stands still for ten minutes, then sends all it can
- **THEN** no more than 100 inputs beyond the time that goes by are simulated

#### Scenario: A fall with extra inputs
- **WHEN** a client sends two inputs a tick while it falls 12 blocks
- **THEN** the fall hurts it as much as with one

#### Scenario: A mount and another dimension
- **WHEN** a player that has used up its time gets into a boat and reports 20 rows at once, or changes dimension
- **THEN** it has no more time than before: the boat goes as far as one input takes it

Evidence: crates/unastar-rules/src/movement/pace.rs (`Pace`, tests `a_fast_client_plays_no_more_than_the_time_that_went_by`, `an_honest_client_is_never_held`, `a_long_silence_counts_for_five_seconds`, `a_server_that_stood_still_plays_what_came_meanwhile`, `a_slow_server_is_no_store`, `no_input_of_a_bad_connection_is_held`), crates/unastar-rules/src/movement/server.rs (`Motion::hold`), crates/unastar-rules/src/movement/server/tests.rs (`sending_more_inputs_moves_nobody_faster`, `an_input_that_is_not_played_forgives_nothing`), crates/unastar/src/server/game/movement.rs (`InputPace`), crates/unastar/src/entity/player_life/tests/authority.rs (`sending_more_inputs_moves_nobody_faster`, `more_inputs_make_no_fall_shorter`), crates/unastar/src/entity/player_life/tests/boats.rs (`a_driver_has_no_more_time_than_on_foot`), [docs/decisions/0135](../../../docs/decisions/0135-bound-every-trust-by-the-copys-own-simulation.md)

### Requirement: The copy's position and velocity are always numbers
Whatever the blocks around a player and whatever it sends, the server's copy SHALL have a finite position and velocity after every simulated input. Where the simulation works out one that is not, the copy MUST keep its last good one and the server MUST log an error; a teleport or push that is not finite is ignored.

#### Scenario: Landing and stepping up onto a bed
- **WHEN** a player lands beside a bed and steps up onto it in the same input
- **THEN** its copy stands on the bed at a finite velocity

#### Scenario: Any block and any key
- **WHEN** a player at any speed presses anything for 25 inputs among blocks that bounce, slow, lift or push it
- **THEN** the simulation never works out a number that is not finite

#### Scenario: A rule that fails
- **WHEN** the simulation works out an infinite velocity
- **THEN** the copy keeps the position and velocity it had, and the input reports the failure

Evidence: crates/unastar-rules/src/movement/mod.rs (`step`, `Changes::not_finite`), crates/unastar-rules/src/movement/tests.rs (`landing_and_stepping_up_onto_a_bed_moves_a_body_to_a_real_place`, `no_block_moves_a_body_to_no_number`, `a_step_that_works_out_no_number_keeps_the_last_good_one`), crates/unastar/src/entity/player_life/authority.rs (`PlayerMotion::input`, `PlayerMotion::pushed`)

### Requirement: A riding player is moved by its mount, not by its inputs
While a player rides, the server SHALL NOT simulate or judge its inputs, nor read their position, velocity, flight, sprint, swim or glide. Its position MUST be its seat on the mount, which the server moves, and it is sent no correction. View, keys, sneak, item uses and block actions still count. Plugins MUST hear of every move of a ride as `on-player-move`. When the ride ends, the server's copy MUST be placed where the player is put, and judging resumes with the next input.

#### Scenario: A lying rider
- **WHEN** a client on a saddled pig reports positions 40 blocks away with flight, jump, sprint and glide flags
- **THEN** the pig walks at its own speed along the client's view, the player stays on its seat and no correction is sent

#### Scenario: A non-finite input
- **WHEN** a riding client sends an input with a NaN position or rotation
- **THEN** the input is rejected whole, as on foot

#### Scenario: A rider that dies
- **WHEN** a rider dies far from where it mounted and its client sends another input
- **THEN** the player stays where it died

Evidence: crates/unastar/src/entity/riding/mod.rs (`mount`, `dismount`), crates/unastar/src/entity/riding/seats.rs (`seated`, `seat_riders`), crates/unastar/src/server/game/movement.rs (`process_auth_input`), crates/unastar/src/entity/player_life/tests/riding.rs (`a_lying_client_moves_neither_its_mount_nor_itself`, `plugins_hear_of_every_move_of_a_ride`, `a_rider_that_died_on_the_way_lies_where_it_died`), [docs/decisions/0086](../../../docs/decisions/0086-a-ridden-mob-is-moved-by-the-server.md)

### Requirement: A ride is no way through a wall
A player SHALL mount by its own use only a mob whose definition takes it, with a free seat, in reach and in a straight line of sight; it looks from its body when a block separates that from its eyes. Mounts MUST NOT form a ring or a stack of more than 8. A rider that gets off SHALL be put beside the mount only where the way out of the mount's own space is free, with room and ground there, else in the mount's box.

#### Scenario: A mount in a pen
- **WHEN** a client uses a saddled pig 2 blocks away that stands in a closed stone pen
- **THEN** the player does not mount it, and its ride button shows no text

#### Scenario: A low ceiling
- **WHEN** a rider whose head is above a slab ceiling uses a mount standing on that ceiling
- **THEN** it stays on its own mount

Evidence: crates/unastar/src/entity/riding/mod.rs (`can_ride`), crates/unastar/src/entity/riding/requests.rs (`may_mount`, `sees`), crates/unastar/src/entity/riding/place.rs (`beside`, tests `a_rider_never_leaves_through_a_roof`, `a_rider_never_leaves_through_a_lid_over_a_low_mount`), crates/unastar/src/entity/player_life/tests/riding.rs (`a_mount_in_a_closed_pen_is_out_of_reach`, `a_ride_is_no_way_through_a_low_ceiling`, `clicks_the_server_refuses_mount_nothing`), crates/unastar/src/entity/mob/tests/riding.rs (`stacks_are_bounded_and_never_form_a_ring`)

### Requirement: A ride never ends a fall
Mounting while falling SHALL land the player on the mount. A mount's landing SHALL be its riders' too, by their own rule and on the block the mount stands on, unless falls do nothing to the mount. A rider that gets off or changes a falling mount MUST keep what it fell: it lands with it when it is put on the ground, or falls on.

#### Scenario: Getting off just above the ground
- **WHEN** a mount has fallen about 10 blocks and its rider asks to get off 2 blocks above the ground
- **THEN** the rider stands on the ground beside it and takes the damage of the whole fall

#### Scenario: Jumping off a falling mount
- **WHEN** a rider gets off a falling mount more than 3 blocks above the ground with the jump key held
- **THEN** it does not jump and takes the damage of the whole fall when it lands

#### Scenario: Mounting at the last moment
- **WHEN** a player that has fallen about 10 blocks mounts a pig on the ground
- **THEN** it sits on the pig and takes the damage of the fall, and its hits of that tick count as standing

Evidence: crates/unastar/src/entity/riding/falls.rs, crates/unastar/src/entity/player_life/environment.rs (`end_fall`, `land_fall`), crates/unastar/src/entity/player_life/tests/riding.rs (`a_rider_lands_with_its_mount`, `leaving_a_falling_mount_does_not_end_the_fall`, `a_rider_that_gets_off_in_mid_air_falls_on`, `mounting_ends_a_fall_by_landing`), crates/unastar/src/entity/mob/tests/riding.rs (`riders_share_their_mounts_landing`)

### Requirement: Block interaction requires reach and a building game mode
Every block break action, click and placement SHALL pass `can_interact`: the player has a game mode that can break blocks (survival or creative), a finite server-tracked position, the target is inside the world height in a loaded chunk, and the nearest point of the target block is within 5 blocks of that position (6 in creative). A failed check MUST change nothing and send an `UpdateBlock` with the server's block; a failed click also resends the neighbour and the inventory.

#### Scenario: Out of reach
- **WHEN** a survival player tries to break a block beyond reach
- **THEN** the block is unchanged

#### Scenario: Adventure mode
- **WHEN** an adventure player sends a break for a block within reach
- **THEN** the block is unchanged

Evidence: crates/unastar/src/server/game/blocks.rs (`can_interact`, `correct_block`, `handle_block_click`, tests `distant_break_leaves_block_unchanged`, `adventure_break_leaves_block_unchanged`, `forged_placement_sends_authoritative_block_and_inventory_corrections`), crates/unastar/src/entity/components/player.rs (`GameMode::can_break_blocks`)

### Requirement: Survival breaking advances once per input on the server
The server SHALL advance each survival break's progress by its own per-input break fraction for the held item, block and player state, once per accepted `PlayerAuthInput` of the breaking player (idle inputs too), never on a tick without one. The block MUST break only when that progress completes, by the server itself; an earlier `PredictDestroyBlock` MUST get `UpdateBlock` corrections and not end the break. Creative players break instantly. At most 64 block actions per input are processed.

#### Scenario: Skipping the mining time
- **WHEN** a survival player sends `PredictDestroyBlock` on the 8th input of a 15-input break
- **THEN** the block is unchanged, the client receives `UpdateBlock` corrections, and the block still breaks on the 15th input

#### Scenario: The server completes the break
- **WHEN** a survival player breaking dirt by hand keeps sending inputs without predicting the break
- **THEN** the block breaks on the 15th input

#### Scenario: A frozen client
- **WHEN** a breaking player sends no `PlayerAuthInput` for ten server ticks
- **THEN** the break does not advance during those ticks and still completes on its 15th input

Evidence: crates/unastar/src/server/game/blocks.rs (`MAX_BLOCK_ACTIONS`, `process_auth_input_block_actions`, `advance_breaking`, `refuse_prediction`, `break_block`, `player_break_ticks`, tests `survival_breaks_advance_per_input_and_refuse_early_predictions`, `break_time_uses_tool_and_ground_state`, `block_actions_past_the_per_input_limit_are_ignored`), crates/unastar/src/server/game/blocks/breaking_tests.rs (`survival_breaking_answers_every_input_like_bds`, replaying `testdata/bds-breaking.jsonl`), crates/unastar/src/entity/components/player.rs (`BreakingState`), crates/unastar/src/server/game/movement.rs (`apply_movement`), [docs/parity/systems.toml](../../../docs/parity/systems.toml) (`player.block_breaking`), [docs/quirks/bds.md](../../../docs/quirks/bds.md) (Blocks / mining: the packets that answer each input, and when a break ends)

### Requirement: Placement uses the server's held stack
A placement SHALL take the block from the stack the server holds in the selected hotbar slot, never from the item named in the packet, and MUST be refused when that slot is empty, over its stack size, not a block, or when the block would intersect the placing player. In survival an accepted placement MUST consume exactly one item. The world and inventory MUST change only after plugin dispatch, with inventory and game mode re-checked at commit.

#### Scenario: No owned item
- **WHEN** a client sends a placement while its selected slot is empty on the server
- **THEN** no block is placed and corrections are sent

#### Scenario: Replayed commit
- **WHEN** the same accepted survival placement event is committed twice
- **THEN** the block is placed once and exactly one item is consumed

Evidence: crates/unastar/src/server/game/blocks.rs (`held_block`, `commit_block_event`, tests `placement_without_owned_item_is_rejected`, `placing_inside_the_player_is_rejected`, `allowed_survival_place_consumes_exactly_one_and_cannot_replay_over_block`, `deferred_place_revalidates_inventory_and_mode_before_commit`, `placement_waits_for_plugins_before_world_or_inventory_changes`), [docs/parity/systems.toml](../../../docs/parity/systems.toml) (`player.block_placing`)

### Requirement: Item stack requests are validated and atomic
Each `ItemStackRequest` SHALL be applied to a staging copy of the player's containers and committed only if every action succeeds; any failure MUST leave inventories, cursor, crafting state and world drops unchanged and answer only the failure status. Sources and destinations MUST be checked against the server's stacks and the open screen. The answers and status codes match BDS (see the `player.inventory` parity row and the Inventory quirks).

#### Scenario: Late failure rolls back
- **WHEN** a request drops a stack and moves items, and a later action in the same request fails
- **THEN** the failure status has no containers, no drop is staged, no equipment changes and every slot keeps its stack and stack id

#### Scenario: Destroy outside creative
- **WHEN** a survival player sends a `Destroy` action
- **THEN** the request fails with status 60 and the stack is kept

Evidence: crates/unastar/src/server/game/inventory/engine.rs (tests `engine_answers_like_bds_inventory_moves`, `later_action_failure_rolls_back_moves_cache_equipment_and_drops`, `transfer_validation_order_aliases_and_screen_constraints_are_stable`, `destroy_is_creative_screen_gated_and_consume_is_not_a_free_removal`, `unknown_recipe_rejects_and_rolls_back_the_entire_frame`), crates/unastar/src/server/game/inventory/mod.rs (`apply_inventory`, test `failed_grid_frame_rolls_back_input_output_and_all_world_drop_side_effects`), [docs/parity/systems.toml](../../../docs/parity/systems.toml) (`player.inventory`), [docs/quirks/bds.md](../../../docs/quirks/bds.md)

### Requirement: Invalid request ids end the session's inventory input
An `ItemStackRequest` whose client request id is non-negative or even SHALL be a fatal protocol violation: the server MUST answer with a `PacketViolationWarning` of severity terminating-connection, MUST NOT apply that request or any inventory packet queued after it, and the network loop MUST close the connection once the warning is sent.

#### Scenario: Request id 0
- **WHEN** a client sends request id 0 followed by a `MobEquipment` selecting slot 7
- **THEN** a `PacketViolationWarning` is sent, the held slot stays 0 and the inventory is unchanged

Evidence: crates/unastar/src/server/game/inventory/mod.rs (`invalid_request_warning`, `FatalInventoryRequest`, tests `fatal_request_ids_warn_and_stop_queued_inventory_actions_until_transport_closes`, `terminating_warning_matches_retained_bds_positive_id_capture`), crates/unastar/src/server/game/inventory/engine.rs (test `invalid_request_ids_are_fatal_and_cannot_mutate_or_assign_cache`)

### Requirement: Legacy inventory transactions are checked against server stacks
A normal `InventoryTransaction` SHALL only touch the main inventory (container 0), each slot at most once, with every `from_item` equal to the server's stack (prediction ids aside) and every item registered with a valid stack size. Outside creative the total count of each item identity, including damage and NBT, MUST be conserved. Any failure MUST change nothing and resend the inventory. Received transactions MUST be logged at trace level only.

#### Scenario: Forged creation in survival
- **WHEN** a survival, adventure or spectator player sends a transaction turning an empty slot into 16 items
- **THEN** it is refused and the slot stays empty

#### Scenario: Forged metadata
- **WHEN** a survival player sends a transaction that changes a stack's aux value, block runtime id or user data, or empties the slot
- **THEN** it is refused and the stack keeps its 8 items

#### Scenario: Transaction logging
- **WHEN** a client sends any `InventoryTransaction`
- **THEN** no `info`-level event is logged for it, so clients cannot drive the default log volume

Evidence: crates/unastar/src/server/game/inventory/mod.rs (`apply_normal_actions`, `validated_item`, tests `forged_stacks_are_rejected_without_truncation`, `stale_from_item_rejects_entire_transaction`, `survival_moves_conserve_items_and_clear_source`, `unsupported_sources_containers_and_repeated_slots_are_atomic`, `creative_creation_requires_server_creative_mode`, `survival_cannot_change_item_metadata_or_destroy_items`, `inventory_transactions_are_not_logged_at_info`)

### Requirement: Creative item creation requires server-side creative mode
Creating items from the creative menu (`CraftCreative`) SHALL succeed only when the server has the player in creative mode, and the created stack MUST be the server's advertised creative item, not one described by the client.

#### Scenario: Survival creative request
- **WHEN** a survival player sends a creative take of 16 items
- **THEN** the request fails with `Error`, nothing changes, and only the status is sent

Evidence: crates/unastar/src/server/game/inventory/engine.rs (`craft_creative`), crates/unastar/src/server/game/inventory/mod.rs (`creative_stack`, test `rejected_creative_requests_change_nothing_and_send_only_the_status`), crates/unastar/src/server/game/inventory/creative_tests.rs (`creative_menu_take_to_cursor_then_place_full_stack`)

### Requirement: Item use acts on the server's selected stack and clock
Air use (eating, drinking, bows, throwables) SHALL use the item the server holds in the selected hotbar slot and never the client's item description. Eating and drinking MUST finish on the server's tick count once the item's use duration passes; switching slots or releasing MUST cancel it. Food MUST be consumed once per completed use outside creative. Timings follow the Items quirks.

#### Scenario: Server-timed eating
- **WHEN** a hungry player starts eating and sends nothing more
- **THEN** the server finishes eating after the use duration and consumes one item

#### Scenario: Cancelled by slot change
- **WHEN** the player selects another hotbar slot while eating
- **THEN** eating stops and nothing is consumed

Evidence: crates/unastar/src/server/game/item_use/mod.rs, crates/unastar/src/server/game/item_use/tests.rs (`the_server_finishes_eating_after_the_use_duration`, `an_early_consume_finishes_at_once`, `switching_slots_or_releasing_cancels_eating`, `creative_players_eat_when_full_without_using_up_the_item`), [docs/quirks/bds.md](../../../docs/quirks/bds.md) (Items / eating)

### Requirement: Command permission is decided by the server
Player commands SHALL run with permission `any`, or `gamedirectors` when the player is an operator; console lines MUST run as `owner`. A command whose captured permission level is above the source's MUST answer `commands.generic.error.permissions` and MUST NOT run. A player SHALL be an operator only when `permissions.json` or `server.operators` list the XUID its login proved, or by the console's `/op`. Chat MUST carry the server's name for the sender. See the Commands quirks.

#### Scenario: Member runs an operator command
- **WHEN** a non-operator player runs `/summon minecraft:cow 6 70 9`
- **THEN** the answer is `commands.generic.error.permissions` naming `summon` and no cow spawns

#### Scenario: Configured operator
- **WHEN** a player whose login proved XUID `2535400000000042` joins a server whose operators are `2535400000000042`
- **THEN** it is an operator, and a player with another XUID or none is not, whatever its name is

#### Scenario: Every overload
- **WHEN** a member, a visitor or a custom player sends any overload of any command above `any`, by its name or an alias
- **THEN** each answer is `commands.generic.error.permissions` and nothing changes

#### Scenario: A command block runs a command
- **WHEN** a command block, a minecart with one or an NPC runs a command, whoever wrote it
- **THEN** it runs with permission `gamedirectors`: `/kick` works, `/op` and `/stop` answer `commands.generic.error.permissions`

Evidence: crates/unastar/src/command/mod.rs (`prepare`), crates/unastar/src/command/context.rs (`player_permission`, `CommandSource::server`), crates/unastar/src/command/exec/op.rs (`OperatorList::level`, test `operators_cannot_op_like_bds`), crates/unastar/src/server/game/commands.rs (`handle_text`, tests `members_get_the_bds_permission_error_for_operator_commands`, `console_lines_run_with_server_permission`), crates/unastar/src/server/game/privilege_tests.rs (`players_run_no_overload_above_their_level`), crates/unastar/src/server/game/operator_blocks/tests/hostile.rs (`a_stored_command_may_run_these_commands_only`, `stored_commands_have_no_console_rights`), crates/unastar/src/server/game/mod.rs (test `configured_operators_are_granted_on_join_by_proven_xuid`), [docs/parity/commands.toml](../../../docs/parity/commands.toml) (`teleport`), [docs/quirks/bds.md](../../../docs/quirks/bds.md) (Commands / permission)

### Requirement: No client input raises permissions
Nothing a client sends (login, packet, command, name, text) SHALL give a player an operator ability or another source's rights. A level SHALL belong to a proven XUID and reach every session of that account; without one, operator rights MUST end when the player leaves, and no name that several accounts online have, typed or in a selector, SHALL make an operator. An operator's client MAY only make others visitors, members or custom players without operator abilities. No setting changes this.

#### Scenario: Claimed identity
- **WHEN** a client joins a server without `online_mode` with the operator's name and XUID in an unsigned login
- **THEN** it joins as a member and `/difficulty hard` answers `commands.generic.error.permissions`

#### Scenario: Permission request
- **WHEN** a client sends `RequestPermissions` with level operator, or custom flags with an operator ability, for itself or another player
- **THEN** nobody's level changes, also when the sender is an operator

#### Scenario: A name taken over
- **WHEN** the console ops a player without an XUID, it leaves, and another client joins under its name
- **THEN** the newcomer is a member

#### Scenario: A name two players have
- **WHEN** two players without an XUID are online as `Steve` and the console types `/op Steve` or `/op @a[name=Steve]`
- **THEN** the answer is `commands.generic.tooManyTargets` and neither is an operator

#### Scenario: Two sessions of one account
- **WHEN** one of two sessions of an operator's account is made a member
- **THEN** neither session is an operator

Evidence: crates/unastar/src/command/exec/op.rs (`OperatorList::level`, `give_level`, `targets`, tests `changes_apply_to_players_who_rejoin`, `a_level_reaches_every_session_of_the_account`, `a_name_two_players_have_makes_no_operator`), crates/unastar/src/server/game/client_packets/permissions.rs (`permissions_requested`), crates/unastar/src/server/game/privilege_tests.rs, crates/unastar/tests/identity_loopback.rs (`a_claimed_identity_gives_no_operator_rights`), [docs/research/privilege-audit.md](../../../docs/research/privilege-audit.md), decisions [0111](../../../docs/decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md) and [0112](../../../docs/decisions/0112-give-operator-rights-to-proven-accounts-only.md)

### Requirement: Late commands run with the rights that are left
A command that runs later than it was given, a queued request or a scheduled function, SHALL run with the rights its player has when it runs, and never with more than that player had when it gave the command. Once the player has left or was kicked, by `/kick` or a plugin, it has none beyond `any`; a kicked player's queued commands and later packets MUST NOT count. Only what the console scheduled SHALL run with the console's rights.

#### Scenario: Operator leaves before its function is due
- **WHEN** an operator schedules a function of operator commands and leaves before it is due
- **THEN** none of them runs

#### Scenario: Kicked and still connected
- **WHEN** an operator is kicked and sends `RequestPermissions`, `SetDifficulty` or a command before its connection closes
- **THEN** nothing changes and nothing is answered

#### Scenario: Deop with a command queued
- **WHEN** an operator's command waits for the next tick and the console deops the operator
- **THEN** the command answers `commands.generic.error.permissions`

Evidence: crates/unastar/src/command/context.rs (`CommandSource::resumed`), crates/unastar/src/command/exec/function.rs (`run_due`), crates/unastar/src/server/game/commands.rs (`run_player_request`), crates/unastar/src/command/exec/kick.rs (`kick_player`), crates/unastar/src/server/game/packets.rs (`route_packet`), crates/unastar/src/server/game/privilege_tests.rs (`a_scheduled_function_keeps_no_rights_its_operator_lost`, `a_queued_command_loses_the_rights_its_sender_lost`, `a_kicked_operator_runs_nothing_more`, `an_operator_a_plugin_kicks_runs_nothing_more`)

### Requirement: Chunk radius requests are clamped
A `RequestChunkRadius` after join SHALL be granted `min(requested, server.max_chunk_radius)`, with each term raised to at least 1, and answered with `ChunkRadiusUpdated` carrying the granted radius.

#### Scenario: Oversized request
- **WHEN** a client asks for radius 64 on a server whose `max_chunk_radius` is 12
- **THEN** the player's chunk radius becomes 12 and `ChunkRadiusUpdated` says 12

#### Scenario: Live view exceeds the client generation hint
- **WHEN** a stationary player requests 120 chunks with a generation hint of 28 and a server limit of 255
- **THEN** `ChunkRadiusUpdated` grants 120 and `NetworkChunkPublisherUpdate` announces 1920 blocks in the same tick

Evidence: crates/unastar/src/server/game/chunks.rs (`chunk_radius_requests_are_clamped`, `live_chunk_radius_exceeds_the_generation_hint`, `live_chunk_radius_respects_the_server_limit`)

### Requirement: Command lines cannot exhaust the stack
Parsing a command line and running it SHALL NOT recurse per subcommand or per nested command: the parser MUST check a line of any length, nested `run` lines included, with a stack of its own, and `/execute` MUST run its chain and the `/execute` lines it runs on a stack of its own. A chain whose contexts would run through more than 640 subcommands, counting those of the `/execute` lines it runs, MUST answer one failure and nothing else. See decision 0058.

#### Scenario: A chain past the limit
- **WHEN** the console runs `execute` followed by 641 nested `execute run` and `testforblock 0 -64 0 bedrock`
- **THEN** the only answer is the unastar failure for chains deeper than 640 subcommands, and the server keeps running

#### Scenario: A long line that does not parse
- **WHEN** the console runs `execute` with 2000 `positioned ~ ~ ~` subcommands ending in `bogus`
- **THEN** the answer is `commands.generic.syntax` at `bogus`, as BDS 1.26.51 answers

Evidence: crates/unastar/src/command/parser.rs (`check_tails`), crates/unastar/src/command/exec/execute.rs (`run`, `MAX_DEPTH`, tests `long_chains_answer_like_bds`, `the_limit_counts_every_subcommand`), crates/unastar/src/command/exec/testdata/bds-command-probe.json (`execute_depth`), [decision 0058](../../../docs/decisions/0058-refuse-execute-chains-deeper-than-bds-survives.md)

### Requirement: Survival client actions cannot break a block
In survival only the server's completed progress SHALL break a block, and never air or an unbreakable block. A survival player's `CreativeDestroyBlock` MUST NOT break a block. `StopDestroyBlock` and `AbortDestroyBlock` MUST NOT break a block. A breaking action whose face is outside 0 to 5 MUST be ignored.

#### Scenario: A creative destroy from survival
- **WHEN** a survival player sends `CreativeDestroyBlock` for a block within reach
- **THEN** the block is unchanged

#### Scenario: A released break
- **WHEN** a survival player sends `StopDestroyBlock` on the 6th input of a 15-input break
- **THEN** the block is unchanged on that input

#### Scenario: An aborted break
- **WHEN** a survival player aborts a break after five inputs and keeps sending inputs
- **THEN** the block is unchanged

#### Scenario: No valid face
- **WHEN** a survival player sends `StartDestroyBlock` with face -602
- **THEN** no break starts and no event is sent for it

Evidence: crates/unastar/src/server/game/blocks.rs (`process_auth_input_block_actions`, `break_block`, tests `survival_creative_destroy_is_refused`, `breaking_actions_without_a_valid_face_are_ignored`), crates/unastar/src/server/game/blocks/breaking_tests.rs (`survival_breaking_answers_every_input_like_bds`: the abort and release scenarios)

### Requirement: Inputs that arrive together are applied together
In the `bds` breaking mode, a player's `PlayerAuthInput`s that arrive in the same tick SHALL each advance the break, in arrival order, within that tick; the server does not hold a client to server time. A player's block actions after an input that completed a break MUST wait for the next tick, when that break has been committed. At most 64 actions MAY wait per player; more MUST be dropped.

#### Scenario: A burst of inputs
- **WHEN** a survival player breaking dirt by hand on a `bds` server sends its 2nd to 16th inputs at once
- **THEN** the block breaks on the 15th input without waiting for further ticks, and the 16th input finds air

Evidence: crates/unastar/src/server/game/blocks.rs (`apply_block_actions`, `MAX_WAITING_BLOCK_ACTIONS`), crates/unastar/src/server/game/blocks/breaking_tests.rs (`survival_breaking_answers_every_input_like_bds`: the burst scenario), [docs/quirks/bds.md](../../../docs/quirks/bds.md) (Blocks / mining: inputs are not held to server time)

### Requirement: Terrain stays within the transport's queue
Chunk streaming SHALL keep the bytes the transport reports queued towards a player, plus sub-chunk answers queued within the last 45 ms, within 512 KiB, half of the RakNet session's 1 MiB reliable-queue limit. A sub-chunk request MUST be answered column by column while its answers fit (one answer always goes out when nothing is queued); the rest MUST wait for a later tick in request order. No new column MUST be sent while the budget is full.

#### Scenario: Respawn into a stored view
- **WHEN** a player respawns or teleports 3000 blocks into a stored radius-12 view
- **THEN** the view loads and the session's queue never passes its 1 MiB limit, so the player is not disconnected with `QueueTooLong`

#### Scenario: Answers wait for the transport
- **WHEN** the transport reports half the budget queued and an answer of more than the other half is due
- **THEN** that answer waits; once the transport reports the queue drained, it goes out

Evidence: crates/unastar/src/world/ecs/streaming.rs (`SendWindow::may_answer`, `SendWindow::may_send`, tests `answers_wait_while_the_transport_holds_the_byte_budget`, `no_new_columns_while_the_transport_is_full`), crates/unastar/tests/stream_respawn.rs (`respawn_and_teleport_into_a_stored_view_stay_under_the_session_queue_limit`), [docs/quirks/bds.md](../../../docs/quirks/bds.md) (World / chunk streaming)

### Requirement: Sub-chunk requests are bounded per player
A sub-chunk in the player's view SHALL wait at most once however often it is named, and sub-chunks outside the view or the world MUST NOT wait. A tick MUST answer at most 16,384 waiting or new sub-chunks per player, and at most 16,384 repeats and refusals, dropping the rest of those.

#### Scenario: A flood of sub-chunk requests
- **WHEN** one request names a sub-chunk 131,072 times, in the player's view or outside it
- **THEN** the tick answers at most 16,384 of the copies, none of them waits, and the player's next request is still answered

Evidence: crates/unastar/src/server/game/chunks.rs (`take_wanted`, `handle_subchunk_request`, tests `one_request_cannot_ask_for_more_than_a_tick_answers`, `a_flooding_client_is_answered_and_its_queue_stays_within_its_view`)

### Requirement: A full outbound queue leaves no missing sub-chunk
A sub-chunk in the player's view whose answer the outbound queue has no room for SHALL wait for a later tick. A column MUST NOT count as acknowledged while anything asked of it waits, in whichever request. The player MUST NOT become a viewer of a column nothing was sent of.

#### Scenario: Sub-chunks asked for while the outbound queue is full
- **WHEN** a player asks for the sub-chunks of its view while its outbound queue has no room, or room for one packet
- **THEN** each is answered once, as room comes, and a column is acknowledged when all of it was answered

#### Scenario: Two requests for one column
- **WHEN** two requests name different heights of a column in one tick and there is room for the answer to the first only
- **THEN** the column is acknowledged once the second is answered as well

Evidence: crates/unastar/src/server/game/chunks.rs (`apply_chunk_requests`, `send_answer`, tests `answers_a_full_queue_refused_are_given_later`, `a_column_is_not_acknowledged_while_a_part_of_it_waits`, `a_column_nothing_was_sent_of_has_no_viewer`)

### Requirement: Chunk sends are clocked by acknowledgements
Chunk streaming SHALL apply no per-tick count. Each player MUST have a send window of `LevelChunk`s not yet acknowledged by an answered `SubChunkRequest`: it starts at 128, grows by one per acknowledgement within 400 ms up to 256, halves (at most once per 400 ms, never below 8) when acknowledgements come later, and stops counting a column after 3 s. A single `SubChunk` packet MUST carry about 128 KiB of answers at most.

#### Scenario: Window growth and back-off
- **WHEN** acknowledgements arrive within 400 ms, and later they arrive after it
- **THEN** the window grows by one per acknowledgement up to 256, then halves once per 400 ms down to 8

#### Scenario: Large answers
- **WHEN** one request names many dense columns
- **THEN** the answer is split between columns into several `SubChunk` packets

Evidence: crates/unastar/src/world/ecs/streaming.rs (`SendWindow`, tests `prompt_acks_grow_the_window_by_one_each_up_to_the_max`, `late_acks_halve_the_window_once_per_interval_and_never_below_min`, `unacknowledged_columns_stop_counting_after_the_timeout`), crates/unastar/src/server/game/chunks.rs (`SUBCHUNK_ANSWER_BYTES`, test `large_answers_split_between_columns`), crates/unastar/src/server/game/mod.rs (test `the_view_streams_within_the_acknowledged_send_window`)

### Requirement: Item cooldowns are kept by the server
The server SHALL keep each player's item cooldowns by category, from the held item's `minecraft:cooldown` component, on its own tick count, and never trust the client's reported cooldown state. While an attack cooldown runs, a hit or jab with an item of that category MUST change nothing. Starting one MUST send `PlayerStartItemCooldown` with the category and its ticks. Other items MUST NOT be held back.

#### Scenario: A hit inside the cooldown
- **WHEN** a survival player hits a pig with an iron spear and hits another pig with it 18 inputs later
- **THEN** the second pig is unhurt, and a hit 19 inputs after the first lands

#### Scenario: Another item during the cooldown
- **WHEN** a player hits with a diamond spear and then hits with an iron sword 2 inputs later
- **THEN** the sword's hit lands

#### Scenario: Several hits in one input
- **WHEN** a player sends three spear hits on three pigs in one input
- **THEN** only the first pig is hurt and one cooldown starts

Evidence: crates/unastar/src/item/cooldown.rs (`cooldown`, `cooling`, `start`, test `spear_cooldowns_come_from_the_item_documents`), crates/unastar/src/entity/mob/combat/hit.rs (`player_attack`), crates/unastar/src/server/game/item_use/mod.rs (`attack_air`), crates/unastar/src/entity/mob/combat/hit/spear_tests.rs (`spear_hits_jabs_and_swings_answer_like_bds`, replaying `testdata/bds-spears.jsonl`), [docs/quirks/bds.md](../../../docs/quirks/bds.md) (Items / spears)

### Requirement: Guarded breaking is the default
Survival breaking SHALL follow `[gameplay] block_breaking`: `"guarded"` unless configured otherwise, or `"bds"`. In the guarded mode, since a break's progress last began from zero at most one input of progress SHALL count per server tick, counted from the tick of its first input; a new progress MUST NOT count an input in a tick where the previous one counted one. Every input is still answered as in the `bds` mode.

#### Scenario: A flood of inputs
- **WHEN** a survival player breaking dirt by hand on a guarded server sends 21 inputs in one tick and then 3 inputs in each later tick
- **THEN** the dirt breaks in the 15th tick, not on the 15th input

#### Scenario: A lagging client
- **WHEN** a breaking player's inputs for ten ticks arrive together
- **THEN** they count up to the ticks elapsed since the progress began, and no further

Evidence: crates/unastar/src/server/config.rs (`BlockBreaking`), crates/unastar/src/config/mod.rs (`GameplayConfig`), crates/unastar/src/entity/components/player.rs (`BreakInputBudget`, `BreakingState::retarget`), crates/unastar/src/server/game/blocks.rs (`guard_input`, tests `guarded_breaking_counts_one_input_per_tick`, `guarded_breaking_lets_a_lagging_client_catch_up`, `guarded_breaking_begins_again_on_a_block_placed_over_air`, `guarded_breaking_begins_again_on_another_block`), [docs/decisions/0056-guarded-block-breaking.md](../../../docs/decisions/0056-guarded-block-breaking.md)

### Requirement: Guarded breaking begins again on another block
In the guarded mode the progress of a break MUST begin again when the block at its position is no longer the one being broken: another block, or one put there after the progress began over the air.

#### Scenario: A block put on a break's air
- **WHEN** dirt is broken by hand on a guarded server, the player keeps breaking the air for 30 inputs, and dirt is put back
- **THEN** the new dirt's progress begins from zero, where a `bds` server breaks it on the next input

Evidence: crates/unastar/src/server/config.rs (`BlockBreaking`), crates/unastar/src/config/mod.rs (`GameplayConfig`), crates/unastar/src/entity/components/player.rs (`BreakInputBudget`, `BreakingState::retarget`), crates/unastar/src/server/game/blocks.rs (`guard_input`, tests `guarded_breaking_counts_one_input_per_tick`, `guarded_breaking_lets_a_lagging_client_catch_up`, `guarded_breaking_begins_again_on_a_block_placed_over_air`, `guarded_breaking_begins_again_on_another_block`), [docs/decisions/0056-guarded-block-breaking.md](../../../docs/decisions/0056-guarded-block-breaking.md)

### Requirement: Attacks on players are checked against server state
An attack aimed at another player SHALL be applied only when the attacker is alive and not a spectator, the victim is a live player that can take damage, the `pvp` game rule is on, the transaction names the held hotbar slot and its item, its claimed position is within 6 blocks of the attacker's tracked position, and the two tracked positions are within 6.7 blocks (12 in creative). A refused attack MUST change nothing and send nothing.

#### Scenario: Out of reach
- **WHEN** a survival player attacks a player whose position is 6.8 blocks from its own
- **THEN** the victim's health and velocity are unchanged and no packet is sent

#### Scenario: Claimed position off by more than 6 blocks
- **WHEN** the transaction's claimed position is 6.1 blocks from the attacker's tracked position
- **THEN** the attack is refused

#### Scenario: Spectator attacker
- **WHEN** a spectator sends an attack on a survival player within reach
- **THEN** the attack is refused

Evidence: crates/unastar/src/entity/player_life/pvp.rs (`check`, `Refusal`), crates/unastar/src/entity/player_life/tests/pvp.rs (`reach_and_the_claimed_position_limit_hits_like_bds`, `game_modes_and_the_pvp_rule_decide_who_can_be_hit`, `a_spectator_cannot_hit`)

### Requirement: A reported velocity is finite and bounded
The velocity a `PlayerAuthInput` reports (`pos_delta`) MUST be finite, or the input is dropped whole, and is clamped on each axis to the per-input movement limit. The velocity a knockback keeps and the velocity it gives MUST be clamped on each axis to 3.92 blocks a tick (a living body's terminal fall speed), after every push of the tick.

#### Scenario: Non-finite reported velocity
- **WHEN** a `PlayerAuthInput` reports a NaN or infinite `pos_delta`
- **THEN** the input is dropped whole, like one with a non-finite position

#### Scenario: A crafted velocity before a knockback
- **WHEN** a player whose last input reported a velocity of 64 blocks a tick on each axis is pushed eight times in one tick
- **THEN** its velocity is at most 3.92 blocks a tick on every axis

Evidence: crates/unastar/src/server/game/packets.rs (`has_no_number`, test `player_life/tests/no_number.rs::an_input_with_a_number_that_is_none_advances_nothing`), crates/unastar/src/entity/player_life/hurt.rs (`bounded_knockback`, test `a_crafted_velocity_cannot_launch_a_knocked_back_player`)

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

#### Scenario: Skins that wait to be checked
- **WHEN** players change their skin and leave, again and again, while another skin is being checked
- **THEN** at most one skin waits for each player online, none for a player that is gone, and the checking thread has one at a time

#### Scenario: Large honest packets
- **WHEN** a client sends a skin change with a 512x512 image and 300 KiB of other skin data, or one request for every sub-chunk at render distance 32
- **THEN** the packet fits in a batch and in the session's budget

#### Scenario: A packet that never fits
- **WHEN** a client sends a packet whose charge is over 96 MiB and 2 KiB
- **THEN** it is not decoded, and the client receives a `Disconnect` with reason `Badpacket` and message "Packet too large."

Evidence: crates/unastar/src/network/inbound.rs (`packet_cost`, `SessionBudget`, `InboundGate`, `InboundQueues::release_routed`, `connection_options`, `raknet_config`), crates/unastar/src/network/inbound/tests.rs (`floods_stay_within_the_budget_and_other_sessions_are_routed_each_tick`, `a_session_that_ends_gives_back_its_room`, `honest_large_packets_fit`), crates/unastar/src/network/tests.rs (`a_stalled_tick_stops_reads_and_keeps_the_connection`, `packets_that_can_never_fit_are_refused_with_a_reason`), crates/unastar/src/server/runtime.rs (`a_leaving_session_keeps_its_place_until_it_is_despawned`), crates/unastar/src/entity/player_life/tests/appearance.rs (`players_who_left_leave_no_skins_waiting`), crates/unastar/tests/inbound_packet_cost.rs (`the_charge_covers_the_memory_of_every_kind_of_packet`), [decision 0078](../../../docs/decisions/0078-bound-inbound-memory-by-decoded-size.md)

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

Evidence: crates/unastar/src/server/game/client_packets.rs (`relay_emote`, `relay_emote_list`), crates/unastar/src/server/broadcast.rs (`relay_player_swing`, `forged_or_non_swing_animations_are_ignored`), crates/unastar/src/server/game/client_packets/tests.rs (`hostile_emotes_are_bounded`, `emotes_reach_the_other_players_with_the_server_flag_like_bds`, `emote_lists_reach_the_other_players_unchanged_like_bds`)

### Requirement: A player with a speed of its own is taken at its word
`/speed` is ours, no command of BDS. It SHALL take a multiplier from 0.001 to 1000, run for operators while cheats are allowed and last until the player leaves. The server SHALL take the inputs of a player whose speed is not the normal one like a flying player's, up to 64 blocks times that speed (at least 64), and MUST NOT correct them. For 20 inputs after a change the faster speed counts. While such a player flies, each played input MUST be answered with the velocity its keys and yaw ask for.

#### Scenario: A fast flight
- **WHEN** a creative player at `/speed 200` flies forward 108.9 blocks an input
- **THEN** the copy goes the same way, no correction is sent, and every input is answered with a velocity of 108.9 blocks a tick

#### Scenario: A fast walk
- **WHEN** a survival player at `/speed 10` walks 2.158 blocks an input
- **THEN** the copy goes the same way and no correction is sent
- **AND** after `/speed reset` the same inputs are corrected

#### Scenario: Inputs on their way during a reset
- **WHEN** a player at `/speed 1000` resets its speed and its next five inputs still go 544.5 blocks each
- **THEN** the copy follows them, and 20 inputs later one that goes 100 blocks is refused

#### Scenario: Somebody who may not
- **WHEN** a member runs `/speed 10`, or an operator while cheats are off, or the console
- **THEN** the command fails and nobody's speed changes

Evidence: crates/unastar/src/command/exec/speed.rs (`run`, `PlayerSpeed`, tests `who_may_not_cheat_gets_no_speed`, `what_is_no_speed_changes_nothing`, `every_speed_taken_fits_its_numbers`, `a_slower_speed_waits_for_the_client`), crates/unastar/src/server/game/movement.rs (`apply_movement`, `situation_of`), crates/unastar-rules/src/movement/server.rs (`Situation::flight`), crates/unastar-rules/src/movement/server/tests.rs (`a_flight_just_past_its_reach_is_refused`, `a_trusted_walk_has_the_soul_speed_of_its_ground`), crates/unastar/src/entity/player_life/tests/speed.rs (`a_fast_flight_is_followed`, `a_fast_walk_is_followed`, `a_reset_strands_nobody`), [decision 0163](../../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md)

### Requirement: A speed gives nothing but speed
A player with a speed of its own SHALL be judged like anybody after a respawn until its client is at the server's copy (20 inputs at most), and for an input past 30,000,000 blocks from the origin on any axis. The speed MUST NOT give a flight to a game mode without one, and its walk SHALL be told again in every dimension the player enters.

#### Scenario: Inputs on their way during a respawn
- **WHEN** a survival player at `/speed 10` respawns and its next five inputs still come from where it died
- **THEN** the copy stays at the spawn point and the client is corrected to it
- **AND** once the client is there, inputs of 2.158 blocks are followed again

#### Scenario: A flight that its game mode ends
- **WHEN** a player that flies in creative at `/speed 4` is put into survival and resets its speed
- **THEN** its abilities say that it does not fly

#### Scenario: Another dimension
- **WHEN** a player at `/speed 10` enters another dimension
- **THEN** its movement attribute is sent once behind the change, with the speed's modifier

#### Scenario: The edge of the world
- **WHEN** a player at `/speed 1000` flies 544 blocks an input past 30,000,000 blocks from the origin
- **THEN** the input is refused and the copy stays, and one back inside is followed

Evidence: crates/unastar-rules/src/movement/server.rs (`Motion::returning`), crates/unastar/src/command/exec/speed.rs (`PlayerSpeed::reach_to`, test `a_reset_gives_back_no_flight_the_mode_took`), crates/unastar/src/entity/player_life/tests/speed.rs (`a_fast_flight_stays_in_the_world`, `a_respawn_is_not_undone`), crates/unastar/src/dimension/travel/tests.rs (`a_speed_is_told_again_in_every_dimension`), [decision 0163](../../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md)
