## MODIFIED Requirements

### Requirement: Batch framing and inbound limits
A batch SHALL be `[0xFE when RakNet][algorithm byte once negotiated][(varuint length, header varuint, body)*]`, where the header holds a ten-bit packet ID and two two-bit subclient IDs. Inbound batches MUST be bounded by `BatchLimits`, and until a server has answered `LoginSuccess` also by `max_login_decompressed`; a violation MUST be a terminal error for the connection. A login's auth JSON MUST be at most 64 KiB.

#### Scenario: Missing RakNet marker
- **WHEN** a `Framing::RakNet` connection receives a message whose first byte is not `0xFE`
- **THEN** it fails with `ProtocolError::InvalidBatchId` and counts a decode error

#### Scenario: Default limits
- **WHEN** a batch decompresses to more than 16 MiB (16,777,216 bytes) or holds more than 1,600 packets
- **THEN** decoding fails with `ProtocolError::BatchTooLarge` (`DecompressionFailed` for a compressed payload) or `ProtocolError::TooManyPackets`, whether the payload was compressed, sent with the none marker, or sent before negotiation

#### Scenario: Before the login is answered
- **WHEN** a batch over `max_login_decompressed` (default 3 MiB) reaches a server connection that waits for `Login`, or that has verified it but not completed the encryption handshake
- **THEN** decoding fails, and the same batch is accepted after `LoginSuccess`

#### Scenario: Oversized auth JSON
- **WHEN** the auth JSON of a `connection_request` is over 65,536 bytes
- **THEN** `decode_login_request` fails with `AuthError::PayloadTooLarge` before parsing it

#### Scenario: Truncated or overlong frames
- **WHEN** a frame's declared length exceeds the remaining bytes
- **THEN** decoding fails with `ProtocolError::PacketLength`

#### Scenario: Unprefixed framing
- **WHEN** a `Framing::Unprefixed` connection negotiates Snappy
- **THEN** its batches start with the algorithm byte and no `0xFE` marker, and round-trip

Evidence: crates/jolyne/src/proto/batch.rs (`BatchLimits`, `size_guard_covers_compressed_none_and_plain_payloads`, `typed_decode_enforces_packet_cap`, `frame_callback_rejects_truncated_lengths_and_packet_floods`), crates/jolyne/src/proto/raw.rs (`DEFAULT_MAX_PACKETS_PER_BATCH`, `parses_ids_subclients_and_multibyte_ids`, `rejects_truncated_and_overlong_frames`, `packet_cap_is_exact`, `decode_rejects_trailing_body_bytes_in_both_paths`), crates/jolyne/src/proto/conn.rs (`raknet_frames_must_carry_the_batch_marker`, `unprefixed_framing_roundtrips_with_compression`), crates/jolyne/src/config.rs (`ConnectionOptions::max_login_decompressed`), crates/jolyne/src/proto/tests.rs (`batches_are_held_to_the_login_limit_until_login_success`), crates/jolyne/src/auth/mod.rs (`MAX_AUTH_INFO_BYTES`, `oversized_auth_info_is_refused_before_it_is_parsed`)
