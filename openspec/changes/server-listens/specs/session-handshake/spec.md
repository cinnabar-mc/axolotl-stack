## MODIFIED Requirements

### Requirement: Mandatory phase deadlines
Every join phase SHALL have an absolute deadline, checked first in `advance`, that also bounds every write and wait of the async step. Reaching the deadline MUST fail with `ProtocolError::Timeout(HandshakePhase)`, and huge configured timeouts MUST be capped instead of overflowing `Instant`.

#### Scenario: Default deadlines
- **WHEN** default configs are used
- **THEN** the server's `first_packet_timeout` (5 s, from accept to `RequestNetworkSettings`), `login_timeout` (30 s, from accept through `ClientToServerHandshake`, including login verification), `resource_pack_timeout` (5 min) and `spawn_timeout` (60 s, from `StartGame`) and the client's `join_timeout` (120 s, every phase) apply

#### Scenario: Deadline is exclusive
- **WHEN** `login_timeout` is 3 s
- **THEN** `advance` at 2.999 s waits and `advance` at exactly 3 s fails

#### Scenario: Duration::MAX
- **WHEN** every timeout, and an interval flush, is `Duration::MAX`
- **THEN** each deadline lies more than 50 years ahead and nothing panics

#### Scenario: A stalled peer cannot hold a step
- **WHEN** the peer stops answering or reading during an async step
- **THEN** the step fails at its deadline

Evidence: crates/jolyne/src/proto/phase.rs (`deadline_after`), crates/jolyne/src/config.rs (`BedrockListenerConfig::default`, `ClientConfig::default`), crates/jolyne/src/stream/server/mod.rs (`authenticate`), crates/jolyne/src/proto/tests.rs (`each_stage_has_a_mandatory_deadline`, `deadline_elapses_exactly_at_login_timeout`, `huge_configured_timeouts_mean_far_deadlines_not_overflow`, `resource_pack_timeouts_and_failures_have_their_own_disconnect_reasons`), crates/jolyne/src/stream/tests.rs (`advancing_is_bounded_by_the_step_deadline`)
