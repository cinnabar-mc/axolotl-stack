## 1. Measurement

- [x] 1.1 Reproduce stale fixture decoding and test the timed codec and stream paths.
- [x] 1.2 Separate block, circuit and fuse times while preserving system order.
- [x] 1.3 Test nearest ranks, stage totals and the 50 ms boundary. Seed both tick examples.
- [x] 1.4 Add the profiling build and the pull request work budget check.

## 2. Validation

- [x] 2.1 Run `cargo fmt --all -- --check` and `cargo clippy -p unastar -p bench-compare --all-targets -- -D warnings`.
- [x] 2.2 Run `cargo test -p unastar --test tick_log --test perf_budgets`, `cargo test -p bench-compare` and `cargo run -p parity -- check`.
- [x] 2.3 Run `openspec validate --all --strict`.
