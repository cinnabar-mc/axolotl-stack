## ADDED Requirements

### Requirement: Block work follows what changed
The server SHALL leave out block work that decides nothing, and SHALL reach the same blocks, packets and random draws as if it had done all of it.

#### Scenario: Circuits at rest
- **WHEN** nothing near a circuit changes and nothing in it waits
- **THEN** updates read none of its blocks, also while another circuit runs elsewhere

#### Scenario: A player breaks a power source
- **WHEN** a block goes without the circuit being told
- **THEN** the next update looks at every circuit that may have read it, across chunk borders

#### Scenario: A sub-chunk where nothing ticks
- **WHEN** a random pick falls into it
- **THEN** its number is drawn and no block is looked up

#### Scenario: A hopper with nothing to move
- **WHEN** it is empty, or nothing it holds finds room
- **THEN** it copies no slots, and a chest it reaches for the first time still has its loot unpacked

Evidence: `crates/unastar/src/server/game/redstone/work_tests.rs`, `crates/unastar/src/server/game/random_ticks/tests.rs`, `crates/unastar/src/server/game/containers/tests.rs`, `crates/unastar/tests/perf_budgets.rs`
