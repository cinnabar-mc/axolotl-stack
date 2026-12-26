---
status: proposed
date: 2026-12-25
decision-makers: [project owner (delegated)]
---

# Upgrade old worlds with the public schemas, and keep the blocks nobody knows

## Context and Problem Statement

A world keeps each chunk as the version that last saved it did. A BDS 1.26.51 world can hold chunks of any version since 1.0
where nobody was since. Until now an old name failed its column, and so did a block of a newer game
([0039](0039-fail-the-column-on-damaged-sub-chunks.md)). Where does the table of changes come from, and what becomes of a
name that is in none?

## Considered Options

1. Our own table (`output/legacy_names.json`, [0126](0126-take-old-names-from-dumps-of-the-game-upgrades.md)). It has only the names commands take, and knows no versions.
2. pmmp's BedrockBlockUpgradeSchema and BedrockItemUpgradeSchema (CC0-1.0): one step a version, 1.9 to today.
3. CloudburstMC's BlockStateUpdater: code for the JVM.

For a name nobody knows: fail the column, load it as air, or load `minecraft:unknown` and keep what it was.

## Decision Outcome

Chosen: option 2, up to its step for 1.26.70 (1.26.50 until 2026-12-26), and `minecraft:unknown` that keeps name, states (or data value) and version. A block of an old
add-on is kept the same way.

- `tools/extract_block_upgrades.py` writes both schemas into one file and takes 623,364 recorded states of every old palette
  (pmmp's BedrockBlockPaletteArchive, CC0-1.0) through it: every one ends in the palette of today, but for `disc_press`, which only
  1.26.60 had.
- The upgrade happens while a chunk is read and writes nothing.
- What the names do not say is done as BDS does it, measured with `tools/bds-sweep/old_chunks.py`: arms and corners are worked
  out, what a wall already says is kept and what it does not say (before 1.16) is worked out, a head is of the kind its block
  actor says, a data value a block never had is 0, a number no block had is air, and an item is that of its `Block`.
- A block at the border of a chunk waits for the next chunk. A note of ours is saved with the chunk until then.
  Only LevelDB worlds have it: a BlazeDB chunk whose neighbour is not loaded with it keeps the arms along that border unset
  until something beside them changes.
- Redstone dust, fire, chorus plants, scaffolding and repeaters have more states since 1.26.60. Theirs are worked out like
  those of fences.
- What we saved by number (the stacks of players, chunks from before 2026-11-11) has the numbers of 1.26.51:
  `output/old_block_numbers.json` says which states they are today. A stack is saved with the hash of its block now.
- Damage (an index past the palette, broken NBT) still fails the column, as 0039 says.

The column version stays 41 and the records 0x3f, 0x40 and 0x41 are not written. The same session gave BDS chunks like ours: it
kept every block, raised the version to 42 and added the records. Written by us they could only say something false about who
made the chunk, and the 41 tells our chunks from those of BDS (`has_version_of_bds`).

### Consequences

- Good, because a world loses nothing by being opened here, not even blocks of a newer game. `server/game/upgraded/tests.rs`
  loads, edits, saves and reloads chunks of nine kinds and compares them cell by cell: numbers, data values (section versions 8
  and 1), two of 1.18.30, blocks in water (made by the test and recorded from BDS), a newer game and an old add-on. Not in it:
  chunks of the Nether and the End, and old biomes and actors saved with their chunk (0x32) in a running server.
- Bad, because a new game version needs a new run of the tool.
- Bad, because a mistyped state is `minecraft:unknown` here, where BDS makes some state of the block of it and loses the rest.

### Confirmation

The tests named in the `world-storage` spec, and the check inside the tool.
