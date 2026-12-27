## 1. Measure and bound work

- [x] 1.1 Reproduce the stationary scan and verify priority order across changes and retries.
- [x] 1.2 Index available work and preserve generation refill and send pacing.
- [x] 1.3 Count mob comparisons, viewer allocations and density evaluations.

## 2. Validate

- [x] 2.1 Run the affected `cargo test -p unastar --lib` suites and `cargo test -p unastar --test perf_budgets --test stream_respawn --test source_boundaries --test bds_subchunks`, `cargo test -p unastar_noise --lib --tests` and `cargo clippy -p unastar_noise -p unastar --all-targets -- -D warnings`.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo run -p parity -- check` and `openspec validate --all --strict --no-interactive`.
