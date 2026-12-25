---
status: proposed
date: 2026-12-25
decision-makers: [lane w7-match-1]
supersedes: 0051 (its chunk order only)
---

# Let each chunk finish its block work before the next one starts, in one order all kinds of work share

## Context and Problem Statement

BDS 1.26.51 goes through the chunks one after the other. In its turn a chunk does its random ticks, its scheduled
ticks and its block actors, then what the last circuit update decided
([measured](../research/block-work-order.md)). unastar ran each kind of work over the whole world, random ticks last.
Only the liquids knew an order of chunks, which they drew themselves
([0051](0051-tick-liquids-per-chunk-in-a-random-chunk-order.md)). So a machine across a chunk border, or two kinds of work
that meet in one tick, could end differently than on BDS.

## Considered Options

- Keep whole-world passes and only reorder them. Work in two chunks still interleaves by kind.
- One pass over the chunks with one order, each kind of work taking a chunk at a time.
- The same, on several threads. BDS's order between neighbours could not be kept.

## Decision Outcome

Chosen option: one pass over the chunks (`crates/unastar/src/server/game/chunk_work.rs`).

- **The order.** Around a player it is random and holds for 20 ticks, or until another set of chunks ticks. With ticking areas
  alone it goes by z, then x, but for one tick of every 20.
- **The time.** Each chunk has a clock that goes on when its turn comes. Every wait counts from the clock of the chunk it is in.
  That one rule gives the liquids' early crossings, and it holds for sand and scheduled ticks as well.
- **Waits that end in one chunk and tick** come in the order they began, whatever waits (`order_rest.json`).
- **Chunks that do not tick** do no such work. What is overdue comes in their first tick back, whether they stayed loaded or not.

It is built in steps. Random ticks, sand, scheduled ticks and liquids come first. Block actors, pistons and the circuit still
run over the whole world after them, and entities before them. Of 0051, the per-chunk queues and the order of ticks inside
a chunk stay.

### Consequences

- Good, because `chunks.json` and `chunks_player.json` are now compared, and later steps only move work into the pass.
- Good, because a quiet chunk costs a few map lookups a tick, and nothing is searched.
- Bad, because a wait saved with its chunk loses its place among others that end in the same tick.
- Bad, because waits in unloaded chunks stay in memory; 131,072 of each kind are kept, then further chunks forget theirs.

### Confirmation

`cargo test -p unastar --lib chunk_work` replays these recordings; the liquid sweeps keep their tests.
