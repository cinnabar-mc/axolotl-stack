---
status: proposed
date: 2026-12-25
decision-makers: [project owner (delegated)]
---

# Keep a bundle's items in its own data and name its container by the stack ID

## Context and Problem Statement

A client works in a bundle through a container of its own: the item says which (`bundle_id`), and stack requests name that
container and a slot. Every other container here is a block, a mount or a player. A bundle lies in any slot, moves, is dyed,
drops, dies with its owner and lies in other bundles. Where do its items live, and what is its number?

## Considered Options

- The items in the bundle's user data; the number is the bundle's stack network ID, added when the item is sent
- The items in the user data; a number of its own, saved there too
- The items in a table of open bundles beside the inventories, the item only pointing into it

## Decision Outcome

Chosen option: "the items in the user data, named by the stack ID", because then everything that moves a stack already moves
what is in it, and no two bundles can share a number: the stack ID is unique on the server and new after a restart.

- The user data is the only place. A request works on a copy of the slots and writes it into the bundle before the bundle
  itself moves, and when it ends.
- A player's view (`ShownBundles`) holds which bundles its client was shown and the stack IDs inside. A request into a
  bundle that has changed since is refused, and the inside is sent again.
- A view is only as good as the stack IDs in it. A bundle that a request opened and that is out of reach afterwards (in
  another bundle, thrown) loses its view: equal data can come back with other stacks in it. An ID that two reachable stacks
  have opens neither.
- What is inside is not part of the item that is sent, so players nearby do not get it from a bundle that somebody holds or
  that lies on the ground. A block that shows an item (a shelf, a pot, an item frame) is sent as it is saved, with the
  bundle's whole data: whether BDS leaves the list out there is not known.
- Bounds of ours: 64 KiB of user data for a bundle, nesting by weight (16 deep) and by the depth limit of item NBT, 8
  bundles in a request, 1,024 shown to a player, 64 KiB of bundled items sent to a player in a tick.

### Consequences

- Good, because saving, dropping, dyeing, hoppers and death needed no change, and a crash cannot part a bundle from its items.
- Good, because a copy a creative player makes gets a number of its own.
- Bad, because each change writes the whole list again; the 64 KiB bound keeps that small.
- Bad, because BDS may number bundles in another way, and sends a newly given one without a number
  (`command/exec/testdata/bds-give.json`). Session I4 of [the backlog](../research/verification-backlog.md) asks.

### Confirmation

`containers/tests/bundles.rs::random_requests_keep_every_item` and the conservation driver, whose players fill, nest, dye,
throw and lose bundles.
