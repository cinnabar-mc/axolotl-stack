## 1. Implement

- [x] 1.1 Compare distances and windows on the runtime generator, then dispatch by need and distance.
- [x] 1.2 Place each settled vein cell once and keep the scalar rule as the test reference.
- [x] 1.3 Skip height, actor and bounds work in the decoration region that cannot matter.

## 2. Validate

- [x] 2.1 Compare hashes of 4,096 chunks of the BDS packs over four seeds with the base.
- [x] 2.2 Run `cargo test -p unastar --lib -- world::`, `cargo clippy -p unastar_noise -p unastar --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo run -p parity -- check` and `openspec validate --all --strict`.
