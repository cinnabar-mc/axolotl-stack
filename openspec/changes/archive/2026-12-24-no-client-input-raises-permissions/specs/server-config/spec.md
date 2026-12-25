## MODIFIED Requirements

### Requirement: Values the file does not expose use fixed defaults
`UnastarConfig::server_config` SHALL take `simulation_distance` (6 chunks) and `chunk_unload_ticks` (100 ticks) from `ServerConfig::default()`; the file MUST NOT be able to set them. `server.operators` (default empty) MUST be the starting operator list, matched by proven XUID as specified in `server-authority`, and an entry that is not all digits MUST fail validation; `/op` and `/deop` are not written back to the file.

#### Scenario: Operators from the file
- **WHEN** `operators = ["2535400000000042"]`
- **THEN** a player whose login proved that XUID is an operator when it joins

#### Scenario: A name among the operators
- **WHEN** `operators = ["MobBot"]`
- **THEN** loading the config fails with an error that names `MobBot` and the console's `op` command

Evidence: crates/unastar/src/config/mod.rs (`UnastarConfig::server_config`, `UnastarConfig::validate`), crates/unastar/src/config/tests.rs (`operators_that_are_not_xuids_are_refused`), crates/unastar/src/server/config.rs (`ServerConfig::default`), crates/unastar/src/command/exec/op.rs, crates/unastar/src/server/game/mod.rs (test `configured_operators_are_granted_on_join_by_proven_xuid`)
