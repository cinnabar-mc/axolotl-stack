## ADDED Requirements

### Requirement: A player with a speed of its own is taken at its word
`/speed` is ours, no command of BDS. It SHALL run for operators while cheats are allowed and change the player that runs it until it leaves. The server SHALL take the inputs of a player whose speed is not the normal one like a flying player's, up to 64 blocks times that speed (at least 64), and MUST NOT correct them. For 20 inputs after a change the faster speed counts. While such a player flies, each played input MUST be answered with the velocity its keys and yaw ask for.

#### Scenario: A fast flight
- **WHEN** a creative player at `/speed 200` flies forward 108.9 blocks an input
- **THEN** the copy goes the same way, no correction is sent, and every input is answered with a velocity of 108.9 blocks a tick

#### Scenario: A fast walk
- **WHEN** a survival player at `/speed 10` walks 2.158 blocks an input
- **THEN** the copy goes the same way and no correction is sent
- **AND** after `/speed reset` the same inputs are corrected

#### Scenario: Inputs on their way during a reset
- **WHEN** a player at `/speed 5000` resets its speed and its next five inputs still go 2,722.5 blocks each
- **THEN** the copy follows them, and 20 inputs later one that goes 100 blocks is refused

#### Scenario: Somebody who may not
- **WHEN** a member runs `/speed 10`, or an operator while cheats are off, or the console
- **THEN** the command fails and nobody's speed changes

Evidence: crates/unastar/src/command/exec/speed.rs (`run`, `PlayerSpeed`, tests `who_may_not_cheat_gets_no_speed`, `what_is_no_speed_changes_nothing`, `a_slower_speed_waits_for_the_client`), crates/unastar/src/server/game/movement.rs (`apply_movement`, `situation_of`), crates/unastar-rules/src/movement/server.rs (`Situation::flight`), crates/unastar/src/entity/player_life/tests/speed.rs (`a_fast_flight_is_followed`, `a_fast_walk_is_followed`, `a_reset_strands_nobody`), [decision 0163](../../../../../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md)
