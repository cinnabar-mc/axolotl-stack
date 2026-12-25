---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
supersedes:
---

# Keep villages in the records of BDS too, beside what their villagers carry

## Context and Problem Statement

Decisions 0103 and 0129 build a village from its villagers' claims and let them carry what it thinks of
players, because the records BDS keeps of a village were not known. Three recorded sessions now show them
(`measured/technical/village_records.json`), and the Minecraft Wiki their keys and tag types. A world of
BDS opened here lost its villages' memory, and one of ours had no villages for BDS.

## Considered Options

1. **Both:** read and write BDS's records, and leave the villagers their own tags.
2. **BDS's records only.**
3. **Read BDS's records once** and go on with the villagers' tags.

## Decision Outcome

Option 1. Each dimension keeps the saved villages (`mob::village::saved`). A dweller that looks around
updates its entry, as the ticks in BDS's records show BDS's do. Who unloads stays in the record, who dies or
moves away is struck out, and with its last dweller the record is deleted: there are never more than there
are villagers.

- A villager that BDS saved has none of our tags and takes its places and its village's memory from the
  records. One we saved has them itself: its tags are copied with its chunk, so they are never of
  another moment than the villager, and they name players whose unique id was never seen.
- A record of BDS is changed field by field in the tag types it has. The types and keys come from a public
  description, so a wrong one there only touches villages founded here.
- A village one of whose records cannot be read is neither used, written nor deleted.

### Consequences

- Good: villages, their owners' beds and job sites and the standings pass both ways between BDS and us.
- Good: golems and cats that are not loaded still count when their village comes back.
- Bad: a villager's places are saved twice.
- Every dweller also names its village in its own record (`DwellingUniqueID`). Without it BDS 1.26.51 took over a
  village of ours and handed its beds out anew, forgot all job sites and deleted a second one with a single bed;
  with it both stayed as they were (`tools/bds-sweep/village_world.py`, patched copies).
- Raids are not part of it: how BDS saves one is not known.
