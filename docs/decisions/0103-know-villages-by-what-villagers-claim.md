---
status: proposed
date: 2026-12-24
decision-makers: [project owner]
supersedes:
---

# Know a village by the beds, job sites and bells its villagers claim

## Context and Problem Statement

A villager looks for a bed, a block to work at and a bell. Which block that is decides its trade, when
it can restock and where it sleeps. Two villagers never share a bed or a job site. How does the server
find these places, who remembers which villager holds which, and what is saved?

BDS keeps villages as records of their own in the world, beside the mobs. Their layout is documented
only in parts, and no villager, village or trade of BDS is captured here.

## Decision Drivers

- 100 villagers near a player must stay cheap: no scan of the world, and a bound on every search.
- Any way a block changes (a player, a piston, `/fill`, an explosion) must count at once.
- A claim must never outlive its villager, or the bed is lost to everyone.
- A world BDS saved must load, with its villagers' trades.

## Considered Options

1. **An index of blocks, with claims on the villagers.** The places are read from a column's blocks the
   first time a villager looks near it, and follow its block changes from then on.
2. **A village object** with its members, places, bounds and reputation, saved as BDS does.
3. **Scan the blocks around each villager** whenever it looks.

## Decision Outcome

Option 1. The blocks are the only truth about places, and the villager the only truth about its claims.

| | |
| --- | --- |
| Index | Per loaded column, in memory only. At most 8 columns are read a tick for the whole server; a search that needs more asks again 5 ticks later. A section is read only when its palette lists such a block. At most 256 places a column. A server without villagers reads nothing |
| Looking | Each villager every 60 to 100 ticks (the packs' `dweller`), at most 8 villagers a tick |
| Claims | A component of the villager. Who holds a place follows from it by component hooks, so a villager that dies, turns into something else or is unloaded gives its places up |
| Order | Bed, then job site, then bell. A job site takes a bed first |
| Saved | The claims with the villager, under tags of our own (`UnastarBed`, `UnastarJobSite`, `UnastarBell`). That BDS ignores tags it does not know is assumed, not tested. BDS's village records are neither read nor written |
| Trades | With the villager, under the tags BDS uses. A BDS villager loads with its offers, tier and profession and looks for its places again |

Three things follow from the packs' data and need no rule of ours: the hours (`scheduler`), restocking
twice a day (arriving at work adds `trade_resupply` once, and the other parts of the day take it away),
and which events change a profession.

### Consequences

- Good, because nothing can disagree: there is no list of claims to repair after a crash.
- Good, because a dimension with a world of its own (decision 0102) gets an index of its own.
- Bad, because a villager in an unloaded chunk holds nothing: another one can take its bed, and it looks
  for a new one when it is back.
- Bad, because a village has no bounds, reputation or size yet. Raids, golems made by villagers and
  breeding need them. They can be derived from the claims, or option 2 can be built on this index.
- Not known: how BDS shares places between villagers, and in which order it looks.

### Confirmation

`crates/unastar/src/entity/mob/tests/villager.rs`: `beds_and_job_sites_have_one_owner`,
`points_are_read_over_ticks_and_then_follow_the_blocks`, `a_crowd_does_not_look_around_in_one_tick`,
`a_saved_villager_keeps_its_trades_and_its_places`.

## More Information

The list of job sites is the Minecraft Wiki's account of Bedrock. How far a villager looks, that a job
needs a bed, and that a village deals out every place one of its villagers ever had in reach are BDS
1.26.51's (`measured/technical/village_reach.json`, `village_pool.json`). What BDS should be asked is
in the gaps of the rows `minecraft:villager_v2/dweller` and `mobs.villages`.
