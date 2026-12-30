## MODIFIED Requirements

### Requirement: Outbound batching and backpressure
Outbound packets SHALL be framed into a pending batch sealed by the `FlushMode` (`Immediate` default, `Manual`, `Interval`) and always sealed at `max_packets_per_outbound_batch` or `max_pending_bytes`. Sealed bytes awaiting the transport MUST stay within `max_queued_bytes`; a batch that would exceed it MUST be dropped with `ProtocolError::WriteBufferFull` without advancing the cipher. A failed encode MUST leave earlier packets intact. A connection MUST keep the buffers it frames and compresses in, and a sealed batch MUST be an allocation of its own size that nothing else refers to.

#### Scenario: Default bounds
- **WHEN** `ConnectionOptions::default()` is used
- **THEN** batches auto-seal at 812 packets or 256 KiB pending, and sealed output is capped at 64 MiB

#### Scenario: Interval flush
- **WHEN** packets are queued under `FlushMode::Interval(50 ms)`
- **THEN** they are sealed together once 50 ms have passed since the first one, and not before

#### Scenario: Refused batch keeps the cipher in sync
- **WHEN** an encrypted connection refuses a batch with `WriteBufferFull`
- **THEN** batches sent afterwards still decrypt and verify at the peer

#### Scenario: Join groups leave as single batches
- **WHEN** the server sends the `StartGame` group, or answers `RequestChunkRadius`, under `FlushMode::Immediate`
- **THEN** the group, and `ChunkRadiusUpdated` with `PlayStatus(PlayerSpawn)`, each leave as one batch

#### Scenario: Batches in flight
- **WHEN** a connection seals batch after batch while the transport still holds earlier ones
- **THEN** each costs one buffer of the batch's own size and its handle, compressed or not, encrypted or not

Evidence: crates/jolyne/tests/outbound_work_budget.rs (test `a_sealed_batch_allocates_only_its_payload`), crates/jolyne/src/config.rs (`ConnectionOptions`, `FlushMode`), crates/jolyne/docs/ARCHITECTURE.md, crates/jolyne/src/proto/conn.rs (`flush_modes_immediate_manual_interval_and_auto_seal_limits`, `refused_batch_leaves_the_cipher_in_sync`, `failed_encode_keeps_the_pending_batch_intact`, `switching_to_interval_arms_the_timer_for_pending_packets`, `send_batch_splits_at_the_limit_with_the_requested_reliability`), crates/jolyne/src/proto/tests.rs (`start_game_and_spawn_answers_leave_as_single_batches`), crates/jolyne/src/stream/tests.rs (`manual_and_interval_flush_batch_packets`, `sends_wait_for_transport_capacity`)
