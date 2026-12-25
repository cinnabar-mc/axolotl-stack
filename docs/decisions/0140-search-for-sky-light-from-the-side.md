---
status: proposed
date: 2026-12-25
decision-makers: [project owner (delegated)]
---

# Search for sky light from the side when it is read, and store only how low each column is lit

## Context and Problem Statement

Sky light was read from the blocks straight above a position. Under a roof with open sides it was
0 by day, so monsters spawned on porches and under trees' edges, and crops beside a wall did not
grow. Block light is stored and followed ([0076](0076-light-a-sub-chunk-when-someone-reads-near-it.md)).
How should daylight that comes in from the side be worked out?

## Decision Drivers

- 100 players move: each loads some six chunks a second at a run, and most of what they load is
  never asked for its light, or only on its surface.
- A write high up changes the sky light of a whole column below it.
- A read answers for the blocks as they are now, for readers that hold `&World`.

## Considered Options

1. **Store it like block light:** a second field in which every cell its column lights is an emitter.
2. **Search on each read**, bounded by what is known of the columns around.
3. **Leave it out** and call the rows partial.

## Decision Outcome

Chosen option: 2 (`world::light::sky`). A read takes its own column's light. If that is less than
14 it searches outwards, nearest first, until nothing further away can be brighter. Two things make
most searches unnecessary: the lowest lit height of each column of a chunk, worked out again after
the chunk changed, tells how near the nearest daylight can be; and the answer for a position is kept
until one of the nine chunks around it changes.

### Consequences

- Good, because loading a chunk costs nothing, and a chunk whose light is read costs 256 short
  column walks and 512 bytes, not 4,096 cells and 2 KB for each surface sub-chunk.
- Good, because in a deep cave, where most spawn attempts are, a read compares at most 421 heights
  and searches no cell.
- Bad, because a first read in a wide space just below the surface can search up to some 4,000
  cells. By reasoning, not by a measurement: 1,000 mobs that each enter a new block there every ten
  ticks are 100 such reads a tick, a few milliseconds if the caves are ordinary ones of a few hundred
  cells. `WorldLight::cells_visited` counts them.
- Bad, because block light and sky light now work in two ways.

### Confirmation

`world/light/sky_tests.rs`: `reads_equal_the_light_worked_out_cell_by_cell` compares with a separate
flood over random blocks; `a_read_out_of_reach_or_known_searches_nothing` counts the work.

## Pros and Cons of the Options

### Store it like block light

- Good, because every later read is one lookup.
- Bad, because every surface sub-chunk somebody reads near floods 4,096 cells first, and each block
  set in the open puts out and lights again the column below it with its surroundings.

### Leave it out

- Bad, because it changes where monsters appear in every village and forest by day.

## More Information

That light loses at least one level a block is ours for both kinds; `docs/research/verification-backlog.md`
has the scene that would show it.
