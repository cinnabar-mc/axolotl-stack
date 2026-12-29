## MODIFIED Requirements

### Requirement: HTTP endpoint signaling
The `endpoint` feature SHALL implement go-nethernet's HTTP signaling: `GET`/`HEAD /v1/join` returns status JSON, and `POST /v1/join/<u64>` with an SDP body returns the answer as `200 application/sdp`. Bodies MUST be capped at `max_offer_size` (1 MiB) and pending negotiations at 1024. The client MUST accept any 2xx answer, MUST treat an empty or all-digit body as a failure, and MUST reject endpoint URLs without an explicit port or with a path. Trickle ICE is disabled.

#### Scenario: Handler status codes
- **WHEN** an offer is over 1 MiB, empty, or addressed to a non-`u64` network ID, or the offer queue is full, or no answer arrives within 15 s
- **THEN** the handler replies 413, 400, 400, 503 and 502 respectively, leaves nothing pending, and after a timeout notifies the listener with `CONNECTERROR` 14
- **AND** other methods on `/v1/join` get 405 with an `Allow` header

#### Scenario: Client answer handling
- **WHEN** the endpoint replies 201 or 202 with an SDP body
- **THEN** the client delivers it as the answer to every subscriber, while a 300 status, an empty body, a body `37`, or a body over 1 MiB fails the offer

#### Scenario: Per-negotiation credentials
- **WHEN** a credential provider is configured
- **THEN** it is called for each negotiation and its errors fail that negotiation

#### Scenario: No status
- **WHEN** a client asks `GET /v1/join` and no status is set
- **THEN** it gets 200 with an empty body and `application/json`, as from the dedicated server

#### Scenario: Offers of one address
- **WHEN** a handler that serves by itself gets a 17th offer from one IPv4 address or IPv6 /64, or a 49th from one IPv6 /48, within 30 s (`max_offers_per_address` and three times that)
- **THEN** it replies 429 and the listener does not hear of the offer, while other addresses and `GET /v1/join` are answered
- **AND** a 17th connection an address has open at once is closed

#### Scenario: Failed accepts
- **WHEN** accepting a connection fails, because the client left or the system has no file descriptors
- **THEN** the handler goes on: at once for a client that left, otherwise after a wait from 10 ms doubling to 1 s

#### Scenario: Dead socket
- **WHEN** accepting fails for 30 s for another reason than a shortage
- **THEN** the handler closes, and the listener that has it ends

Evidence: crates/tokio-nethernet/src/endpoint.rs (`Handler::handle_request`, `Client`, `parse_url`, tests `client_pong_data_is_a_no_op`, `handler_serves_sdp_answer_and_cleans_pending`, `handler_rejects_bad_offers_and_full_admission_queue`, `negotiation_timeout_cleans_pending_and_notifies_listener`, `client_accepts_any_success_status`, `client_rejects_empty_numeric_and_oversized_answers`, `endpoint_urls_require_explicit_port_and_no_path`, `credentials_are_requested_each_time_and_errors_propagate`, `subscriptions_are_bounded_and_dropped_receivers_unregister`, `ping_method_mismatch_is_405`, `status_json_and_raknet_round_trip`, `one_address_has_a_number_of_offers`, `failed_accepts_do_not_end_the_server`, `an_offer_comes_from_the_address_of_its_connection`), crates/tokio-nethernet/src/peers.rs, crates/tokio-nethernet/PARITY.md (rows H1, H2)
Verified by: `cargo test -p tokio-nethernet --features endpoint`

### Requirement: LAN discovery listener behaviour
`DiscoveryListener` SHALL receive into a 65535-byte buffer and drop any datagram that fills it. Without server data it MUST send a request every `broadcast_interval` (2 s) to each interface's directed broadcast; while announcing it MUST only answer requests at their source. Peer addresses MUST be learned only from responses and messages, and peer state MUST be bounded. LAN negotiation MUST be non-trickle and MUST NOT require identities. A signal to a peer whose header has a version MUST be repeated 100, 200, 400 and four times 500 ms after the last until the peer acknowledges it; of a repeated one every copy MUST be acknowledged and one handled. Responses and signals MUST fit 1232 bytes where names and candidates can be left out for it.

#### Scenario: Large SDP over UDP
- **WHEN** a message packet carrying a `CONNECTREQUEST` with an SDP of 256 candidate lines arrives after three truncated copies of it
- **THEN** the truncated copies are discarded and the full signal is delivered with the sender's network ID

