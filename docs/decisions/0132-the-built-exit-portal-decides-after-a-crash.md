---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
---

# Let the exit portal that is built decide, when the record of the dragon fight and the chunks disagree

## Context and Problem Statement

A dragon's death changes blocks (the exit portal opens, a gateway and the egg appear) and the record of the fight (`TheEnd`: the dragon is dead, one
gateway less). The blocks are saved with their chunks, the record with the level data. An autosave writes the chunks first and the level data last
([decision 0073](0073-autosave-in-budgeted-passes.md)), so a crash can leave the two from different moments. Read naively, such a world gives a second
dragon, a second egg and 12,000 experience once more, or a fight that is won and an exit portal that stays shut.

## Decision Drivers

- One egg, one first reward and one dragon, whatever happens to the server.
- Nobody is locked in the End.
- A world of BDS goes on here, and one of ours there: no field of our own in the record.

## Considered Options

- The exit portal that is built decides
- The record decides
- Write the record and the chunks of the fight in one batch

## Decision Outcome

Chosen option: "The exit portal that is built decides", because it is in the same column as the egg, so these two are never from different moments, and
it needs neither a new field nor a new way to save. It is asked once after a start (`fight::settle`), with the gateways and dragons of the arena beside
it, whether or not the record knows of a portal:

- The portal is open and the record has the dragon alive, or knows of no fight: the fight is won. The record is brought up to date, the next gateway
  opens if it does not stand, there is no second egg, and the dragons that were loaded go.
- The portal is shut and a dragon is there that the record does not name: it came by an arrival or a respawn that was not recorded, and is the fight's.
- The portal is shut and the record, or a gateway it does not know, has the dragon dead: portal and gateways are written again. The egg comes with them only
  if the chunks still had the dragon of the first fight, or no portal at all, which shows that they had nothing of its death.

A save also copies the record in the tick that copies its last chunks, so that a save that comes to its end has both from one moment.

### Consequences

- Good, because the record may be older than the chunks by a whole pass, or newer after a failed write, and the fight goes on once.
- Bad, because the columns are not written at one moment either, and three windows stay:
  - The portal's column from before a respawn beside the new dragon's from after it: an open portal and a dragon that is nobody's. It cannot be told from
    one a command summoned. It pays 500 and opens nothing.
  - The portal's column from after a respawn, whose egg was taken, while neither the first gateway's nor the new dragon's column was written, and the
    record from before the first death: nothing shows that death, and the first reward can be had again. It needs a kill and a respawn within one pass.
  - A player who leaves is written at once: experience or an egg taken shortly before a crash is kept by them while the End goes back to before the death.
    That is so for everything a player takes. #205 narrows it: a leaver is then written in a pass's closing tick, with the chunks
    that gave or took something; a crash among those writes still splits them.
  #205 keeps the level data the last write of a pass, so it does not make the first two smaller.
- Bad, because a dragon a command summoned in the End is taken for the fight's after a start if the fight's own was out of the arena when the server stopped.
- Bad, because a player who builds or breaks blocks of the portal in creative can end a fight by it, at the next start only.
- Bad, because it guesses about the egg when the portal is shut and no dragon was loaded: it then gives none, rather than a second one.

### Confirmation

`an_open_portal_ends_a_fight_the_record_has_running` and `a_won_fight_whose_chunks_are_older_gets_its_portal_and_egg` in
`crates/unastar/src/entity/dragon/fight/tests.rs` rewrite the record of a stopped server and start it again,
as do `a_record_from_before_the_arrival_takes_over_what_is_built` and `a_respawned_dragon_the_record_does_not_know_is_the_fights`.

## Pros and Cons of the Options

### The record decides

- Good, because it is one place, and what BDS seems to do.
- Bad, because a record from before the death beside chunks from after it brings the dragon back over an open portal, with the first reward and the egg to
  be had again: a crash at the right moment is a farm.

### Write the record and the chunks of the fight in one batch

- Good, because the two could not differ.
- Bad, because the last chunks of a pass and the level data are written by different parts of the server with their own retries, and the blocks of the
  fight lie in several columns that may be written by an unload at any time.
