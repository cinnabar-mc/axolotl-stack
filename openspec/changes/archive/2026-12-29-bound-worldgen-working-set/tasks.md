# Tasks

## 1. Runtime and terrain

- [x] 1.1 Measure live pack bytes and release binding data.
- [x] 1.2 Check the spawn deadline and charge pending columns until dequeue.
- [x] 1.3 Batch exact noise samples and stream density columns.

## 2. Validation

- [x] 2.1 Run focused `cargo test -p unastar` suites with default and worldgen features, including `perf_budgets` and `worldgen_output_hash`.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar --all-targets -- -D warnings`, `cargo run -p parity -- check`, redaction and strict spec validation.
