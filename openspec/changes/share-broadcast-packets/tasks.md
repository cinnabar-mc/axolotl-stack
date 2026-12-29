## 1. Share, keep and find

- [x] 1.1 Encode a packet for several players once and put the same bytes into every session's batch.
- [x] 1.2 Let the outbound queue outlast a short stall in a crowd and hold back what can wait at 1,024 packets.
- [x] 1.3 Tell blocks, items, falling blocks and orbs that changed past a full queue.
- [x] 1.4 Keep the players in range by chunk, from tick to tick.
- [x] 1.5 Hold columns, blobs and owed blocks to the room for what can wait, packet by packet.
- [x] 1.6 Tell owed block actors as their own senders do, and forget those out of view or left behind in a dimension.

## 2. Validate

- [x] 2.1 Compare `tick_bench` and `crowd_bench` with the base.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar -p jolyne --all-targets -- -D warnings`, `cargo test -p unastar -p jolyne`, `cargo run -p parity -- check` and `openspec validate --all --strict`.
