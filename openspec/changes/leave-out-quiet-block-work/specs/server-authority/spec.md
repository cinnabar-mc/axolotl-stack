## ADDED Requirements

### Requirement: Block work follows what changed
The server SHALL leave out block work that decides nothing, and SHALL reach the same blocks, packets and random draws as if it had done all of it.

#### Scenario: Circuits at rest
- **WHEN** nothing near a circuit changes and nothing in it waits
- **THEN** updates read none of its blocks, also while another circuit runs in chunks it does not reach

#### Scenario: Comparators at rest
- **WHEN** a circuit at rest has comparators
- **THEN** each is still asked every tick for what the container behind it holds, and the circuit is looked at again only when that changed

#### Scenario: A comparator set in the middle of a tick
- **WHEN** a command puts one in the place of another part before the circuit reads the containers
- **THEN** its container is read in that tick

#### Scenario: A player breaks a power source
- **WHEN** a block goes without the circuit being told
- **THEN** the next update looks at every circuit that may have read it, across chunk borders, and what waited in the block wakes nothing

#### Scenario: A sub-chunk where nothing ticks
- **WHEN** a random pick falls into one whose palette lists no block a random tick acts on
- **THEN** its number is drawn and no block is looked up

#### Scenario: A palette that lists more than its cells hold
- **WHEN** the last block that ticks left a sub-chunk and its palette was not written anew
- **THEN** picks there are looked up as before and do nothing

#### Scenario: A hopper with nothing to move
- **WHEN** it is empty, or nothing it holds finds room
- **THEN** it copies no slots, but reads a container it reaches for the first time, or one with loot yet to roll, as it did before

Evidence: `crates/unastar/src/server/game/redstone/work_tests.rs`, `crates/unastar/src/server/game/redstone/parts.rs`, `crates/unastar/src/server/game/chunk_work/tests/commands.rs`, `crates/unastar/src/server/game/random_ticks/tests.rs`, `crates/unastar/src/server/game/containers/tests.rs`, `crates/unastar/tests/perf_budgets.rs`
