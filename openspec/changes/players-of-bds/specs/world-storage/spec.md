# world-storage

## ADDED Requirements

### Requirement: Player records of BDS are taken over once
A player who joins without a record of this server SHALL get what the record BDS kept of the player in the world says, at most
once for each record, and the record SHALL be kept byte for byte.

#### Scenario: First join after a world came from BDS
- **WHEN** a player joins who has a record of BDS and none of this server
- **THEN** the player has what BDS saved, and BDS's record no longer stands where BDS looks for it

#### Scenario: The server stops during the takeover
- **WHEN** the server stops after the player's own record was saved and before BDS's was set aside
- **THEN** the next join uses the saved record, takes nothing over again and sets BDS's aside

#### Scenario: A record that cannot be read
- **WHEN** BDS's record is damaged or has an item this server does not know
- **THEN** the player joins without it, the log names the reason and the item, and the record is not changed

#### Scenario: The reason is gone
- **WHEN** the record can be read later and the player has nothing in any slot here
- **THEN** it is taken over at that join; a player who has something keeps it, and the record stays

### Requirement: Of many who claim one record one gets it
At most one account MUST ever be given what a record of BDS says, however many claim it at once and at whatever step the server stops.

#### Scenario: Many logins with one self-signed id
- **WHEN** `online_mode` is off and several clients join at once, each with an account of its own and all with the self-signed id of one player
- **THEN** one of them gets the record's items, and the others start anew

#### Scenario: Another account after a stop
- **WHEN** the server stopped during a takeover and another account claims the record
- **THEN** it gets nothing, and the first account gets the rest of what was begun at its next join

#### Scenario: The world comes back from a copy
- **WHEN** a player who was given the record joins and the record stands in its place again
- **THEN** the player gets nothing from it, and it is set aside

### Requirement: A record is taken over by its owner only
With `online_mode` the server MUST take a record over only for the account that the login proved and that the record names. It MUST NOT
go by a display name or by an id the client chooses.

#### Scenario: Somebody sends the self-signed id of another player
- **WHEN** `online_mode` is on and a client's self-signed id is that of another player's record
- **THEN** nothing is taken over

#### Scenario: The record of an operator
- **WHEN** a record with operator permissions is taken over
- **THEN** the player has the rights this server's own `permissions.json` gives, and no others
