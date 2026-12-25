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
it needs neither a new field nor a new way to save. It is asked once after a start (`fight::settle`):

- The portal is open and the record has the dragon alive: the fight is won. The record is brought up to date, the next gateway opens, there is no second
  egg, and a dragon that was loaded goes.
- The record has the dragon dead and the portal is shut: portal and gateways are written again. The egg comes with them only if the chunks still had the
  dragon of the first fight, which shows that they had nothing of its death.

A save also copies the record in the tick that copies its last chunks, so that a save that comes to its end has both from one moment.

### Consequences

- Good, because every order of the writes ends in one dragon or an open portal, never in both and never in none.
- Bad, because a player who builds or breaks blocks of the portal in creative can end a fight by it, at the next start only.
- Bad, because it guesses about the egg when the portal is shut and no dragon was loaded: it then gives none, rather than a second one.

### Confirmation

`an_open_portal_ends_a_fight_the_record_has_running` and `a_won_fight_whose_chunks_are_older_gets_its_portal_and_egg` in
`crates/unastar/src/entity/dragon/fight/tests.rs` rewrite the record of a stopped server and start it again.

## Pros and Cons of the Options

### The record decides

- Good, because it is one place, and what BDS seems to do.
- Bad, because a record from before the death beside chunks from after it brings the dragon back over an open portal, with the first reward and the egg to
  be had again: a crash at the right moment is a farm.

### Write the record and the chunks of the fight in one batch

- Good, because the two could not differ.
- Bad, because the last chunks of a pass and the level data are written by different parts of the server with their own retries, and the blocks of the
  fight lie in several columns that may be written by an unload at any time.
