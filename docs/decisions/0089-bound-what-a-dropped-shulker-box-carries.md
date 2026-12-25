---
status: proposed
date: 2026-12-24
decision-makers: [storage blocks lane]
supersedes:
---

# Bound what a dropped shulker box carries, and spill the rest

## Context and Problem Statement

A broken shulker box is one item that holds its 27 stacks in its user data, and everyone who sees the
item or a window with it is sent all of it. A normal box is a few kilobytes, but one written book can
hold about 100 KiB, so a box of them passes 2 MiB, and a chest of such boxes cannot be sent at all.
Should this server limit what one item carries? BDS's own limit, if it has one, is not measured.

## Considered Options

- Keep everything, whatever its size
- Refuse large items in the box's window
- Drop a box with what fits and let the rest fall beside it

## Decision Outcome

Chosen option: "drop a box with what fits and let the rest fall beside it", at 256 KiB, because nothing
is lost or refused, and a player without a box of long books never meets the limit.

A creative client can also make an item up in its inventory. There the bound is 64 KiB (what one full
book needs), and it holds only for items the player does not have yet: a box with 27 long books from a
world BDS saved can be moved, copied and placed at any size. The bound is not in the check every item
from a client passes, where moving such a box would fail, nor where a box is placed, where it would lose
its contents. A survival client cannot make items at all.

### Consequences

- Good, because the limit sits in one place, where the item is made (`containers/shulker.rs`).
- Bad, because it departs from BDS in a rare case: a box of long books does not break into one item.
- When BDS is measured, its limit replaces ours.

### Confirmation

`containers/tests/shulker.rs::a_box_too_big_for_one_item_spills_the_rest` and
`a_creative_client_cannot_make_a_huge_box_but_can_move_one`.
