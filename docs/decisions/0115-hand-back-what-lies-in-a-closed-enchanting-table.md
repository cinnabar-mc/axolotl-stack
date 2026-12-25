---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
---

# Hand back what lies in an enchanting table when its window closes, although BDS kept the sword

## Context and Problem Statement

The rule is to copy BDS exactly, quirks included. The enchanting sweep of #171 closed the window with a diamond sword in the
table: the sword was gone from the inventory, and its slot stayed taken for the 54 windows that followed (`closed` in
`crates/unastar/src/server/game/inventory/stations/testdata/bds-enchanting-requests.json`). It is one session of one scripted
client. Whether the lapis stays too, and whether the sword comes back when the player leaves or the table breaks, was not seen.

## Considered Options

- Copy it: the item stays in the slot
- Hand both items back, and list the difference
- Copy it behind a switch that is off

## Decision Outcome

Chosen option: hand both items back and list the difference. Copying it needs the parts nobody has seen: without knowing when
the item returns, our copy would be a way to lose a sword for good. A switch would need the same facts.

This is not a general licence to be kinder than BDS. It holds until a sweep shows what happens to the item afterwards; then the
rule of copying BDS decides again.

### Consequences

- Good, because no item can be lost through a rule we guessed.
- Bad, because a client that leaves an item in the table sees another inventory than on BDS.

### Confirmation

The row `crafting.enchanting` in `docs/parity/systems.toml` stays `partial` with the difference in its `gaps`.

## Since then

2026-12-25: the sweeps of the crafting grids and of trades (`technical/crafts.json`, `trade_left.json`) showed what happens: the
items stay in their slots, unseen, through distance, the trader's death and the player's own with `keepInventory`, and are taken
back when such a screen is opened again. The sword of the enchanting table fits that. So the rule of copying BDS decides again:
every station keeps what lies in it, and only leaving the world gives it back. That the other stations do so on BDS, and what
BDS does when the player leaves, is not measured (`provisional` in `player.inventory` and `crafting.enchanting`).
