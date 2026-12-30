## 1. Chunk loading

- [x] 1.1 Test short refills, tiled replay and viewerless loads.
- [x] 1.2 Admit by priority across ticks and rank outside the worker lock.
- [x] 1.3 Bound independent replay caches and increase Bedrock lookup capacity.
- [x] 1.4 Defer unused encodings and release them when demand ends.

## 2. Checks

- [x] 2.1 Run `cargo fmt --all -- --check` and `cargo clippy -p unastar --all-targets -- -D warnings`.
- [x] 2.2 Run `cargo test -p unastar world::ecs`, `cargo test -p unastar world::generator` and `cargo test -p unastar --test perf_budgets`.
- [x] 2.3 Run `cargo run -p parity -- check` and `openspec validate --all --strict`.
