# Tasks

- [x] 1.1 Save passes with a per-tick budget, retries and one log line per cause (`server/autosave.rs`)
- [x] 1.2 `SaveInFlight`, `WorldProvider::checkpoint`, level data deletions after a failed save
- [x] 1.3 Stop signals (`server/stop_signal.rs`) and the wait before the final save
- [x] 1.4 `/save hold`, `query`, `resume` against the autosave
- [x] 1.5 `[autosave]` with validation, in both samples and the README
- [x] 2.1 Tests that drive `network_tick` and drop the server without a shutdown; a signal test on the binary
- [x] 2.2 `cargo clippy -p unastar --all-targets -- -D warnings`; the coordinator runs `cargo test -p unastar`
- [x] 3.1 Parity rows `world.persistence` and `save`, `parity generate`, `parity check`
- [x] 3.2 Decision 0073, the specs, a solution note