#### Scenario: Request destinations
- **WHEN** the configured destination is `255.255.255.255:7551`
- **THEN** requests go to the directed broadcast of every non-loopback, non-169.254, non-/32 IPv4 network, deduplicated, plus `[ff02::1]` (and v4-mapped addresses) on an IPv6 socket, or the limited broadcast if no network qualifies

#### Scenario: Requests teach no route
- **WHEN** an announcing listener receives a request
- **THEN** it unicasts a response but cannot signal that peer until a message or response from it arrives

#### Scenario: Expiry
- **WHEN** a peer stays silent after a response
- **THEN** its server entry is dropped after 5 s and its address after 60 s

#### Scenario: Flood bounds
- **WHEN** 1200 distinct senders respond and 256 messages arrive with the 128-signal queue full
- **THEN** at most 1024 peers and responses are retained, new signals are dropped, reception never blocks, and an existing peer's response is still updated

#### Scenario: Inline candidates on LAN
- **WHEN** a LAN dialer and listener negotiate
- **THEN** offer and answer carry their candidates inline and no `CANDIDATEADD` is sent

#### Scenario: Receive errors never stop listening
- **WHEN** `recv_from` fails on any platform
- **THEN** ICMP-unreachable (connection reset or refused), interrupted and, on Windows, truncated-datagram errors are ignored, any other error is logged and retried after a backoff from 10 ms doubling to 1 s, and the receive loop keeps running for the listener's lifetime

#### Scenario: Pong data updates are never dropped
- **WHEN** `set_pong_data` is called while a discovery reply is reading the current server data
- **THEN** the update still lands, because the data sits behind a synchronous lock that is never held across an await
- **AND** on the HTTP endpoint `Client`, which has no pong data, the call is ignored with a debug log instead of panicking

#### Scenario: A repeated offer
- **WHEN** the same offer of a 1.26.70 peer arrives three times at a guarded listener
- **THEN** three acknowledgements go back, one signal is delivered and one offer is counted

#### Scenario: A peer of before 1.26.70
- **WHEN** the last packet of a peer had version 0
- **THEN** it gets a signal once, in a plain message packet

#### Scenario: Invalid reliable packets
- **WHEN** a reliable packet has version 0, sequence 0, another sender inside or another recipient
- **THEN** it is neither acknowledged nor handled

#### Scenario: Long names and many candidates
- **WHEN** the server data would take more than 587 bytes, or a signal more than 1123
- **THEN** the names are cut, the longer first, and the candidates least near the peer are left out, one at least staying

#### Scenario: Requests over IPv6
- **WHEN** a listener is on `[::]`
- **THEN** it is in the group `ff02::1` on every interface with IPv6, also on one that comes up later

#### Scenario: Announcing listeners look for nobody
- **WHEN** a listener with server data receives a response
- **THEN** it keeps neither the response nor the address

#### Scenario: Guarded listener
- **WHEN** `DiscoveryListenerConfig::guard` is set and a datagram comes from an address outside the networks of the machine, or outside the one of `LanGuard::interface`
- **THEN** it is dropped unread
- **AND** of one IPv4 address or IPv6 /64 at most 16 offers (`max_offers`) and 120 other datagrams in 30 s are looked at, of an IPv6 /48 three times that
- **AND** link-local IPv6 addresses are taken on every interface, or on that of an IPv6 `interface`

#### Scenario: Places of a guarded listener
- **WHEN** a guarded listener gets a message
- **THEN** its sender gets one of the 1024 places only by an offer to this listener, and only the same address (IPv6: /64) signals under that name afterwards
- **AND** a full table gives a newcomer the oldest place of the address that holds the most

Evidence: crates/tokio-nethernet/src/discovery/mod.rs (`DiscoveryListener`, `request_destinations`, `recv_error_action`, `RECV_ERROR_INITIAL_BACKOFF`, `RECV_ERROR_MAX_BACKOFF`, tests `receive_errors_never_stop_listening`, `contended_pong_data_update_is_not_dropped`, `large_sdp_survives_udp_receive`, `bounded_state_and_full_signal_queue_do_not_block`, `recipient_filter_and_response_expiry`, `expiry_keeps_addresses_60s_and_servers_5s`, `requests_do_not_make_a_peer_addressable`, `directed_broadcasts_follow_interfaces`), crates/tokio-nethernet/tests/discovery_test.rs (`test_discovery_connect_flow`, `lan_offers_and_answers_carry_inline_candidates`, `announcing_listener_sends_no_requests`, `test_discovery_broadcast`), crates/tokio-nethernet/PARITY.md (rows L9-L17, N1, N7, S9)
Evidence for 1.26.70: crates/tokio-nethernet/src/discovery/{packet,reliable,fit,on_link}.rs, tests `a_repeated_offer_is_one_offer`, `an_invalid_reliable_packet_gets_no_answer`, `codec_matches_go_nethernet_marshal`, `names_are_cut_the_longer_first`, `the_candidates_near_the_peer_stay`
Evidence for the guard: crates/tokio-nethernet/src/discovery/on_link.rs, crates/tokio-nethernet/src/peers.rs, tests `a_guarded_server_takes_a_number_of_offers_from_neighbours`, `a_guarded_server_answers_a_number_of_requests`, `an_announcing_server_keeps_no_responses`
Verified by: `cargo test -p tokio-nethernet --features discovery`

