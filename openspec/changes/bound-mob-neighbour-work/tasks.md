## 1. Local work

- [x] 1.1 Reproduce excess visits and column lookups in crowd tests.
- [x] 1.2 Prune push candidates and compare impulse bits with all pairs.
- [x] 1.3 Stop decided sensor counts and preserve target order with shared scratch.
- [x] 1.4 Reuse column reads within a physics pass and check changes between passes.

## 2. Validation

- [x] 2.1 Run focused `cargo test -p unastar --lib` selections and `cargo test -p unastar --test perf_budgets`.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar --all-targets -- -D warnings`, `cargo run -p parity -- check`, `openspec validate --all --strict`, `bun tools/agents/check-redactions.ts` and `git diff --check`.
