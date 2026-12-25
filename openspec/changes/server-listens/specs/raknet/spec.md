## MODIFIED Requirements

### Requirement: Listener offline handshake admission
Both listener policies SHALL refuse new sessions with `NoFreeIncomingConnections` at `max_connections`, enforce `max_pending_connections`, rate-limit pings and Request1 per IPv4 address or IPv6 /64 (`ping_rate_limit_per_ip`, tracked ones bounded by `ping_rate_limit_max_entries`), and drop a half-open session 10 s after creation regardless of retries. The `Optimized` listener MUST require address-bound cookies; the `Vanilla` listener MUST answer like the Bedrock dedicated server.

#### Scenario: Optimized Request2 without the address cookie
- **WHEN** an Optimized listener receives Request2 whose cookie was not issued to that address in the current or previous 2 s rotation, or whose client GUID is non-negative
- **THEN** no Reply2 is sent and the source IP is blocked for 10 s
- **AND** a Request2 MTU outside `400..=1492`, an incompatible protocol, or an unknown offline packet ID also block the IP for 10 s

#### Scenario: Optimized MTU grant
- **WHEN** an Optimized listener accepts Request2
- **THEN** the session MTU is `min(max_mtu, requested)` and Reply1 grants were clamped to `[400, max_mtu]`

#### Scenario: Vanilla listener answers like the dedicated server
- **WHEN** a Vanilla listener receives a 1492-byte probe and then Request2
- **THEN** Reply1 carries no cookie and grants `min(payload + 28, min(max_mtu, 1400))`, Reply2 echoes the requested MTU, and the session MTU is `max(576, clamp(mtu, 400, min(max_mtu, 1400)))`
- **AND** GUID/address conflicts get `AlreadyConnected` and a same-IP connection within 50 ms gets `IpRecentlyConnected` (loopback exempt)

#### Scenario: Half-open session frees its slot
- **WHEN** a peer completes Request2 against a listener with `max_connections: 1` and then goes silent for more than 10 s
- **THEN** the slot is freed and a new client can connect and be accepted

#### Scenario: One IPv6 network
- **WHEN** 1,000 addresses of one /64 each send a Request1, or one of them is blocked
- **THEN** they share one budget, one tracked entry and the block, and another /64 is not affected

Evidence: crates/tokio-raknet/src/transport/listener/rate_limiter.rs (`holder`, test `an_ipv6_network_has_one_budget_and_one_entry`), crates/tokio-raknet/src/transport/listener/offline.rs (`request1_is_stateless_and_request2_requires_address_cookie`, `reply1_wire_per_policy`, `vanilla_reply1_mtu_is_payload_plus_28_capped_at_1400`, `vanilla_reply2_echoes_requested_mtu_and_session_mtu_is_clamped`, `vanilla_same_ip_within_50ms_is_ip_recently_connected`, `vanilla_guid_or_address_conflict_is_already_connected`), crates/tokio-raknet/src/transport/listener/rate_limiter.rs (`cookies_are_address_bound_and_expire_after_two_rotations`, `blocks_expire_and_are_shared_by_source_ip`, `test_rate_limiter_caps_tracked_ip_cardinality`), crates/tokio-raknet/tests/integration_handshake.rs (`test_half_open_request2_session_times_out_and_frees_slot`, `test_request2_rechecks_max_connections`)

## ADDED Requirements

### Requirement: Listener for IPv6 alone
A listener bound to an IPv6 address with `only_v6` SHALL take IPv6 peers alone on every system, so that another listener can have the same port for IPv4. Without it the system decides.

#### Scenario: Both families at one port
- **WHEN** one listener has `0.0.0.0` and another `[::]` with `only_v6` at the same port
- **THEN** both bind

Evidence: crates/tokio-raknet/src/transport/listener.rs (`RaknetListenerConfig::only_v6`, test `an_ipv6_listener_leaves_the_ipv4_port_alone`)
