---
title: An actor can vanish inside the hit that hurts it
area: server
tags: [combat, vehicles, projectiles, panic, review]
date: 2026-12-24
origin: review of the boats and minecarts (#172)
status: current
---

## Context
A mob that dies stays in the world for its death animation, so everything that acts on a target
after `hurt_mob` (a tipped arrow's effect, Fire Aspect, knockback, loot) could count on the
entity being there. A boat or minecart has no death: the hit that breaks it despawns it before
`hurt_mob` returns. An arrow of slowness on a boat then reached `effects::give`, whose
`world.entity_mut` panics on a missing entity. Any player could stop the server that way.

## What we learned
- `World::get` and `get_mut` answer `None` for a missing entity, `entity`, `entity_mut` and
  `query.get().unwrap()` panic. Searching the callers of the hurt function for the second kind
  finds every such place.
- The damage a vehicle takes is reported as 0, so whatever asks for damage first (Flame, Fire
  Aspect, Piercing) is safe by itself. What acts whether it hurt or not (effects) is not.
- Fixing the shared entry points (`effects::affects`, `fire::ignite`) is better than fixing the
  callers: the next caller gets it too.

## How to apply
Before a function that is called in the middle of other systems despawns its argument, read every
caller to its end. Guard the shared functions they call next, and test each path with an actor
that breaks at the first hit (`nothing_follows_a_hit_that_broke_a_vehicle`).
