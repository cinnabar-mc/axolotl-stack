---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
---

# Take over a BDS player's record once, by an id that is proven

## Context and Problem Statement

A world BDS made has the records of its players. BDS finds them by the client's self-signed id, which any client can send for any
other. Our players are kept in a database of their own, so a takeover is two writes. Whose is a record, and how does it stay one?

## Considered Options

Whose it is:

- By the self-signed id always, as BDS does
- By an id of the proven account with `online_mode`, by the self-signed id without
- By the display name

How it stays one:

- Leave BDS's record where it is
- Set it aside in the world, byte for byte, after ours is saved
- Delete it

## Decision Outcome

By the proven account with `online_mode`, and set aside after ours is saved.

- The self-signed id would hand an inventory to whoever knows it. A name is a claim (0112).
- Left in place, the record gives the same items out again as soon as the world is opened by BDS. Deleted, a fault of ours would
  be the end of it.
- Rights are never taken over: they belong to `permissions.json` (0112).

A player whose record is refused (an item nobody registers, a damaged record) joins without it and has a record of ours
from then on. BDS's is still theirs: it was never given out, so taking it over at a later join doubles nothing. That
happens once it can be read and the player has nothing in any slot here: inventory, armour, off hand, ender chest,
cursor and crafting grid. Somebody who has anything keeps what they earned here, and the log says how to get the other.

### Consequences

- Good: no item twice, and no record lost at any stop.
- Bad: until we write BDS's form, a world that goes back to BDS has its players without their things. They are set aside in it.
- Bad: with `online_mode`, a record that has a self-signed id alone is not taken over. Whether signed-in players have such
  records is not known yet.

### Confirmation

The tests named in `openspec/changes/players-of-bds/tasks.md`, 1.5 and 1.6.
