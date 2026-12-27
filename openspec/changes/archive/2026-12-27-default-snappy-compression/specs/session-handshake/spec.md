## MODIFIED Requirements

### Requirement: Compression negotiation
The server SHALL send `NetworkSettings` carrying the configured algorithm and threshold uncompressed, then enable that compression for both directions. Once negotiated, every batch MUST carry an algorithm byte, a payload shorter than the threshold MUST use the `0xFF` (none) marker, and inbound batches MUST be accepted with any known marker. The client MUST adopt the advertised algorithm and threshold.

#### Scenario: Defaults
- **WHEN** `CompressionConfig::default()` is used
- **THEN** the server advertises Snappy (marker `0x01`) with threshold 1
- **AND** explicitly selecting Deflate advertises Zlib (raw DEFLATE, marker `0x00`)

#### Scenario: Levels
- **WHEN** a deflate level above 9 is configured
- **THEN** it is clamped to 9, and level 0 (Deflate or Snappy) or algorithm `None` sends every batch with the `0xFF` marker while `NetworkSettings` still advertises the configured algorithm

#### Scenario: Bad markers
- **WHEN** a negotiated connection receives an empty batch body or an unknown algorithm byte
- **THEN** decoding fails with `ProtocolError::EmptyCompressedBatch` or `ProtocolError::UnknownCompression`

#### Scenario: Unknown advertised algorithm
- **WHEN** a client receives `NetworkSettings` with an algorithm it does not know
- **THEN** it fails with `ProtocolError::UnsupportedNetworkCompression`

#### Scenario: Compression stays on in play
- **WHEN** a join completes under Deflate, Snappy or None with threshold 0
- **THEN** play packets travel compressed and encrypted in both directions

Evidence: crates/jolyne/src/config.rs (`CompressionConfig`), crates/jolyne/src/proto/batch.rs (`BatchCodec`, `threshold_selects_marker_and_roundtrips_all_algorithms`, `rejects_wrong_marker_empty_payload_and_unknown_algorithm`), crates/jolyne/src/proto/compression.rs (`engine_follows_the_negotiated_algorithm_and_level`), crates/jolyne/src/proto/conn.rs (`enabling_compression_and_encryption_seals_pending_in_the_old_format`), crates/jolyne/src/proto/tests.rs (`listener_advertises_snappy_by_default_and_honors_deflate`, `compression_and_encryption_are_active_in_play`, `client_rejects_an_unknown_network_compression`)
