## 1. Leave out quiet work

- [x] 1.1 Index circuit parts by chunk and decide only where something was stirred. Compare each update in tests with one of everything.
- [x] 1.2 Pass over sub-chunks without a block that random ticks act on. Compare blocks and random draws with looking up every pick.
- [x] 1.3 Ask for each block once in a liquid's search for a drop. Compare the ways it spreads with the full search.
- [x] 1.4 Tell idle hoppers and furnaces apart without copies. Compare with the full transfer.
- [x] 1.5 Count reads and allocations of machines at rest.

## 2. Validate

- [x] 2.1 Run `cargo test -p unastar --lib` for `redstone`, `liquids`, `containers`, `random_ticks` and `chunk_work`, and `cargo test -p unastar --test perf_budgets`.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar --all-targets -- -D warnings`, `cargo run -p parity -- check` and `openspec validate --all --strict --no-interactive`.
