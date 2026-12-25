## MODIFIED Requirements

### Requirement: HTTP endpoint signaling
The `endpoint` feature SHALL implement go-nethernet's HTTP signaling: `GET`/`HEAD /v1/join` returns status JSON, and `POST /v1/join/<u64>` with an SDP body returns the answer as `200 application/sdp`. Bodies MUST be capped at 1 MiB and pending negotiations at 1024. The client MUST accept any 2xx answer, MUST treat an empty or all-digit body as a failure, and MUST reject endpoint URLs without an explicit port or with a path. Trickle ICE is disabled.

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

#### Scenario: Offers of one address
- **WHEN** a handler that serves by itself gets a 17th offer from one IPv4 address or IPv6 /64 within 30 s (`max_offers_per_address`)
- **THEN** it replies 429 and the listener does not hear of the offer, while other addresses and `GET /v1/join` are answered
- **AND** a 17th connection an address has open at once is closed

Evidence: crates/tokio-nethernet/src/endpoint.rs (`Handler::handle_request`, `Client`, `parse_url`, tests `client_pong_data_is_a_no_op`, `handler_serves_sdp_answer_and_cleans_pending`, `handler_rejects_bad_offers_and_full_admission_queue`, `negotiation_timeout_cleans_pending_and_notifies_listener`, `client_accepts_any_success_status`, `client_rejects_empty_numeric_and_oversized_answers`, `endpoint_urls_require_explicit_port_and_no_path`, `credentials_are_requested_each_time_and_errors_propagate`, `subscriptions_are_bounded_and_dropped_receivers_unregister`, `ping_method_mismatch_is_405`, `status_json_and_raknet_round_trip`, `one_address_has_a_number_of_offers`), crates/tokio-nethernet/src/endpoint/peers.rs, crates/tokio-nethernet/PARITY.md (rows H1, H2)
Verified by: `cargo test -p tokio-nethernet --features endpoint`
