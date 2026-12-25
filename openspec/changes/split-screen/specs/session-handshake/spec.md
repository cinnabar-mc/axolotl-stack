## ADDED Requirements

### Requirement: A second player logs in inside a session
A session in play SHALL accept `SubClientLogin` for sub-client ids 1 to 3. The identity in it MUST pass every check of the first login, the lease of its account included. A refusal MUST end that sub-client only and leave the other players of the connection as they were.

#### Scenario: A forged identity
- **WHEN** a session in play sends a `SubClientLogin` whose identity is not signed as a first login's has to be
- **THEN** no player joins and the first player goes on playing

#### Scenario: A fifth player
- **WHEN** a connection with four players sends a login under an id that is in use
- **THEN** the login is refused, and the player who has the id plays on

#### Scenario: The first player is kicked
- **WHEN** the first player of a connection is kicked
- **THEN** the connection ends, and each of its players is saved once

#### Scenario: A sub-client is kicked
- **WHEN** a sub-client is kicked
- **THEN** it is out of the world in that tick, and the others play on

#### Scenario: Each leaves first
- **WHEN** any player of a connection leaves, the first one included
- **THEN** that player alone leaves and is saved once, and the connection lives on while it has a player

### Requirement: Only a proven key makes a second login proven
In online mode a second login SHALL count as proven when it passes every check of a first login (signature, issuer, audience, time), its token names the public key that this connection has proven, and that same key signed its client data. Any other second login, and every one in offline mode, MUST count as unproven.

#### Scenario: The key of the first player
- **WHEN** a second login's issuer-signed token names the key the connection has proven
- **THEN** it joins with the rights of its account, whatever `split_screen` says

#### Scenario: The right key and a bad token
- **WHEN** a second token names the proven key but is expired, for another audience, not signed by the issuer, or its client data are signed by another key
- **THEN** the login is refused and the first player plays on

#### Scenario: The same key in offline mode
- **WHEN** a second login in offline mode names the key of the first
- **THEN** it counts as unproven

#### Scenario: Somebody else's login, sent again
- **WHEN** a client sends a login recorded from another player as its second one
- **THEN** it counts as unproven

### Requirement: The proven key is that of a completed handshake
The key a second login is compared with MUST be the one of the completed handshake, or the one the transport proved. It MUST NOT be read from the first login's token.

#### Scenario: A key that was only named
- **WHEN** the first login's token names a key, no handshake or transport proved it, and a second token names the same
- **THEN** the second login counts as unproven

### Requirement: A proven second login is a login like the first
A proven second login MUST be treated as a first login of its account is, rights and lease included, whatever `split_screen` says.

#### Scenario: An operator plays second
- **WHEN** a proven second login is of an operator's account that is not online
- **THEN** the player joins with operator rights

#### Scenario: Its account plays already
- **WHEN** a proven second login names the account of a player with a proven login that is online
- **THEN** the lease decides as between two first logins

### Requirement: Unproven players are off by default in online mode
In online mode the server MUST refuse an unproven second login unless `split_screen` is on. The refusal MUST end that sub-client only. In offline mode `split_screen` MAY be on by default.

#### Scenario: Off
- **WHEN** an unproven second login arrives in online mode with the default settings
- **THEN** the sub-client is told that it is refused, and the first player plays on

### Requirement: An unproven player has no rights and displaces nobody
An unproven player MUST NOT have or be given operator rights, the right to the console or to command blocks. Its login MUST be refused while its account has a level above the default for newcomers. It MUST NOT end or replace a session with a proven login, and a proven login of its account MUST end its session, after which its record is saved before it is read again.

#### Scenario: An operator's login, sent again
- **WHEN** `split_screen` is on and an operator's recorded login arrives as a second one
- **THEN** it is refused, whether that operator is online or not

#### Scenario: The account plays already
- **WHEN** `split_screen` is on and an unproven login names the account of a player that is online
- **THEN** it is refused and that player notices nothing

#### Scenario: The owner comes
- **WHEN** a proven login names the account of an unproven player that is online
- **THEN** the unproven one's session ends, its record is saved, and the proven one joins with that record, no item lost or doubled

#### Scenario: Made an operator meanwhile
- **WHEN** an operator gives an unproven player a level above the default
- **THEN** the command fails and says why, and the player's rights stay as they were

### Requirement: Packets belong to the player their header names
A packet MUST be applied to the player whose sub-client id its header has, and one from an id without a player MUST change nothing. A command from such an id MUST end the connection. What is sent to a player MUST name its sub-client id.

#### Scenario: An id without a player
- **WHEN** a client with one player sends a packet with the sub-client id 2
- **THEN** the packet changes nothing

#### Scenario: A command without a player
- **WHEN** a command request comes from an id without a player
- **THEN** the connection ends, as on BDS

### Requirement: The players of a connection share one budget
The packets routed a tick and the packets queued MUST be limited for all players of a connection together, by the limits of a connection with one player.

#### Scenario: Three more logins
- **WHEN** four players of one connection each send as many packets as one player may
- **THEN** no more are routed in a tick than for one player
