---
title: A run in the Nether or the End fails quietly in ways the Overworld never shows
area: tooling
tags: [bds, bds-sweep, dimensions, nether, end, portal, selector, capture]
date: 2026-12-25
origin: PR #168 (docs/research/dimensions-bds-1.26.51.md)
status: current
---

## Context

`tools/bds-sweep/dimensions.py` measures portals, travellers, the dragon fight and the rules of the
Nether and the End on plain BDS 1.26.51. Several first runs looked fine and measured nothing, or
the wrong thing; two wrong claims were pushed and taken back.

## What we learned

- **A selector with `r=` or `x,y,z` searches one dimension only**, the one the command runs in; a
  bare `@e[name=...]` searches all three. "Nothing found" after a trip mostly means the wrong
  dimension. Run it with `execute in <dimension>`, or select by name.
- **`summon`'s name does not stick to boats, minecarts, TNT and actors of a behaviour pack.** `@e[name=...]` never finds them, so
  the teleport into the portal silently moves nobody. Select those by type and place, or tag them there.
- **Portals of one run find each other.** BDS takes a portal within 128 blocks on x and on z of the ideal
  point, at any height. Cases 100 blocks apart in the Nether came out of their neighbour's portal;
  keep them 300 apart, or give each its own world.
- **Mobs left over in one dimension stop spawning in the others.** The spawn limit is one for the whole
  server: 224 husks in the Overworld, and nothing spawned in the Nether.
- **Hold two answers apart by what they say.** Console answers can lag behind the questions; a pattern as wide as `ERROR`
  takes the last one's. The distance in a `/locate` answer proved which question it belonged to.
- **`doMobSpawning false` before the island generates leaves the End without its crystals**, for good.
  Turn it off after the End's chunks are there.
- **Close every room in the Nether** (glass on all six sides, below too): lava runs in from the side minutes later.
- **A bubble column needs its soul sand placed after the water.** The other way round the water
  stays still water, and a run "proves" that columns do nothing.
- **An order a client did not understand looks like a client that did it and got no answer.** The client logs
  each order it parses: look every one up in its log (`CHECKED` in `dimensions.py`) before
  believing a "nothing happened".
- **A loading screen is reported only for a `ChangeDimension` that carries a loading screen id.** A
  respawn carries none, and BDS disconnects the player who reports one.
- **A dragon breaks what a player stands on**, other than bedrock, obsidian and end stone; and it is
  not there yet in the tick the player arrives, so poll for it.

## Where it lives

`tools/bds-sweep/dimensions.py` (`Session`, `where`, `lit`, `enter`), `crates/bds-sweep/src/dimension.rs`.
