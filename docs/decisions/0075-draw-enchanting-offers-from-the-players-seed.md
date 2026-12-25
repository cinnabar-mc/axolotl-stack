---
# MADR 4 — https://adr.github.io/madr/
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
supersedes:
---

# Draw enchanting offers from the player's saved seed with the game's generator

## Context and Problem Statement

The enchanting table's three offers look random, but BDS sends the same ones for the same player, item and
bookshelves until the player enchants something, and sends the player an enchanting seed in `StartGame`. Random
enchanting for loot and mob gear already lives in `unastar_rules::enchanting`, drawn with whatever generator
the caller has.

## Considered Options

- Roll offers at random and remember them per player and item.
- Draw them from the player's seed with the one selection we have, made exact.
- Draw them from the seed with a second, table-only copy of the selection.

## Decision Outcome

Chosen option: "from the seed, with the one selection". Seeding the game's 32-bit generator with the player's
seed and taking one output per draw (modulo the bound, or scaled by 2^-32) gives all 50 offer packets of two
captured players, and 61 distinct states of four, with their costs, enchantments and names.

- `select_enchantments` takes any `RngCore` and draws that way for every caller. Loot and mob gear keep their
  distribution; only the outcome of a given test seed changes.
- The seed is saved with the player, sent in `StartGame`, and replaced after an enchant.
- The offers sent are kept, with the stack they were for. An enchant names one of them, so the player gets what
  it was shown, and an ID that was not offered for that stack is refused.

### Consequences

- Good, because offers can be compared with BDS packet for packet.
- Good, because leaving and rejoining does not reroll them.
- Bad, because a client that knows the algorithm can work out its next offers, as on BDS.

### Confirmation

`offers_match_the_bds_captures_exactly` and `enchanting_table_answers_like_bds`.
