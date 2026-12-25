---
title: Read an item's NBT from its drop when a capture never resends it
area: testing
tags: [captures, inventory, nbt, evidence]
date: 2026-12-24
origin: feat/workstations
status: current
---

# Read an item's NBT from its drop when a capture never resends it

BDS answers an item stack request with amounts, stack IDs, the custom name and the wear of each slot, not
with the item. A capture cut down to requests and responses therefore says nothing about the NBT a station
writes, and an old lane marked four stations `verified` on such captures.

The scenarios dropped every result with `/kill` to follow. The `AddItemActor` of that drop carries the whole
item, NBT included: `RepairCost: 0` after a grindstone, `Trim {Material, Pattern}`, the enchantments an anvil
merged. Keep `AddItemActor` when cutting a capture, and end a scripted craft with a drop.

The same packets also settled a number nobody had looked for: the same anvil work paid with a book instead of a
sword cost 3 levels instead of 5, so books charge half.

Two checks that cost a minute and saved a wrong claim:

- Re-implement the rule outside the server (about 60 lines of Python for the enchanting offers) and run it over
  every captured packet before porting code that claims to match them.
- For each "measured" sentence in old code, name the committed file and line that shows it. Four of the old
  branch's had none.
