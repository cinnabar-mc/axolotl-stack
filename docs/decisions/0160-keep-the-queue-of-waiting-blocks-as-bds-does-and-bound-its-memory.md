---
status: proposed
date: 2026-12-25
decision-makers: [project owner (asked for it), lane w10-tick-queue]
supersedes: 0151 (its order of waits that end in one tick only)
---

# Keep the queue of waiting blocks as BDS keeps it, and pack what is over a million waits

## Context and Problem Statement

BDS 1.26.51 works off 100 scheduled ticks of blocks a tick in each chunk ([measured](../research/block-event-queue.md)). A machine that asks for more builds a
backlog, for good and over restarts, and contraptions rest on it: what waits behind the backlog is late. Ours did all that was due at once, in four queues, and forgot
second requests. How do we have the mechanic without BDS's cost, 2 MB of record for 20,000 waits and no end to it?

## Considered Options

- Keep doing everything at once
- BDS's heap, as long as memory lasts
- BDS's heap up to a length, and beyond it no more requests
- BDS's heap up to a length, and beyond it the same waits packed, with a bound in bytes

## Decision Outcome

Chosen option: the last, in every protection tier. The bound of 100 is a rule of the game, not a glitch. The memory is a limit of ours, and no setting opens it.

| Waits | What is kept | What is exact |
|---|---|---|
| the first 1,000,000 of a server, and the first 4,096 of each chunk in any case | BDS's heap, 8 bytes each (`chunk_work/queue.rs`) | everything: which, when, and the order among those of one tick |
| further ones | for each tick the list of places, sorted, with how often each is there; a list that was there before costs 4 bytes | which and when, a hundred a tick. Those of one tick come in the order of their places, not of BDS's heap |
| over 4 MB packed in a chunk or 64 MB in a dimension | nothing: the request is dropped until some are done | one line in the log |

- **No deduplication of waits.** The owner's proposal dropped later requests of the same place. That would shorten the backlog, which is the mechanic. Equal *lists* are kept once instead.
- **No step costs more for a longer queue** but for the logarithm of the heap. Lists are read through a cursor, a few bytes a wait.
- **Saving.** BDS's record 0x33 (fire: 0x3a) gets the first 32,768 waits, in the order of the heap's array, so a world goes on in either server as if it had not stopped. The rest goes into a record of
  ours, which carries a mark of the two records beside it: when BDS wrote those since, ours is void. The lists are shared with the save, and the record is made where the chunk is written, not in the tick.
- **A chunk that is away** keeps its waits in memory up to 131,072 for all such chunks together. Those of further ones go on from the record.
- A wait belongs to a type of block. If another stands there it takes its place and does nothing.

### Consequences

- Good, because an hour of a machine that asks for 5,000 waits a tick (360 million) takes 8 MB and 0.36 MB packed.
- Good, because a flood of water, sand or coral is spread over ticks as on BDS, and needs no limits of its own: that of scaffolding is gone.
- Good, because the order of waits that end in one tick, which 0151 took for "the older first", is BDS's for any number of them.
- Bad, because a request that never repeats is packed badly: a chunk asked for random places fills its 4 MB in a few seconds, and then loses requests that BDS would keep.
- Bad, because after a save the next change copies the chunk's list once, up to 8 MB.
- Lamps that go out, observers, droppers, crafters and copper bulbs wait in the same list on BDS. Ours keep time in the circuit and are not late behind a backlog yet.

### Confirmation

`chunk_work/queue/tests.rs` replays the recordings, block by block, and BDS's own saved list; `chunk_work/tests/crowded.rs` does so in a live world; `an_hour_of_a_machine` measures the memory.
