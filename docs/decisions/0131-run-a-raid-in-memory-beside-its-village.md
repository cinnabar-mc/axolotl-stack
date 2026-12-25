---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
supersedes:
---

# Run a raid in memory beside its village, with ordinary mobs as raiders

## Context and Problem Statement

A raid needs a village, waves of mobs, a bar and an end. The vanilla pack says what makes a mob a
raider (`minecraft:spawn_for_raid`) and when a player's Bad Omen turns, but not which mobs come, when,
or when the raid is over. Where does a raid live, and who knows about it?

## Decision Drivers

- One raid a village, bounded in size and time, whatever players do.
- The village of decision 0129 lasts only while its villagers are loaded.
- A raid must not be lost with a restart, nor leave raiders behind that never despawn.

## Considered Options

1. **A raid is a small state machine in a resource**, tied to a village's id. Its raiders carry a marker.
2. **A raid is part of the village**, in the same struct.
3. **A raid is an entity** with components, like a boss.

## Decision Outcome

Option 1. A raid is stepped once a tick and reads its village by id: when the village is gone or empty,
the raid is lost. Raiders are spawned with the pack's own events, so everything they do is their
definition's; the marker answers `is_raider` and counts who is left. The bar is sent under each viewer's
own actor id, because a raid is no actor.

### Consequences

- Good, because the village knows nothing of raids, and a raid leaves nothing behind.
- Good, because each limit is one constant: 7 waves, 14 raiders at a time, 48,000 ticks, 64 raids.
- Good, because a raid is small enough to save whole with the level data, in the same autosave pass as its
  raiders. While its village is not loaded it stands still, and it goes on with the village that lies there
  afterwards: a village has no name that outlives it (decision 0129).
- Bad, because the record (`unastar_raids`) is ours. BDS keeps raids in its village records, whose form nobody
  measured, so a world moved between the two loses its raids.
- A raider that is unloaded still counts, by its unique id, until it is back or the raid is over.

### Confirmation

`crates/unastar/src/entity/mob/tests/raids.rs`: `a_village_that_beats_every_wave_has_a_hero`,
`a_raid_ends_with_the_village_or_with_its_time`, `bad_omen_brings_a_raid_to_a_village`.

## More Information

The waves, times and distances are the Minecraft Wiki's for Bedrock ("Raid" and its tutorial); its two
tables agree once a ridden ravager is counted as one raider. No raid of BDS is captured.
