## 1. Transport

- [x] 1.1 Reproduce the blackout with two sans-IO peers, then check authentication, ordering, routing and expiry.
- [x] 1.2 Publish nonblocking measurements and test contention, shared receive storage and listener cleanup.
- [x] 1.3 Reuse send storage where ownership permits and verify segment framing.

## 2. Validation

- [x] 2.1 Run `cargo fmt --all -- --check`, `cargo clippy -p tokio-nethernet --all-targets -- -D warnings` and `cargo test -p tokio-nethernet`.
- [x] 2.2 Run `cargo run -p parity -- check` and `openspec validate --all --strict`.
