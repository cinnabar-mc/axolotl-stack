## 1. Bound tick work

- [x] 1.1 Measure the base with stream, tick, TNT and single-edit workloads.
- [x] 1.2 Reuse explosion scratch and query overlapping columns. Check live changes between blasts.
- [x] 1.3 Reuse clean payloads and catch up overlapping section edits. Compare answers to full encodings.
- [x] 1.4 Cache repeated chunk lookups. Test replacement, removal and dimension isolation.

## 2. Verify

- [x] 2.1 Repeat the workloads and compare work counts.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar --all-targets -- -D warnings`, `cargo run -p parity -- generate`, `cargo run -p parity -- check` and `openspec validate --all --strict`.
- [x] 2.3 Regenerate the protocol and check the codec, generator and packet crates.
- [x] 2.4 Verify a continuously edited 157-column view completes and the simulated queue stays within 512 KiB.
- [x] 2.5 Run `stream_bench --link-kib-per-tick 200 --assert` with the tighter queue limit.
- [ ] 2.6 Pass the full `cargo test -p unastar` suite. Four tests failed across LAN login, container persistence, item use and source boundaries.

## 3. Bound TNT chain work

- [x] 3.1 Compare sight, block order, random draws and pushes against the original calculations.
- [x] 3.2 Count spatial candidates, sight rays, cell reads, hurt calls, push pairs and selector builds.
- [x] 3.3 Run the formatter, Clippy, parity check and strict spec validation plus `cargo test -p unastar explosion`, `cargo test -p unastar selector` and `cargo test -p unastar --test perf_budgets`.
