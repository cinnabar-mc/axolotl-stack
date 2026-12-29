## 1. Reproduce and fix

- [x] 1.1 Reproduce retention, flush starvation and non-transitive key ordering on the old code.
- [x] 1.2 Remove the unused unchecked height update and separate key order from packet age.
- [x] 1.3 Bound BlazeDB writes and enforce a first-save deadline.
- [x] 1.4 Bound native residency and verify revisits and neighbour writes.

## 2. Validate

- [x] 2.1 Run `cargo test -p tokio-raknet`, `cargo test -p unastar_noise` and `cargo test -p unastar --lib -- chunk blazedb generator`.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p tokio-raknet -p unastar_noise -p unastar --all-targets -- -D warnings`, `cargo run -p parity -- check` and `openspec validate --all --strict`.
