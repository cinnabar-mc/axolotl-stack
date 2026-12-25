## MODIFIED Requirements

### Requirement: Listener address and player limit
The first listener SHALL bind `server.bind_address`, which MUST default to the loopback address `127.0.0.1:19132` so a default run opens no public port, and the server MUST NOT start when it cannot. `server.motd` and `server.max_players` MUST be advertised in the server status; `max_players` (at least 1) also MUST size the connection gate, which with the per-session inbound queues in `server-authority` caps queued inbound packets at `max_players × 512`.

#### Scenario: Default bind
- **WHEN** the server starts with the default configuration
- **THEN** it listens on `127.0.0.1:19132` and `[::1]:19133`, and advertises `Unastar Server` with a limit of 20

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
With `transport = "nethernet"` the server SHALL take NetherNet players through HTTP signaling at the TCP port of `server.bind_address` and MUST NOT open RakNet. `0.0.0.0` MUST take IPv6 peers too unless `bind_address_v6` is empty. With `lan_visibility`, except on a loopback address, it SHALL answer discovery at UDP port 7551, to neighbours alone. Unless on loopback, the log MUST warn that it is not for the open internet.

#### Scenario: Status
- **WHEN** a client asks `GET /v1/join`
- **THEN** it gets the name, the players and the limit that a RakNet pong would have

Evidence: crates/unastar/src/server/listeners.rs (`bind_nethernet`, test `nethernet_shows_the_server_at_its_http_port`)

### Requirement: Listeners share what decides who comes in
All listeners SHALL share the player limit, the connection gate, the player list, the numbering of sessions and the login. In online mode a login whose key was not proven, by encryption or by the transport, MUST be refused with `Notauthenticated` whatever it came over.

#### Scenario: Full at every door
- **WHEN** `max_players` is 1 and a player came in over IPv4
- **THEN** a login over IPv6 is refused

#### Scenario: One session an account
- **WHEN** an account plays and signs in again at another listener
- **THEN** the second login is refused with `Loggedinotherlocation`

#### Scenario: The first listener ends
- **WHEN** the first listener shuts down while the server runs
- **THEN** the server saves and ends with an error, while the end of another listener is only logged

#### Scenario: Unproven login
- **WHEN** a listener passes on a login nobody proved while `online_mode` is on
- **THEN** the client is refused with `Notauthenticated` and gets no session

Evidence: crates/unastar/src/server/runtime.rs (`AcceptLoopState`), crates/unastar/src/server/connect.rs (`accept_join_sequence`), crates/unastar/src/server/listeners/joins.rs
