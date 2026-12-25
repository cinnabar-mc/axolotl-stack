---
status: proposed
date: 2026-12-24
decision-makers: [project owner (delegated)]
---

# Spawn actors without a living body the way projectiles are spawned

## Context and Problem Statement

The area effect cloud, the firework rocket and the thrown eye of ender are neither living mobs nor
`minecraft:projectile`s. The server refused to spawn them, and it also refused every projectile
whose `AddActor` had not been captured, because it did not know the attributes to send. How are
actors without health spawned, shown to players and ended?

## Decision Drivers

- They must look to clients as BDS 1.26.51 sends them, and reuse the replication that is replayed
  against BDS (cadence, spawn state, removal).
- No mob system may pick them up: AI, physics, damage, saving, spawn caps.
- Few edits in files that many lanes share.

## Considered Options

1. **The projectile path.** Mark them as projectiles in their archetype; systems of their own move
   and end them.
2. **By hand, like items, experience orbs and falling blocks:** a bundle and a broadcast each.
3. **As mobs, like primed TNT,** taking the parts of a mob off again after the spawn (our unmerged
   branch of 2026-11-04).

## Decision Outcome

Chosen option: 1. `MobArchetype::projectile` is also true for the actors in `FREE_ACTORS`. They get
an archetype from their definition, the actor data of a non-living actor, no body, no brain and no
saved form. `tick_projectiles` skips them, since they have no `minecraft:projectile`;
`entity::projectile::{cloud, firework, eye}` run them.

An archetype on this path needs no captured `AddActor`: without one it has no attributes. All eleven
BDS was seen to spawn have none: the eight with a retained capture, which
`no_projectile_bds_spawned_has_attributes` checks, and the pearl, the lingering potion and the
cloud of the throwables capture. Living actors
still need their observation.

### Consequences

- Good, because clouds, rockets and eyes are replicated by the code that already matches BDS, and
  `/summon`, `/kill` and selectors work on them.
- Good, because a new projectile (a fireball, spit) only needs its features implemented.
- Bad, because the field name `projectile` now also covers a cloud, which does not fly.
- Bad, because the actor data of an actor nobody captured (the eye, the breeze's wind charge) is
  the common base. A row BDS adds for such an actor is missing until it is captured; the parity
  rows say so.
- They are not saved. A cloud or rocket in flight is gone after a restart, as thrown items are.

### Confirmation

`item_use/thrown_tests/` compares the `AddActor` of the pearl, the lingering potion, its cloud, the
wind charge and the rocket with BDS 1.26.51's.

## Pros and Cons of the Options

### By hand

- Bad, because each would need its own viewer tracking and movement packets, and would miss the
  definition's components.

### As mobs

- Bad, because every system added for mobs has to be kept off them, and a cloud unloaded with its
  chunk would come back as a mob that never ends.
