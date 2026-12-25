---
status: proposed
date: 2026-12-25
decision-makers: [protocol lane]
supersedes:
---

# Draw lodestone numbers at random until the world records hold the list

## Context and Problem Statement

A lodestone compass names its lodestone by a number, and the client asks the server where the lodestone
with that number is. BDS counts the numbers up and keeps the list, with the last number, in the world's
own records. unastar's world records were being reworked for the autosave (#145) while lodestones were
built, so the list is not kept there yet. How are lodestones numbered until it is?

## Decision Drivers

- A compass must never come to point at another lodestone than the one it was used on
  ([decision 0013](0013-copy-bds-behaviour-exactly.md) wants BDS's behaviour, not a new failure).
- Lodestones in a world BDS saved keep the numbers their compasses have.

## Considered Options

- Count up from the highest number seen
- Draw the numbers at random from a range BDS does not reach
- Wait with lodestones until the world records can hold the list

## Decision Outcome

Chosen option: "draw the numbers at random from a range BDS does not reach" (2^30 and up), because after
a restart a lodestone is unknown until its chunk is loaded: counting on would give its number away. The
number is in the lodestone's block actor, where BDS has it too.

### Consequences

- Good, because no two lodestones share a number, also across restarts.
- Neutral, because the numbers are no protection: those of a world BDS saved count from 1, and a client can
  ask for any. So the position of a lodestone is told only to a player with its compass, in the inventory
  or the open container, or one that asked for the number when it had the compass. Every other number is
  answered as if there were no such lodestone.
- Bad, because the numbers differ from the ones BDS would give.
- Bad, because after a restart a compass points nowhere until its lodestone's chunk was loaded once. That
  is the parity gap of the two `PositionTrackingDB` packets, and counting like BDS can replace this once
  the list is saved.

### Confirmation

`crates/unastar/src/server/game/lodestone/tests.rs`
(`numbers_are_drawn_above_those_of_bds_and_kept`, `a_loaded_chunk_brings_its_lodestones_back`,
`only_a_player_with_its_compass_is_told_where_a_lodestone_is`).
