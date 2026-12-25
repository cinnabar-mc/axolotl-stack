---
title: A timeline of packet names can settle a rule that the captured payloads leave open
area: testing
tags: [recipes, unlocks, capture, timeline, replay, bds]
date: 2026-12-24
origin: feat/recipe-unlocking
status: current
---

## Context

The command capture holds nine recipe unlock lists. "Unlock ingredients or the recipe's result"
explained all nine, but so did two looser readings: a result matched without its data value, and any
threshold from 3 to 12 occupied slots for the `PlayerHasManyItems` recipe.

## What we learned

- The `pick` and `pick-data` probes were recorded for something else and commit no `UnlockedRecipes`
  payload, only `timeline.json` (`[seq, ms, direction, packet]`). Their scripts say which item each
  request put into the inventory, so every request is a yes-or-no test of the rule: 45 usable steps.
- They decided both questions. A red bed after red wool brings no packet, so the data value counts.
  Nine stone stacks bring one packet (for stone) and a tenth stack another, so the threshold is ten.
- Absence is the stronger evidence. The lists show what a rule must produce; only steps without a
  packet show what it must not.
- Check that the totals close. `/recipe give @s *` lists what is still locked: 4112 unlockable
  recipes, less 20 initial and 3989 listed, leaves 103, the sum of the nine lists. Nothing else had
  been unlocked in the whole session.

## How to apply

Before asking for a new BDS run, search the other captures for the packet
(`rg -l UnlockedRecipesPacket crates/bds-extractor/captures`) and line their timelines up with the
script that made them (`tools/bds-sweep/protocol_probe.py`). Fit the rule offline against every step
first, then write the same steps as the replay test
(`crates/unastar/src/crafting/unlocks/tests.rs`). Leave out steps whose item is unknown, such as
drops picked up after a kill.
