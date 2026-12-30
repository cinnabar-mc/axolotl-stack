## ADDED Requirements

### Requirement: Authenticated ICE path changes
The transport SHALL admit DTLS only on local and remote address pairs with a successful ICE check. After nomination, only authenticated DTLS application data with a strictly newer epoch and sequence tuple MAY move the send path. Consent checks SHALL follow the active pair. The session MUST stop sending 30 seconds after the last matching authenticated STUN success on that pair and preserve messages for readers to drain.

#### Scenario: A peer moves from IPv4 to IPv6
- **WHEN** fresh application data arrives over checked IPv6 and delayed IPv4 data follows
- **THEN** replies stay on IPv6 and the old shared route retains its subscribers
- **AND** another connection's choice of that route remains intact

#### Scenario: An idle pair receives the newest record
- **WHEN** fresh authenticated data arrives on another checked pair
- **THEN** the transport probes it immediately, at most once per pair per four seconds
- **AND** the existing deadline holds until a matching authenticated STUN success arrives
- **AND** an idle pair with lapsed consent waits for that success before carrying outbound data
- **AND** a newer record on another pair supersedes the pending move

#### Scenario: Unchecked or unauthenticated traffic
- **WHEN** a described pair has no successful check, a nomination has the wrong password, or DTLS rejects a record
- **THEN** that traffic neither redirects replies nor extends the session deadline

#### Scenario: A response crosses local sockets
- **WHEN** a binding success returns to a different local socket than the one that sent the request
- **THEN** neither socket earns validation and the original request can still receive its answer

#### Scenario: Only the new path is active
- **WHEN** only authenticated keepalive replies arrive on the new pair for 60 seconds
- **THEN** the session survives those 60 seconds
- **AND** activity on the old pair alone cannot extend the new pair's deadline

#### Scenario: Only incoming traffic works
- **WHEN** the peer sends valid DTLS data and STUN requests but no replies to local checks
- **THEN** outbound consent still expires and late candidates leave received messages available

#### Scenario: A final DTLS flight repeats
- **WHEN** a peer retransmits one datagram containing several handshake records
- **THEN** it costs at most one retransmission of the reply
- **AND** a close alert ends processing before any trailing application records

Evidence: crates/tokio-nethernet/src/transport/ice.rs (`fresh_application_data_moves_replies_to_checked_ipv6`, `migration_rechecks_idle_pairs_before_sending_on_them`, `migration_probes_immediately_before_consent_expires`, `migration_orders_records_even_while_awaiting_consent`, `rejected_and_replayed_records_cannot_steer_a_checked_pair`, `migrated_idle_path_stays_alive_on_authenticated_keepalive_replies`, `inbound_data_and_checks_cannot_renew_outbound_consent`, `expired_path_discards_sends_but_preserves_received_messages`, `compacted_client_flights_survive_three_lost_server_replies`), crates/tokio-nethernet/src/transport/shared.rs (`changing_routes_preserves_interest_and_a_replacement_owner`)

### Requirement: Nonblocking transport observations
A connection monitor SHALL report the last published queue size and round trip without waiting for a session operation.

#### Scenario: Busy and closed sessions
- **WHEN** the session lock is held during a send
- **THEN** both readings complete and after closure they return zero and no round trip

#### Scenario: The driver timer panics
- **WHEN** the driver's deadline poll panics with a chosen shared address
- **THEN** the connection releases that route, clears both readings and wakes signaling cleanup

Evidence: crates/tokio-nethernet/src/transport/mod.rs (`monitor_reads_while_session_is_locked`), crates/tokio-nethernet/src/transport/shared.rs (`driver_timer_panic_retires_the_route_and_notifies_waiters`)
