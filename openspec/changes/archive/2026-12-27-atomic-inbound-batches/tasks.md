## 1. Network admission

- [x] 1.1 Claim protocol DisconnectPacket and reproduce split batches and false flood kicks.
- [x] 1.2 Preserve batch boundaries in Jolyne and publish admitted packets at boundaries or byte stalls in Unastar.
- [x] 1.3 Exercise rotation, departures, flood limits and the 64 held actions.

## 2. Verification

- [x] 2.1 Update server docs and parity. Run `cargo run -p parity -- generate` and `cargo run -p parity -- check`.
- [x] 2.2 Run `cargo test -p jolyne`, Unastar network and server tests and the packet-order benchmark.
- [x] 2.3 Run `cargo fmt --all -- --check`, `cargo clippy -p jolyne -p unastar --all-targets -- -D warnings`, and `openspec validate --all --strict`.
