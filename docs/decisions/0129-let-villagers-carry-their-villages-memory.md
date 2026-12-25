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
| Exists | From the first bed claimed with 34 blocks (53 up or down) between its border and every other village's, to the last claim. 65 x 25 x 65 blocks around that bed, grown by just enough for each further place within 33 (52) of its border (BDS takes in one 33 outside; where it stops is being measured), at most 257 wide (the limit is ours). A bed in between belongs to no village |
| Members | Villagers whose bed is there or, without a bed, that stand there; golems the village made. A component with hooks, so a member that dies, unloads or turns into something else is out at once. Only an unloaded golem stays counted, by its unique id |
| Counted | One census a village every 100 ticks, two villages a tick: beds with room above them, whether it may have a golem. A bed counts for one village. It reads the index of decision 0103, not the world |
| Remembered | At most 32 players a village, from -30 to 30. One villager saves the list, the one that has been loaded longest; when it leaves, the next one does. When two memories meet, the one that changed more often wins, player by player |

### Consequences

- Good, because there is nothing to repair or clean up: no claims, no village.
- Good, because the save format gains two tags on villagers and nothing else.
- Bad, because a village that is only partly loaded is smaller for that time, and may be two.
- Good, because a blow changes the record of one villager, not of all of them.
- Bad, because a part of a village that is loaded without the villager that saved the list knows nobody
  until that one is loaded too.
- Bad, because the memory dies with the last villager. That may even be what BDS does; it is not known.
- Two halves of a village that both change while the other is unloaded lose the smaller number of
  changes. A player gains at most the pardon of a few blows by it.
- BDS's village records are still neither read nor written. A world BDS saved starts without a memory.

### Confirmation

`crates/unastar/src/entity/mob/tests/village_life.rs`:
`a_village_lives_as_long_as_somebody_claims_a_place_in_it` (nothing is left),
`a_village_remembers_a_player_over_a_reload`, `an_unloaded_golem_still_counts`; the unit tests of `mob/village/settlement.rs` and
`standing.rs` hold the bounds and the limits.

## More Information

Bounds: the Minecraft Wiki and the `village_bounding_boxes` pack. The values of standings, and that
they are Bedrock's at all, rest on older public tables and on two published components that mention them
(`dweller` `first_founding_reward`, `behavior.defend_village_target`).
