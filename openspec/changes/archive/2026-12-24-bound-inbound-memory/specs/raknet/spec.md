## MODIFIED Requirements

### Requirement: Bounded send and receive queues
A listener session SHALL disconnect with `DisconnectReason::QueueTooLong` when its queued reliable data exceeds `max_queued_reliable_bytes` (default 1 MiB, 4 MiB in `high_performance()`); `Optimized` MUST count unsent bytes and `Vanilla` MUST count reliable bytes until ACKed. `Vanilla` MUST keep at most 512 reliable messages in flight. A client stream MUST buffer up to 4096 unread received messages, an accepted one up to 1024.

#### Scenario: Client receive queue capacity
- **WHEN** the server sends 4096 messages that the client application does not read
- **THEN** the connection remains open and all 4096 are readable

#### Scenario: Client receive queue overflow
- **WHEN** the server sends 4097 messages that the client does not read
- **THEN** the client disconnects and the server-side stream observes a disconnect or close within 4 s

#### Scenario: Vanilla unACKed bytes count toward the limit
- **WHEN** a Vanilla session's sent-but-unacknowledged reliable bytes exceed `max_queued_reliable_bytes`
- **THEN** the session disconnects with `QueueTooLong`

Evidence: crates/tokio-raknet/tests/integration_handshake.rs (`client_buffers_4096_unread_messages`, `full_client_receive_queue_notifies_server_of_disconnect`), crates/tokio-raknet/src/session/manager/tick.rs (`vanilla_queue_limit_counts_unacked_reliable_bytes`), crates/tokio-raknet/src/session/vanilla.rs (`new_sends_stop_at_512_messages_in_flight`), crates/tokio-raknet/src/transport/listener.rs (`high_performance`)

## ADDED Requirements

### Requirement: Received bytes are bounded
A listener session SHALL NOT hold more than `max_inbound_bytes` (default 2 MiB) of received data: fragments, ordered messages waiting for an earlier one and unread messages, each with the memory that keeping it takes. Over it the listener MUST notify the peer (`QueueTooLong`) and drop the session at once, without draining it. While all sessions hold more than `max_total_inbound_bytes` (default 128 MiB), each maintenance tick MUST drop every session holding over an even share.

#### Scenario: Unread messages
- **WHEN** a stream with `max_inbound_bytes` of 256 KiB is not read and its client sends two messages of 200 KiB
- **THEN** the client is disconnected

#### Scenario: Many small messages
- **WHEN** 300 messages of 200 bytes wait unread on the same listener
- **THEN** the connection stays open, all 300 are readable in order, and they no longer count once read

#### Scenario: Messages waiting for an earlier one
- **WHEN** ordered messages arrive ahead of a missing index
- **THEN** they count until the missing one arrives or is skipped

#### Scenario: One-byte messages
- **WHEN** 1,999 messages of one byte wait for an earlier one, in whatever order they arrived
- **THEN** they count as at least the heap memory they take, and as at most twice that

Evidence: crates/tokio-raknet/src/transport/listener.rs (`RaknetListenerConfig`, `invalid_listener_config_is_rejected`), crates/tokio-raknet/src/transport/listener/online.rs (`refuse_excess_inbound`, `inbound_allowance`), crates/tokio-raknet/src/session/ordering_channels.rs (`buffered_bytes_follow_what_waits_for_an_earlier_index`), crates/tokio-raknet/src/session/split_assembler.rs (`buffered_bytes_count_incomplete_messages_only`), crates/tokio-raknet/src/session/held.rs (`reordered_messages_take_no_more_than_they_count`, `fragments_take_no_more_than_they_count`, `unread_messages_take_no_more_than_they_count`), crates/jolyne/tests/raknet_listener.rs (`unread_messages_are_bounded_by_bytes`)
