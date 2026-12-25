---
status: proposed
date: 2026-12-25
decision-makers: [lane packs]
---

# Number the blocks of packs beside the vanilla palette, and keep what no pack defines

## Context and Problem Statement

A behaviour pack brings blocks with states of its own. unastar's block states are numbers of one palette, fixed when it is built:
collision, light, motion, fire and map colours are tables by that number, asked from many places that have no server at hand. Two
servers in one process, as in every test, may have different packs. And a saved world names blocks of packs that may be gone.

## Considered Options

- A palette for each server, and every table asked through it. Each of some hundred callers needs the server's registry, also in
  loops that run for every block of a chunk.
- One palette for the process, with the blocks of packs added at the start. Two servers with other packs disturb each other.
- One range of numbers for the process, behind the vanilla states, and the names and network numbers for each server.

For a saved block nobody defines: refuse the chunk, put another block there, or keep it.

## Decision Outcome

Chosen option: one range of numbers, names for each server, and an unknown block is kept.

- **Numbers.** `unastar_data::added` gives each state of a pack's block a number after the 22,091 vanilla ones, once. The tables answer
  for it when their own rows end, so a vanilla block costs what it did before. The same definition gets the same numbers; another one of the
  same name gets its own.
- **Names.** The block registry of a server knows only its own packs: commands, placing, `StartGame`, items.
- **Network numbers** are the hashes clients work out themselves. With `block_network_ids = "sequential"` they are places in a palette
  of the server's own: vanilla's is sorted by the 64-bit FNV-1 hash of the names, so a pack's block goes where its hash puts it. A server
  with such blocks makes that table once at its start; one without uses the ordinals as before.
- **Saved worlds** hold names and values. The reader makes a stand-in for each name outside `minecraft:`, numbered in a range of its own
  (100,000), because it does not know which packs a server has; `Chunk::define` puts the server's own
  block in its place. States the pack added since take their defaults. What stays a stand-in is solid, looks like `minecraft:unknown`, is
  written back as it was read, holds a piston and leaves its item when it is broken. Blocks in motion, falling blocks and structures
  are read the same way.
- **Numbers are never saved.** A stored stack gets its block from its name.

### Consequences

- Good, because without packs nothing changes, neither data nor speed.
- Good, because a world can lose a pack and get it back.
- Bad, because the added states of all servers of a process share 43,000 numbers, and all stand-ins 100,000; none is given back until it ends.
- Bad, because with sequential numbers the place of a pack's block is concluded from vanilla's order, not measured (session K1).

### Confirmation

`crates/unastar/src/registry/addons/tests.rs` (`a_packs_block_is_told_placed_and_dropped`,
`a_saved_block_outlives_its_pack_and_takes_new_states`), `crates/unastar-data/src/added.rs`
(`network_numbers_are_the_hashes_bds_1_26_51_has`).
