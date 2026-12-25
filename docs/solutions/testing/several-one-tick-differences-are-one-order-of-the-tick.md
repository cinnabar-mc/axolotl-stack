---
title: Several one-tick differences are one order of the tick; look for it before adding a delay
area: testing
tags: [bds, capture, timing, tick order, addactor, removeactor, creeper, slime, skeleton, newborn]
date: 2026-12-25
origin: audit of the verified rows, fix/audit-differences
status: current
---

## Context

Five tests accepted a tick of difference from their BDS recording, each with a comment of its own ("open gap", "one
batch late"). They had three causes, none of them a wait:

- **Clients hear of actors a tick late.** BDS announces and removes actors at the start of a tick, before anything
  moves, and an actor has no tick of its own in the tick it was made in. That was the creeper's removal, the bottle's
  orbs, the wind charge at the feet and the skeleton's `disappeared` sound.
- **A path is followed before the goals think.** That was the creeper's first step.
- **Hoppers think after they move.** That was the slime's turn after a landing.

## What we learned

- A constant with "one tick later still" in its comment (the skeleton's first shot) or a `- 1` that makes up for our
  order (the slime's hop delay) is the same fault seen from the other side. With the order right both went away.
- Tell two orders apart by something both snapshots show. A slime that hops off in the middle of a turn would turn on
  the tick it leaves the ground if it thought first; in 11 of 11 hops it did not.
- Keep what is measured from the `AddActor` as it is: move the whole birth, not single packets. Timings counted from an
  actor's announcement (a hit, `reappeared`, a pearl's landing) then stay right.
- In a test, an actor spawned between two ticks is announced in the next one. One made *by* a tick, as by a click, is
  announced one tick later: tick once more before looking for its `AddActor`, and once more for a `RemoveActor`.

## Where it lives

`crates/unastar/src/entity/births.rs`, `crates/unastar/src/entity/mob/ai/mod.rs` (`think`, `tick_hopper_ai`),
`crates/unastar/src/server/game/mod.rs` (the schedule).
