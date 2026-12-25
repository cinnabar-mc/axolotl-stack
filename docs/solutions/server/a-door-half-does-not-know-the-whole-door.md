---
title: A door half does not know whether the door is open, nor which side its hinge is on
area: server
tags: [door, collision, block-state, pathfinding, redstone]
date: 2026-12-24
origin: PR "fix(unastar): doors collide as a whole and zombies need sight to hit"
status: current
---

## Context
Clicking a door open let nobody through at head height: players were corrected back and mobs found no
path. The shape table was right for all 704 door states, and the stored blocks matched BDS.

## What we learned
BDS 1.26.51 splits a door's state over its halves: `open_bit` counts on the lower half, `door_hinge_bit`
on the upper one, and the other copies go stale. Clicks and redstone write only the lower half; a door
closed by a click can keep an upper half stored open. A collision shape looked up by one half's own
state is therefore wrong: the upper half of an opened door stays a closed panel, and the lower half of
a door hinged on the other side opens to the wrong side.

Writing both halves would fix collision and break the stored blocks, which captures compare. Pair the
halves when collision is read instead. Do not add that to `connected_state`: block updates write its
result to the world, so a neighbour's change would store the paired bits.

Tests that build a door with the same bits in both halves (as `/setblock` leaves it) cannot see this.
Build it as a click leaves it.

## Where it lives
- `crates/unastar/src/registry/collision.rs`: `collision_state` (read), `connected_state` (stored)
- `crates/unastar/src/entity/player_life/tests/doors.rs`, `crates/unastar/src/entity/mob/tests/doors.rs`
