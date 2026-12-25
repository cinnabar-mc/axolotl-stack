---
status: proposed
date: 2026-12-25
decision-makers: [Jviguy]
---

# Search for structures and biomes on a thread of its own

## Context and Problem Statement

`/locate` and explorer maps (eyes of ender and dolphins later) ask for the nearest structure or biome. The answer follows
from the seed without generating a chunk, but it can take thousands of noise samples and assembled starts: too much for
a tick. Where does such a search run, and which place does it name?

## Considered Options

- **A. One thread for all searches, one after the other, with an answer in a later tick.**
- **B. On the generation pool, between chunks.**
- **C. In the tick, a slice of rings each time.**

## Decision Outcome

Chosen option: **A**. A search samples biomes, and Java's biome lookup starts from the last answer its thread gave: where
two biomes are equally near, that answer decides. On a pool thread a search would therefore change the terrain that thread
generates next, and the world would depend on who used `/locate`. One thread also bounds the cost to one core, however
many ask. `crates/unastar/src/world/search.rs` admits one search a player and 32 in all; each has a limit of rings and of
starts, and stops when its player leaves. Flat and void worlds are searched at once, in the tick.

The nearest start by distance is named. Java names the first one it meets in the rings of its spacing, and what BDS does
past its first candidate is not measured, so the plain meaning of "nearest" stands until a capture shows otherwise.

### Consequences

- Good, because no tick and no chunk waits for a search, and terrain does not depend on one.
- Good, because everything that needs a place has one call: `search::nearest_structure`.
- Bad, because searches wait for each other: a long one holds up all that come after it.
- Bad, because a command answers after it has returned. `answer_late` sends the answer to the request that asked; a
  command block or `/execute` chain cannot use its success.

### Confirmation

`a_player_has_one_search_and_the_server_a_limited_number` and
`a_search_ends_with_its_player_and_one_that_panics_ends_alone` hold the limits;
`a_search_leaves_no_starts_behind_but_the_one_it_found` keeps the generator's cache small.

## Pros and Cons of the Options

- **B**: no new thread and more searches at a time, but the lookup's memory would have to be cleared around each one, and
  chunks for players would wait behind them.
- **C**: the answer could stay in the command's own call only for near places, and one assembled start alone can take
  longer than a slice should.
