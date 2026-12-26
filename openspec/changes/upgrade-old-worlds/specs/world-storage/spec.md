## REMOVED Requirements

### Requirement: Unknown saved block states fail to load
**Reason**: A world that was opened in a newer game lost whole chunks from view for one block.
**Migration**: The requirement "Blocks nobody knows are kept" takes its place.

## ADDED Requirements

### Requirement: Blocks nobody knows are kept
A palette entry naming a `minecraft:` block or a set of states that is unknown, also after the upgrade of old names, SHALL load as `minecraft:unknown`. Its own name, states (or the data value it has in their place) and version MUST be written back when the column is saved, byte for byte, as long as the block stands. An entry that is not a palette entry at all MUST fail the column.

#### Scenario: A block of a newer game
- **WHEN** a column with an unknown block in both layers is loaded, another block of it changes, and it is saved and loaded again
- **THEN** both cells are `minecraft:unknown` in the world, and the saved record names what it named before

#### Scenario: The block is replaced
- **WHEN** such a block is replaced and the column saved
- **THEN** loading gives the new block

Evidence: crates/unastar/src/storage/leveldb_world.rs (test `unknown_blocks_are_saved_as_they_were`), crates/unastar/src/world/chunk/persistent.rs (test `unknown_or_mistyped_entries_are_kept`), crates/unastar-data/src/added.rs (`placeholder`)

### Requirement: Chunks of older games are upgraded while they are read
The LevelDB provider SHALL read chunks saved by Bedrock Edition 1.0 and later: the version under its old key, one biome a column, actors in one record, and blocks by number, by data value and by the names of any version, as the blocks of today. Reading MUST write nothing. A save MUST write today's records and delete the old ones in the same batch.

#### Scenario: A chunk from before 1.16.100
- **WHEN** a chunk whose version is under the old key is loaded
- **THEN** it is loaded and not generated, and the database is unchanged until the column is saved

#### Scenario: A chunk that is too old
- **WHEN** a chunk from before 1.0 is asked for
- **THEN** `load_column` returns `Err(StorageError::Deserialization(_))`, not `Ok(None)`

#### Scenario: Nothing is lost
- **WHEN** a chunk of any of these games is loaded into the running server, edited elsewhere, saved and loaded again
- **THEN** both block layers, the block actors and what actors carry are what was read, under the names of today

#### Scenario: Fences of an old chunk
- **WHEN** two neighbouring chunks saved with the names of 1.18.30 are loaded
- **THEN** their fences, panes, stairs, walls and heads have the states BDS 1.26.51 gives them

Evidence: crates/unastar/src/storage/leveldb_world.rs (tests `a_chunk_from_before_1_16_100_is_read_and_moved`, `an_old_chunk_that_cannot_be_read_is_not_missing`), crates/unastar/src/server/game/upgraded/tests.rs (`old_chunks_become_what_bds_makes_of_them`, `every_kind_of_saved_chunk_is_saved_as_it_was_read`), crates/unastar-data/src/block_upgrade.rs (test `old_states_become_those_the_recorded_palettes_have`)
