# block-light Specification

## Purpose
The block light `crates/unastar` (`world::light`) works out for gameplay: when it is worked out, what a read may rely on, and what it costs. How light spreads and which levels gameplay needs are vanilla questions, tracked in `docs/parity` (`world.lighting`, `world.random_ticks`, `mobs.natural_spawning`), not here. Why: [decision 0076](../../../docs/decisions/0076-light-a-sub-chunk-when-someone-reads-near-it.md).

## Requirements

### Requirement: Block light answers for the blocks as they are
A read of block light SHALL return the light of the loaded blocks at the moment of the read, including writes, loads and unloads earlier in the same tick: every emitter's light, less what each cell on the way dampens, across sub-chunk and column borders. The result MUST equal a full recompute from the loaded blocks, whatever was read before. Emission and dampening MUST come from the measured per-state table (`unastar_data::light`), never from a list in code.

#### Scenario: Random changes
- **WHEN** thousands of random block writes, column loads, unloads and replacements are read at random moments
- **THEN** every cell's light equals the light worked out from the blocks alone

#### Scenario: A neighbour loads later
- **WHEN** a torch stands at a column's edge and the next column loads after the torch's light was read
- **THEN** the next column's cells hold the torch's light, and lose it when the torch's column unloads

Evidence: crates/unastar/src/world/light/field.rs (`LightField::level`), crates/unastar/src/world/light/tests.rs (`following_changes_equals_recomputing`, `light_crosses_the_borders_of_chunks_that_come_and_go`, `light_follows_the_state_of_a_block`), crates/unastar-data/src/light.rs

### Requirement: Light work is done by reads and is bounded
Writing blocks and loading chunks SHALL visit no light cells: a write MUST only log its cell, in a log of at most 4,096 cells per column. A read SHALL light only sub-chunks within 14 blocks of its position (27 at most) and follow only changes in columns within that distance. A tick in which nothing changed and nothing new was read MUST visit no cells.

#### Scenario: One torch
- **WHEN** a torch is placed in open air and the light at it is read, then the torch is removed and the light read again
- **THEN** the reads visit 2,626 and 3,304 cells, and a further read visits none

#### Scenario: A large fill
- **WHEN** 32,768 blocks are written around a position and its light is read
- **THEN** the writes visit no cells and the read at most a few per cell of the sub-chunks around it

#### Scenario: Nobody asks
- **WHEN** chunks holding torches are loaded and the server ticks without a reader
- **THEN** no cells are visited

Evidence: crates/unastar/src/world/light/writes.rs (`LightLog`), crates/unastar/src/world/light/tests.rs (`a_change_visits_only_the_cells_it_reaches`, `a_large_fill_is_paid_by_the_read_and_bounded`, `an_idle_tick_visits_no_cells`), crates/unastar/examples/light_bench.rs

### Requirement: Light stays on the server
Block light SHALL be used by gameplay only. It MUST NOT be sent to clients or saved with chunks; clients light their own world.

#### Scenario: A torch lights a room
- **WHEN** a torch is placed
- **THEN** clients get the block update they always got and nothing about light

Evidence: crates/unastar/src/world/light/mod.rs
