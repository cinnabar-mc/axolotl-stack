# Tasks

## 1. Register and settings

- [x] 1.1 `protection/register.rs`: the table, one enum variant per entry
- [x] 1.2 `protection/settings.rs`: `[gameplay]`, errors with the nearest names, the old key, the line at the start
- [x] 1.3 `Protection`: resolved once into the configuration resource, one bit test per question
- [x] 1.4 Both `unastar.toml` files

## 2. Move what exists

- [x] 2.1 Guarded breaking as `fast_breaking` and `air_breaking`
- [x] 2.2 `false_position`, `distant_blocks`, `distant_hits`
- [x] 2.3 `false_item_requests` and `relay_flood`: counted, never opened
- [x] 2.4 `on_violation`: count, log, kick

## 3. Tests and documents

- [x] 3.1 The register against the sources, the documents and the page made from it
- [x] 3.2 Every built entry in every tier and with its exception, through packets
- [x] 3.3 Rights and limits: the privilege tests run with everything open; their code does not know the register
- [x] 3.4 `docs/guides/protection.md`, READMEs, quirks, parity rows, decision 0134

## 4. Validate

- [x] 4.1 `rustfmt`, `parity check`, `openspec validate protection-tiers --strict`
- [ ] 4.2 `cargo clippy -p unastar --all-targets -- -D warnings`
- [ ] 4.3 `cargo test -p unastar --lib --tests`
