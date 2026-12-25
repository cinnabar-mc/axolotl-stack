---
status: accepted
date: 2026-12-25
decision-makers: [coordinator, lane w7-bedrock-overworld]
---

# Raise a generator's version when the border of old and new chunks would show

## Context and Problem Statement

[0154](0154-let-a-world-say-which-generator-made-it.md) lets a world go on with the generator version it began with. Yet mends of
the Bedrock-style Overworld reach new chunks of existing worlds without a new version: snow and icebergs before, now the depth of
sandstone and badlands bands and the shape of trees. Which changes may do that, and which need a version?

## Considered Options

- **A new version for every change of the output.** Nothing ever changes in an old world, and every mend needs the old code beside it.
- **A new version only when the border would show or something would be cut in two that players use.**
- No versions for mends at all.

## Decision Outcome

Chosen option: the second, because old code is only worth its keep where a player would see or lose something.

| Change | New version? | Why |
| --- | --- | --- |
| Blocks under the surface that move no cave, ore or structure: how deep sandstone and badlands bands go | no | nothing shows from above; a tunnel through the border sees one kind of rock end |
| Shape, number and place of plants and trees | no | the ground is the same. A new chunk works out its neighbours' trees anew, so a tree rooted beyond the border can stand there half: a few leaves or logs, once along the old edge |
| Height of the ground, caves, where biomes lie, seeds of the random | yes | cliffs, cut tunnels, every feature elsewhere |
| Structures and ravines: which there are, where, of what pieces | yes | they span chunks and would be cut, and maps and `/locate` would point at what an old chunk does not have |
| Anything that stands on the surface and is wider than a tree: icebergs, pillars | yes | a straight cut in the open |

A change that fits two rows takes the stricter one. A new version counts for new worlds only.

### Consequences

- Good, because most mends reach every world, and the old code kept is that of seeds, terrain and structures.
- Bad, because icebergs, the pillars of eroded badlands, snow, camps and two biomes of 2026-12-25 came to old worlds before this rule,
  as 0154 says. By this rule icebergs, pillars, camps and the biomes would have needed a version. They stay as they are: a second change
  back would make a second border. So at the edge of old chunks an iceberg or a pillar can be cut, and snow can end in a line.
- Bad, because a tree on an old border can be cut.

### Confirmation

A review asks of every change to a golden of `crates/unastar/tests/fixtures/worldgen_output_hash*.json` which row of the table it is.
Versions live in `crates/unastar/src/world/made_by.rs`.
