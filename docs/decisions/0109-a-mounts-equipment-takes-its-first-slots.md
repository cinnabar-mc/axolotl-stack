---
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
---

# A mount's equipment takes the first slots of its inventory, whatever its slots are numbered

## Context and Problem Statement

A mount's items are one row of slots: some are equipment (saddle, horse armour, carpet), the rest is the chest.
Horses, donkeys and camels number their equipment 0 and 1, and those numbers are also the inventory slots. The llama's
definition does not agree with itself if both are the same thing: its only equipment slot is number 1
(`minecraft:equippable`), its `minecraft:interact` rows put the carpet into inventory slot 0 and take it from there,
and its 16 slots leave 15 for the chest, which is what the strongest llama carries (3 a point of strength).

No capture shows a llama's open screen, so nothing tells directly where BDS keeps the carpet.

## Considered Options

- The number is the inventory slot: the carpet lies in slot 1, `equip_item_slot` "0" means "the first equipment slot",
  and the chest is slot 0 and slots 2 to 15.
- Equipment takes the first inventory slots in the order of its numbers: the carpet lies in slot 0, the chest is slots
  1 to 15, and the number only says which kind of slot the client shows.

## Decision Outcome

Chosen option: "equipment takes the first inventory slots", because it is the only reading under which every number in
the vanilla definition means what its published description says ("Inventory slots are denoted by positive numbers" for
`equip_item_slot`), and because a llama's chest then lies where a donkey's does, in slots 1 to 15.

### Consequences

- Good, because the other mounts do not change: their numbers and slots are equal either way.
- Good, because the items of a mount are still in one place, and no slot is both equipment and chest.
- Bad, because a client that names the carpet's slot 1 would reach the first chest slot instead. A carpet put there is an
  item in the chest: nothing is lost or doubled, but the llama does not wear it.
- Unmeasured: the slot BDS lists a carpet in. `minecraft:llama/equippable` says how to ask.

### Confirmation

`a_llama_carries_what_its_strength_allows` and `a_llama_wears_every_colour_of_carpet` in
`crates/unastar/src/entity/mob/tests/pack_animals.rs`, and `a_horses_slots_are_described_as_bds_does` in
`crates/unastar/src/entity/mob/mounts/screen.rs` for the numbers the client is told.
