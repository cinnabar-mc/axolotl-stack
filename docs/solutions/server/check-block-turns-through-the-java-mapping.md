---
title: Check how Bedrock block states turn against Java, through the block mapping
area: server
tags: [structures, block-states, rotation, mirror, oracle, nbt]
date: 2026-12-25
status: current
---

## Context
`/structure load` turns and mirrors its box. No capture turns a block that has a direction, and Bedrock names directions
in a dozen encodings (`direction` alone has two).

## What we learned
- There is an oracle in the repository. `unastar_noise` has Java's own `rotate_state` and `mirror_state`, and
  `JAVA_TO_BEDROCK` maps every Java state. Turn the Java state, map it, and compare with the mapped state turned here:
  29,671 states times each turn. A 90-line Python copy of the table, run on `java_data/*.json`, found the errors in a second.
- Doors and small dripleaves name the side a quarter turn away from the one they face. A rotation cannot show that; only a
  mirror does. `trapdoor` `direction` is east, west, south, north; every other `direction` is south, west, north, east.
- Some differences are the mapping's: it has one coral fan, one pumpkin and fewer mushroom caps. The test names them.
- A text in NBT has two limits: `zuri_nbt` refuses to write more than 32,767 bytes, so the block actor is not saved, and the
  level record writer panics over 65,535. Bound what a client sends in bytes, not in characters.

## How to apply
Before measuring a directional rule, look for a Java rule and a mapping to compare with, and test mirrors as well as turns.
`crates/unastar/src/command/exec/structure/turn.rs` (`states_turn_as_java_turns_them`) is the pattern.
