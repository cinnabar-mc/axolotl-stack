## ADDED Requirements

### Requirement: A second player logs in inside a session
A session in play SHALL accept `SubClientLogin` for sub-client ids 1 to 3. The identity in it MUST pass every check of the first login, the lease of its account included. A refusal MUST end that sub-client only and leave the other players of the connection as they were.

#### Scenario: A forged identity
- **WHEN** a session in play sends a `SubClientLogin` whose identity is not signed as a first login's has to be
- **THEN** no player joins and the first player goes on playing

#### Scenario: The account that is there already
- **WHEN** a `SubClientLogin` names the account of a player that is online
- **THEN** it is treated as a second login of that account is on a connection of its own

### Requirement: Packets belong to the player their header names
A packet MUST be applied to the player of its sender sub-client id, and one from an id without a player MUST be dropped. What is sent to a player MUST name its sub-client id as the target.

#### Scenario: A sender without a player
- **WHEN** a client with one player sends a packet with the sender id 2
- **THEN** the packet is dropped and changes nothing

### Requirement: The players of a connection share one budget
The packets routed a tick and the packets queued MUST be limited for all players of a connection together, by the limits of a connection with one player.

#### Scenario: Three more logins
- **WHEN** four players of one connection each send as many packets as one player may
- **THEN** no more are routed in a tick than for one player
