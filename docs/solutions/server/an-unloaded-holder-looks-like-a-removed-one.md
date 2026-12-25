---
title: An unloaded holder looks like a removed one, so a lead has to wait and look
area: server
tags: [leads, persistence, chunks, unloading, unique-id]
date: 2026-12-24
origin: PR "feat(entities): leads, leash knots and name tags"
status: current
---

## Context
A mob on a lead names another actor: a knot on a fence, or another mob. Both ends are saved, each with the
chunk it stands in, and the two chunks load and unload at different times.

## What we learned
Unloading a chunk despawns its actors with the same call that `/kill` and natural despawning use. From the
mob's side, "my holder's entity is gone" therefore says nothing about why. Dropping the lead then would take
every animal off its fence whenever a player walks away along the chunk border.

Keep the id the holder is stored under (`UniqueID`) next to its entity from the moment the mob is tied. When
the entity goes, keep the relation and look the id up again now and then. The holder is really gone only when
every chunk it could be in is loaded, *with* its stored actors restored (`PendingActorRestore` absent), and
nobody has the id. One path then covers reloads, unloads and removals.

A holder that is never stored (a player) must not wait: nothing will ever come back under its id. Saving the
player's id anyway is useful: the record loads, finds nobody, and the lead drops instead of vanishing. Keep
that id in the relation too, from the moment of tying: the last save of a stopping server runs after its
players were despawned and before another tick, so asking the player's entity for it then gives 0.

Test it with the holder's chunk taken out of the `ChunkManager`; a test world with everything loaded only
shows the "gone" half. The holders are looked for at multiples of 20 ticks, and the tick a test starts at
depends on how long its world took to load: tick until the lead is off, never a fixed number of ticks, or the
player picks the dropped lead up in some runs.

## Where it lives
- `crates/unastar/src/entity/mob/leash/mod.rs`: `find_holders`, `surroundings_loaded`
- `crates/unastar/src/entity/mob/tests/leads.rs`: `a_lead_waits_for_an_unloaded_knot_and_breaks_when_it_is_gone`
