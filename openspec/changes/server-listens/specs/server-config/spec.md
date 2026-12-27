## MODIFIED Requirements

### Requirement: Listener address and player limit
The first listener SHALL bind `server.bind_address`, which MUST default to the loopback address `127.0.0.1:19132` so a default run opens no public port, and the server MUST NOT start when it cannot. `server.motd` and `server.max_players` MUST be advertised in the server status; `max_players` (at least 1) also MUST size the connection gate for proven logins, which with the per-session inbound queues in `server-authority` caps queued inbound packets at `max_players × 512`.

#### Scenario: Default bind
- **WHEN** the server starts with the default configuration
- **THEN** it listens at TCP `127.0.0.1:19132`, its UDP port takes datagrams of this machine alone, and it advertises `Unastar Server` with a limit of 20

Evidence: crates/unastar/src/config/mod.rs (`ServerConfigFile::default`), crates/unastar/src/server/listeners.rs (`bind`), crates/unastar/src/server/runtime.rs (`run`), crates/jolyne/tests/raknet_listener.rs (`listener_advertises_status_and_enforces_max_players`)

## ADDED Requirements

### Requirement: Further RakNet listeners
With `transport = "raknet"` the server SHALL also listen on `server.bind_address_v6` unless it is empty, and with `server.lan_visibility` on port 19132 (IPv4) or 19133 (IPv6) of each address whose own port is another. It MUST NOT open the latter for a loopback address. One that cannot be opened MUST be a warning, not an error.

#### Scenario: Other ports
- **WHEN** the addresses are `0.0.0.0:19140` and `[::]:19141` and `lan_visibility` is on
- **THEN** the server also listens on `0.0.0.0:19132` and `[::]:19133`, and every pong names the ports 19140 and 19141

#### Scenario: A port that is taken
- **WHEN** another program has the IPv6 port
- **THEN** the log says so and the server runs without it

Evidence: crates/unastar/src/server/listeners.rs (`further`, tests `the_default_ports_are_opened_beside_others_where_somebody_can_ask`, `only_the_first_door_has_to_open`)

### Requirement: NetherNet as the transport
With `transport = "nethernet"`, the default, the server SHALL take NetherNet players through HTTP signaling at the TCP port of `server.bind_address`, under its saved identity key, and MUST NOT open RakNet. `0.0.0.0` MUST take IPv6 peers too unless `bind_address_v6` is empty. With `lan_visibility`, except on a loopback address, it SHALL answer discovery at UDP port 7551, to neighbours alone.

#### Scenario: Status
- **WHEN** a client asks `GET /v1/join`
- **THEN** it gets the name, the players and the limit that a RakNet pong would have, or an empty body while `lan_visibility` is off

#### Scenario: The list of local games
- **WHEN** a client comes by discovery without a signed identity and `online_mode` is on
- **THEN** it is refused with `NotAuthenticated` and told to join by address, and with `online_mode` off it is let in

Evidence: crates/unastar/src/server/listeners.rs (`bind_nethernet`, test `nethernet_shows_the_server_at_its_http_port`), crates/unastar/src/server/listeners/joins.rs (`the_local_network_has_to_sign_in_as_well`)

### Requirement: Shared UDP ports
All NetherNet players SHALL share the UDP ports of `server.udp_ports`, by default the number of the HTTP port, on every address of the machine. The server MUST NOT start when it can open none, or, if it is for its own machine, only that of the loopback address, and MUST warn of each address that fails. `server.public_address` and the public side of `udp_ports` MUST be told to clients beside the machine's own addresses.

#### Scenario: A server for this machine
- **WHEN** `bind_address` is a loopback address
- **THEN** the UDP ports are open on the machine's own addresses, what comes from an address that is not the machine's is dropped before it is parsed, UDP port 7551 stays shut, and the log says so once

#### Scenario: A UDP port that is taken
- **WHEN** another program has the port of `udp_ports`
- **THEN** the server does not start

Evidence: crates/unastar/src/server/listeners.rs (`bind_nethernet`, `NetherNet::new`, tests `a_server_without_its_udp_port_does_not_start`, `who_a_nethernet_server_is_for`), crates/tokio-nethernet/src/transport/shared.rs

### Requirement: Newcomers take no player's place
A connection SHALL take one of the `max_players` places only once its login is proven, over every transport. Until then it MUST have one of the newcomers' places, `max_players` of them and at least 32. One IPv4 address or IPv6 /64 MUST NOT hold more than 8 and one IPv6 /48 not more than 24, except this machine's loopback address. A newcomer that finds none free MUST get the oldest place of the address that holds the most. An account MUST hold at most one player's place.

#### Scenario: Silent connections
- **WHEN** six connections say nothing on a server for one player
- **THEN** a player logs in, and the six are closed after 5 s

#### Scenario: All newcomers' places are taken
- **WHEN** 32 connections from several addresses wait and another address connects
- **THEN** it gets a place, and the oldest one of the address with the most is closed

#### Scenario: Offline mode
- **WHEN** `online_mode` is off
- **THEN** a complete, well formed login counts as proven, so whoever invents players can fill the server

Evidence: crates/tokio-nethernet/src/newcomers.rs, crates/unastar/src/server/connect.rs (`accept_join_sequence`), crates/unastar/src/server/listeners/joins.rs (`silent_connections_take_no_players_place`, `a_connection_has_the_address_its_offer_came_from`)

### Requirement: Addresses of server.properties
`server-ip` and `server-port` SHALL make one `bind_address`, each only where `unastar.toml` does not set it; an empty `server-ip` MUST mean every address, and without the key the address MUST stay the loopback one. `server-udp-ports` and `server-public-ip` MUST be read as BDS 1.26.71 describes them, and anything else in them MUST stop the start.

#### Scenario: A port alone
- **WHEN** `server.properties` has `server-port=19140` and no `server-ip`
- **THEN** the server is at `127.0.0.1:19140`, and with `server-ip=` at `0.0.0.0:19140`

Evidence: crates/unastar/src/config/properties/tests.rs (`the_address_and_the_port_come_together`, `udp_ports_and_the_public_address`)

### Requirement: Listeners share what decides who comes in
All listeners SHALL share the player limit, the connection gate, the player list, the numbering of sessions and the login. In online mode a login whose key was not proven, by RakNet's encryption or by NetherNet's identity, MUST be refused with `NotAuthenticated` whatever it came over.

#### Scenario: Full at every door
- **WHEN** `max_players` is 1 and a player came in over IPv4
- **THEN** a login over IPv6 is refused

#### Scenario: One session an account
- **WHEN** an account plays and signs in again at another listener
- **THEN** the second login is refused with `LoggedInOtherLocation`

#### Scenario: The first listener ends
- **WHEN** the first listener shuts down while the server runs
- **THEN** the server saves and ends with an error, while the end of another listener is only logged

#### Scenario: Unproven login
- **WHEN** a listener passes on a login nobody proved while `online_mode` is on
- **THEN** the client is refused with `NotAuthenticated` and gets no session

Evidence: crates/unastar/src/server/runtime.rs (`AcceptLoopState`), crates/unastar/src/server/connect.rs (`accept_join_sequence`), crates/unastar/src/server/listeners/joins.rs
