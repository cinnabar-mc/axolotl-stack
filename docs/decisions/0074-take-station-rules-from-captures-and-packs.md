---
# MADR 4 — https://adr.github.io/madr/
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
supersedes:
---

# Take station rules from captures and packs, and name the values that are ours

## Context and Problem Statement

BDS ships no data for what an anvil, grindstone or enchanting table charges. An older branch of ours
(commit `8fa4416b6`) had these stations working, with wiki tables for repair materials, anvil prices, trim ids,
bookshelf positions and odds, and rated the result `verified`. Decision 0014 rules out wikis. What do we use
instead, and what do we do where nothing is measured?

## Considered Options

- Port the wiki tables and mark their rows as unverified.
- Leave out every rule no capture settles.
- Derive what captures and packs give, and fill a gap with a value only where the station cannot work
  without one, recorded as ours.

## Decision Outcome

Chosen option: "derive, and record what is ours", because the captures and packs turn out to cover most of it
and the few open numbers do not justify a station that does not work.

- **Prices** follow the selection weight already in `enchantments.json`: the captures fix weights 10, 5 and 2.
- **Repair materials** come from the packs' `minecraft:repairable`. Only spears have it, so the other tools and
  armour of a tier use their spear's material (captured for the iron pickaxe). Leather, chain, turtle shell,
  elytra, mace, shield and the rest have no known material and are not repaired by one.
- **Trims** come from the `TrimData` BDS sends every client.
- **Combining** adds the 5 % captured in the crafting grid.
- **Anvil wear** happens at the rate of the captures, 5 of 33 uses.
- `stations.json` lists under `unmeasured` each value no capture settles, and the parity rows repeat them as
  `provisional`, so those rows are not `verified`.

Items in a station stay in the player's UI container, where the client addresses them. The server works a
result out from those slots alone. They go back to the inventory when the window closes, the block goes or the
player dies or leaves. The old branch kept anvil items in the anvil after a close, on the strength of a run
nobody committed; we give them back until a committed capture shows otherwise.

### Consequences

- Good, because every number has a source or is on the list of what to measure next.
- Good, because an add-on item with `minecraft:repairable` works like a vanilla one.
- Bad, because an elytra or a shield cannot be repaired with a material until BDS is asked.
- Bad, because our estimates (wear, the 40-level limit, grindstone experience) may be off by a little.

### Confirmation

The replays in `crates/unastar/src/server/game/inventory/stations/tests/replay.rs` compare the captured values,
including the wear rate, which is recounted from the captures.
