## ADDED Requirements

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

Evidence: crates/unastar/src/command/exec/speed.rs (`run`, `PlayerSpeed`, tests `who_may_not_cheat_gets_no_speed`, `what_is_no_speed_changes_nothing`, `every_speed_taken_fits_its_numbers`, `a_slower_speed_waits_for_the_client`), crates/unastar/src/server/game/movement.rs (`apply_movement`, `situation_of`), crates/unastar-rules/src/movement/server.rs (`Situation::flight`), crates/unastar-rules/src/movement/server/tests.rs (`a_flight_just_past_its_reach_is_refused`, `a_trusted_walk_has_the_soul_speed_of_its_ground`), crates/unastar/src/entity/player_life/tests/speed.rs (`a_fast_flight_is_followed`, `a_fast_walk_is_followed`, `a_reset_strands_nobody`), [decision 0163](../../../../../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md)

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

Evidence: crates/unastar-rules/src/movement/server.rs (`Motion::returning`), crates/unastar/src/command/exec/speed.rs (`PlayerSpeed::reach_to`, test `a_reset_gives_back_no_flight_the_mode_took`), crates/unastar/src/entity/player_life/tests/speed.rs (`a_fast_flight_stays_in_the_world`, `a_respawn_is_not_undone`), crates/unastar/src/dimension/travel/tests.rs (`a_speed_is_told_again_in_every_dimension`), [decision 0163](../../../../../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md)
