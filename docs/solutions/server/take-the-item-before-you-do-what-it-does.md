---
title: Take the item before you do what it does, and look again when a choice is carried out later
area: server
tags: [items, duplication, mobs, containers, saving]
date: 2026-12-24
origin: item conservation audit
status: current
---

## Context
Reading unastar for ways to double or lose items (`docs/research/item-conservation-audit.md`) gave ten cases. Most of them
were one of four mistakes.

## What we learned
- **Effect first, payment second.** A potion hurt its drinker, the death dropped the inventory with the potion in it, and
  then the slot got its bottle. Anything that may kill a player, fire an event or change a block can change the slot the
  item came from. Take the item out first, then act; send the packets in the order BDS sends them all the same.
- **Chosen now, done later.** Mobs choose while the world cannot change and act once all have chosen. Two endermen took one
  block, and a mob killed in between took an item into its grave. What is done later has to look again: is the block still
  that block, is the mob alive.
- **A validator that does not ask whether the thing is there.** The slots a request may name came from the open window, the
  slots themselves from the block. With the chunk unloaded the request was valid and its commit was an `expect`. Resolve an
  address and its storage in one place.
- **Memory that is not saved.** A disc known only to a map, an item between two components, a record read before the last
  save. Count from what is saved, not from what the code holds, and these show up.

## How to apply
Run the random test after a change to items, containers, deaths or saving
(`cargo test -p unastar --lib conservation`), and teach it new kinds of blocks and actions:
`crates/unastar/src/server/game/conservation/driver.rs`.
