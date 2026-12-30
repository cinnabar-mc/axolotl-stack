## 1. Share and stop searching

- [x] 1.1 Encode `PlayerLocation`, skins, jukebox state, lodestone news and the removals of paintings and leash knots once.
- [x] 1.2 Keep a locator bar in the order the players are gone through.
- [x] 1.3 Let a session's queue fill before its task looks at it again.
- [x] 1.4 Keep the framing buffer of a connection and give each batch its own allocation.

## 2. Validate

- [x] 2.1 Compare `crowd_bench` and `crowd_network_bench` with the base.
- [x] 2.2 Run `cargo fmt --all -- --check`, `cargo clippy -p unastar -p jolyne --all-targets -- -D warnings`, `cargo test -p jolyne`, `cargo test -p bench-compare`, the affected `cargo test -p unastar --lib` suites, `cargo test -p unastar --test perf_budgets --test outbound_backpressure`, `cargo run -p parity -- check` and `openspec validate --all --strict`.
