# Proposal: block light

## Why

The server knew sky light only. Torches did not stop monsters spawning, crops grew in the dark, and
brightness near a light at night was wrong.

Prior work: `refs/pr/71` (never merged) lit whole columns as they loaded; nothing in
`docs/solutions` or `docs/decisions` covers light. `docs/research/mob-runtime-constants.md` has the
monster spawn rule; `docs/research/2026-10-24-data-driven-world.md` lists the expected crop and
grass rules as not confirmed.

## What Changes

- `unastar_data::light`: measured emission and dampening of every block state, from protocolgen's
  native table at build time.
- `world::light`: block light worked out when read, stored, and kept right from a log of writes in
  each chunk (decision 0076).
- Readers: natural spawning, the native spawn check, daylight burning, `behavior.flee_sun`, crop
  growth and grass spreading.

## Capabilities

### New Capabilities

- `block-light`: what a read of block light may rely on and what it costs.

## Impact

- Crates: `unastar-data`, `unastar`.
- Out of scope: sky light spreading sideways, weather darkening, the `is_brightness` filter and the
  enderman (another change), ice and snow melting, mushrooms spreading, sending light to clients.

### Parity rows

- systems `world.lighting`, `world.random_ticks`, `mobs.natural_spawning`: stay `partial`, without
  the block light gap.
- blocks: wheat, carrots, potatoes, beetroot, `grass_block`: stay `partial`; light becomes a
  provisional value.
- entities: every `*/spawn_rules` and `*/behavior.flee_sun` row that named sky light only.
