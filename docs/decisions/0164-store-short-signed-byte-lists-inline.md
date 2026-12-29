---
status: proposed
date: 2026-12-28
decision-makers: [project owner]
---

# Store short signed byte lists inline

## Context and Problem Statement

A sub-chunk answer can carry two heightmaps of 16 rows each. Each row has a length on the wire.
Cloning a pair of maps backed by vectors allocates 32 times.

## Considered Options

- Keep the generated vectors and allocate each row.
- Use fixed arrays and reject rows of other lengths.
- Keep 16 signed bytes inline and allocate for longer lists.

## Decision Outcome

Generate the same small vector type for owned and borrowed packets. It holds a full terrain row
inline and preserves the wire length and existing checks for longer lists.

### Consequences

- Unastar builds both maps without heap allocations. The first payload clone also shares ownership
  set up by the encoding worker.
- The row occupies more space in the packet. Rust callers passing a vector need `.into()`.
