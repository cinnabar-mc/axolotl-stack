## 1. Bound tick work

- [x] 1.1 Measure the base with stream, tick, TNT and single-edit workloads.
- [x] 1.2 Reuse explosion scratch and query overlapping columns. Check live changes between blasts.
- [x] 1.3 Reuse clean payloads and defer rapid edits. Compare answers to full encodings.
- [x] 1.4 Cache repeated chunk lookups. Test replacement, removal and dimension isolation.

## 2. Verify

- [x] 2.1 Repeat the workloads and compare work counts.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar --all-targets -- -D warnings`, `cargo test -p unastar`, `cargo run -p parity -- generate`, `cargo run -p parity -- check` and `openspec validate --all --strict`.
- [x] 2.3 Regenerate the protocol and check the codec, generator and packet crates.