### Requirement: Send completion, backpressure, close and failure containment
A send SHALL complete once SCTP accepted every segment, never waiting for the peer's acknowledgement, and MUST pause while more than 1 MiB is unacknowledged. Inbound completed messages MUST be queued up to `incoming_channel_capacity`, after which SCTP reads pause. Graceful `close` MUST wait until queued bytes are acknowledged, then reset both channels and abort SCTP; dropping a stream aborts at once. A panic in the WebRTC stack or a hook MUST fail only the affected connection or offer.

#### Scenario: Sends do not wait for delayed SACK
- **WHEN** 20 small reliable messages are sent back to back while the peer reads nothing
- **THEN** all sends complete in under 200 ms and arrive in order

#### Scenario: Bounded inbound queue
- **WHEN** `incoming_channel_capacity` is 1 and 200 reliable messages are sent before the peer reads
- **THEN** every message arrives in order, with no message dropped

#### Scenario: Drained close
- **WHEN** a side sends a 140000-byte message and immediately closes
- **THEN** the peer receives the whole message, then `Err(ConnectionClosed)` within 1 s, then end of stream, and later sends fail with `ConnectionClosed`

#### Scenario: Contained panic
- **WHEN** a panic unwinds out of a transport call
- **THEN** that stream yields `DependencyPanic` once, then ends, its driver stops calling the stack, and the peer connection is unaffected
- **AND** a panic while a listener handles one offer replies `CONNECTERROR` 35 for that offer and the listener keeps serving others

#### Scenario: A send fails after the peer's last word
- **WHEN** a peer sends a message and closes, and this side sends before it read the message
- **THEN** the send fails, and the message can still be read

Evidence: crates/tokio-nethernet/src/stream.rs (`send_failed`, test `a_failed_send_leaves_what_came_before_it`), crates/tokio-nethernet/src/stream.rs (tests `small_reliable_sends_do_not_wait_for_delayed_sack`, `bounded_inbound_queue_backpressures_through_sctp_window`, `real_loopback_fragmentation_unreliable_header_and_drained_close`, `contained_panic_poisons_the_connection`), crates/tokio-nethernet/src/transport/session.rs (`BUFFERED_HIGH`, `BUFFERED_LOW`), crates/tokio-nethernet/src/error.rs (`catch_dependency_panic`), crates/tokio-nethernet/src/listener.rs (`negotiation_panic_fails_only_that_offer_with_typed_error`), crates/tokio-nethernet/PARITY.md (rows P9, X14, X15)

## ADDED Requirements

### Requirement: Checks go to the address that offered
When the signaling knows the address an offer came from (`Signaling::offer_source`: the HTTP endpoint that serves by itself, and LAN discovery), a listener SHALL check only candidates at that IPv4 address or in that IPv6 /64, inline or trickled, and at most 4 of them. It MUST NOT send anything to another address because an offer names it. An offer nobody waits for any more MUST be dropped.

#### Scenario: An offer that names others
- **WHEN** an offer from `192.0.2.1` has candidates at `203.0.113.9`, at a `.local` name and 100 at `192.0.2.1`
- **THEN** four at `192.0.2.1` are checked and no other

#### Scenario: A peer that is reachable elsewhere
- **WHEN** none of the candidates of a peer is at the address its offer came from
- **THEN** it still connects, because its own checks show where it is

Evidence: crates/tokio-nethernet/src/listener.rs (`is_of_source`, `MAX_SOURCE_CANDIDATES`, tests `only_candidates_at_the_source_are_checked`, `a_known_peer_has_few_candidates`, `an_offer_sends_nothing_to_others`, `a_peer_at_other_addresses_still_connects`)
