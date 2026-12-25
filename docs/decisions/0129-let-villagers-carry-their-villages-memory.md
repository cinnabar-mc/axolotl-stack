---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
supersedes:
---

# Build a village from its villagers' claims, and let them carry its memory

## Context and Problem Statement

Decision 0103 leaves a village without bounds, population or reputation. Iron golems, children, defence
and raids need them. Where do they live, what do they cost, and what happens when chunks unload?

BDS keeps a record of each village in the world. Its layout is not public, and no village of BDS is
captured here. Public accounts agree on how the bounds grow and disagree on the rest.

## Decision Drivers

- No scan of all beds or villagers in a tick, whatever players build.
- Nothing may stay behind when a chunk unloads or a villager dies.
- What a village thinks of a player must survive a reload, or walking away pardons everything.
- No new kind of record in the world save while autosave (PR #145) is in review.

## Considered Options

1. **Derive the village from claims; the villagers carry its memory** in their own records.
2. **A record of our own for each village** in the world save.
3. **No village:** each villager keeps its own opinion of players, as in Java Edition.

## Decision Outcome

Option 1.

| | |
| --- | --- |
| Exists | From the first bed claimed away from every village to the last claim. 65 x 25 x 65 blocks around that bed, grown by just enough for each further place, at most 257 wide (the limit is ours) |
| Members | Villagers whose bed is there or, without a bed, that stand there; golems the village made. A component with hooks, so a member that dies, unloads or turns into something else is out at once |
| Counted | One census a village every 100 ticks, two villages a tick: beds with room above them, whether it may have a golem. It reads the index of decision 0103, not the world |
| Remembered | At most 32 players a village, from -30 to 30. Every villager saves the list. When two memories meet, the one that changed more often wins, player by player |

### Consequences

- Good, because there is nothing to repair or clean up: no claims, no village.
- Good, because the save format gains two tags on villagers and nothing else.
- Bad, because a village that is only partly loaded is smaller for that time, and may be two.
- Bad, because the memory dies with the last villager. That may even be what BDS does; it is not known.
- Two halves of a village that both change while the other is unloaded lose the smaller number of
  changes. A player gains at most the pardon of a few blows by it.
- BDS's village records are still neither read nor written. A world BDS saved starts without a memory.

### Confirmation

`crates/unastar/src/entity/mob/tests/village_life.rs`:
`a_village_lives_as_long_as_somebody_claims_a_place_in_it` (nothing is left),
`a_village_remembers_a_player_over_a_reload`; the unit tests of `mob/village/settlement.rs` and
`standing.rs` hold the bounds and the limits.

## More Information

Bounds: the Minecraft Wiki and the `village_bounding_boxes` pack. The values of standings, and that
they are Bedrock's at all, rest on older public tables and on two published components that mention them
(`dweller` `first_founding_reward`, `behavior.defend_village_target`).
