## ADDED Requirements

### Requirement: Authenticated ICE path changes
The transport SHALL admit DTLS only on local and remote address pairs with a successful ICE check. After nomination, only authenticated DTLS application data with a strictly newer epoch and sequence tuple MAY move the send path. A session MUST fail after 30 seconds of silence across all checked pairs.

#### Scenario: A peer moves from IPv4 to IPv6
- **WHEN** fresh application data arrives over checked IPv6 and delayed IPv4 data follows
- **THEN** replies stay on IPv6 and the old shared route retains its subscribers
- **AND** another connection's choice of that route remains intact

#### Scenario: Unchecked or unauthenticated traffic
- **WHEN** a described pair has no successful check, a nomination has the wrong password, or DTLS rejects a record
- **THEN** that traffic neither redirects replies nor extends the session deadline

#### Scenario: Only the new path is active
- **WHEN** a peer sends fresh data on a second checked pair for 60 seconds and then stops
- **THEN** the session survives those 60 seconds and expires after 30 more

Evidence: crates/tokio-nethernet/src/transport/ice.rs (`fresh_application_data_moves_replies_to_checked_ipv6`, `rejected_and_replayed_records_cannot_steer_a_checked_pair`, `silence_expires_only_after_thirty_seconds_on_all_checked_pairs`), crates/tokio-nethernet/src/transport/shared.rs (`changing_routes_preserves_interest_and_a_replacement_owner`)

### Requirement: Nonblocking transport observations
A connection monitor SHALL report the last published queue size and round trip without waiting for a session operation.

#### Scenario: Busy and closed sessions
- **WHEN** the session lock is held during a send
- **THEN** both readings complete and after closure they return zero and no round trip

Evidence: crates/tokio-nethernet/src/transport/mod.rs (`monitor_reads_while_session_is_locked`)
