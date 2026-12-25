---
status: proposed
date: 2026-12-25
decision-makers: [Jviguy]
---

# Draw maps on the server, from the native colours of blocks

## Context and Problem Statement

A map shows the world in the colours of its blocks. The protocol lets a client send pixels it knows
(`MapInfoRequest`) and name the id of a locked copy (`MapCreateLockedCopy`). Who draws a map, and where do the
colours come from? No capture shows BDS drawing or sending one.

## Considered Options

- **A. The server draws every pixel; colours from the native block table and the vanilla packs.**
- **B. The server draws; colours from a table of another server project or the wiki.**
- **C. The server stores what holders send.**

## Decision Outcome

Chosen option: **A**, because a client's pixels cannot be checked for less than drawing them again, and the colours
exist as data: `mapColor` of the native BDS 1.26.51 block table, `minecraft:map_color` of the 98 data-driven blocks,
`minecraft:map_tints` of the pack's biomes, the pack's colour maps at a biome's climate, and the native
`mapWaterColor`. `crates/unastar-data/build/map_colors.rs` joins them at build time; nothing derived from the packs is
committed.

### Consequences

- Good, because a new vanilla version brings its colours along, and a missing one fails the build.
- Good, because a client can add nothing to a map others see.
- Bad, because drawing costs the server time. It has a budget for all maps held (32,768 blocks looked at in a tick),
  so in a crowd of holders each map fills more slowly.
- Bad, because terrain a holder's client knows but the server has unloaded stays blank.
- A map is a record of its own, so every save of a player or a chunk writes the maps without a record first: a crash
  leaves no item whose map is gone. A leave or an unload waits for that write.
- Not data, and to be measured: which blocks take which biome colour
  (`crates/unastar-data/data/overrides/map_tints.json`), the shades for slopes and water depth, and a log's colours.

### Confirmation

`only_a_map_the_player_has_in_view_is_answered` sends forged pixels; `every_block_a_map_should_show_has_a_colour`
checks the table. A BDS recording of one held map settles the shades (parity row `player.maps`).

## Pros and Cons of the Options

- **B**: such tables exist and are close, but they are hand-made for older versions, and rule 3 wants data from BDS.
- **C**: no drawing cost, but one modified client could paint anything on a map a whole server looks at.
