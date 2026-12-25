---
status: proposed
date: 2026-12-25
decision-makers: [project owner (delegated)]
---

# Take old block and item names from dumps of the game's own upgrades

## Context and Problem Statement

BDS commands still take names and data values from before blocks and items were split up: `wool ["color"="red"]` places
red wool, `/give @s log 1 2` gives a birch log. The captured command enums list 59 such block names and 82 such item
names. The vanilla packs do not say what they stand for, and we have measured six. Where does the table come from?

## Considered Options

1. **By hand**, from the names, as the first version did for the colours, logs and planks.
2. **Measure each on BDS**: about 640 `/setblock` and 500 `/give` lines.
3. **Dumps of the game's upgrades**: `pmmp/BedrockData` (CC0, a submodule we already pin) keeps, for each version from
   1.16 to 1.21.60, the block and states BDS turned every 1.12 name and data value into, and the same for items.

## Decision Outcome

Chosen option: 3, checked against everything BDS answered us.

`crates/unastar-data/tools/extract_legacy_names.py` joins two versions of the dump on the 1.12 name and data value, which
says what an old name *with its old states* became, and writes `output/legacy_names.json`. It stops when a listed name has
no meaning, when a target is not in the native 1.26.51 palette or item list, or when it disagrees with the `/give` sweep (37
old names) or the recipe identities (83 data values). Commands read the one table through `command::legacy`.

### Consequences

- Good, because a rule written from the names is wrong: `tallgrass` is `short_grass`, not `tall_grass`.
- Good, because a new version of the dump is one run of the tool.
- Bad, because a dump can be odd: every version makes `spawn_egg` 130 an `axolotl_bucket`, which we keep until BDS is asked.
  Where the item dump skips a data value (`tallgrass` 1), the block dump fills it.
- Bad, because the states a name accepts are those of the last version that had it, and what BDS answers to a state or a
  data value that never existed is ours; both are in the rows' `provisional` until a session on BDS answers them.

### Confirmation

`legacy_names.rs` tests that every name the captured enums list has a meaning; `setblock.rs` resolves every old name in
every old state; `/give` is held to the sweep.
