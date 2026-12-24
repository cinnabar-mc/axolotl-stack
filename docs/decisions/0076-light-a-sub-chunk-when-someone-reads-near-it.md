---
status: proposed
date: 2026-12-24
decision-makers: [project owner (delegated)]
---

# Light a sub-chunk when someone reads near it, and follow writes from a log

## Context and Problem Statement

Spawn checks, brightness tests and crops need the block light at a position, and the server had
none. Clients light their own world, so only gameplay reads it, and only in the chunks around
players that tick. Blocks change all over the loaded world: single torches, explosions, `/fill`
of 32,768 blocks, columns loading and unloading. When is block light worked out, and where is it
kept?

## Decision Drivers

- A read answers for the blocks as they are now, also right after a write in the same tick.
- An idle tick does no light work, and a large write does not stall the tick.
- Readers hold `&World`; there is no single place all block writes go through but the chunk.
- An incremental update must equal a full recompute.

## Considered Options

1. **Light every column when it loads** and relight after the tick's writes in one system (our
   unmerged branch of 2026-11-04).
2. **Store nothing:** search outwards from the position on every read.
3. **Light a sub-chunk the first time somebody reads near it**, store it, and let the next read
   follow what changed since from a log each chunk keeps.

## Decision Outcome

Chosen option: 3 (`world::light`). A read settles everything within 14 blocks, the furthest light
reaches, and nothing else:

- it drops the light of columns that left or were replaced, with what they gave their neighbours;
- it follows the logged cells: put out what they lit, brightest first, then spread again;
- it lights the sub-chunks not lit yet, 27 at most.

A write only logs its cell, and only if the cell's emission or dampening changed. The log holds
4,096 cells, a sub-chunk's worth. Past that, or when a whole section is replaced, it starts over
under a new id, and the next read lights the column's sub-chunks again instead of following each
cell. The light is one resource behind a lock, a nibble per cell, allocated where light reached.

### Consequences

- Good, because loaded chunks nobody reads the light of cost nothing, and an idle tick visits no
  cells.
- Good, because a read is right in the same tick as the write, with no ordering between systems.
- Good, because the cost is bounded and counted (`LightField::cells_visited`): a torch in open air
  visits 2,626 cells when placed and 3,304 when removed.
- Bad, because the read after a change pays for it: a spawn check in a tick can carry the flood of
  an explosion before it. A read first follows every logged write in
  the nine columns around it, at any height, so the bound is what those writes can reach, not 27 sub-chunks: one
  20 x 384 x 1 fill of glowstone cost 405,120 visits in a reviewer's port.
- Bad, because a read takes a lock and looks at up to nine columns even when nothing changed.
- Bad, because light from an unloaded chunk goes out until it loads again. Ticking chunks have
  loaded neighbours, so gameplay should not see it. What BDS does there is not measured.

### Confirmation

`world/light/tests.rs`: `following_changes_equals_recomputing` compares thousands of random writes,
loads and unloads with a separate full recompute; `a_change_visits_only_the_cells_it_reaches`,
`a_large_fill_is_paid_by_the_read_and_bounded` and `an_idle_tick_visits_no_cells` count the work.
`cargo run --release -p unastar --example light_bench` times it.

## Pros and Cons of the Options

### Light every column when it loads

- Good, because every read is one lookup.
- Bad, because a player joining lights hundreds of columns, their deep lava included, most of which
  no gameplay reads.
- Bad, because a read between a write and the system is stale.

### Store nothing

- Good, because there is no state to keep right.
- Bad, because every read near an emitter searches up to 3,303 cells, and mobs and spawn attempts
  read every tick.

## More Information

How light spreads and which light crops and grass need are not measured on BDS 1.26.51; the
`provisional` lists of `world.lighting` and `world.random_ticks` in `docs/parity/systems.toml` name
each value. Contract: `openspec/specs/block-light/spec.md`.
