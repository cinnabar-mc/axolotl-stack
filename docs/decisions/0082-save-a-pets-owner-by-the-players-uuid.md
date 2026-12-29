---
status: proposed
date: 2026-12-24
decision-makers: [project owner]
---

# Save a pet's owner by the player's UUID, beside BDS's owner id

## Context and Problem Statement

A tamed mob belongs to one player, also after that player left and the server restarted. Bedrock's
actor records name the owner in `OwnerNew` (Minecraft Wiki, Bedrock level format): a Long with the
player's actor unique id. In BDS that id is part of the saved player record
([0038](0038-store-players-as-bds-player-records.md)). unastar does not write those records yet: it
gives a player a new actor id in every session and knows the player by UUID. What does a saved pet
carry?

## Decision Drivers

- A pet must find its owner again after a restart, and must never obey somebody else.
- Actor records are Bedrock's, so worlds can move between BDS and unastar.
- Decision 0038 will give players a lasting actor id. This must not get in its way.

## Considered Options

1. Write the session's actor id in `OwnerNew`.
2. Derive a Long from the UUID and write it in `OwnerNew`.
3. Write the UUID in a tag of our own, `OwnerUUID`, and leave `OwnerNew` to ids that mean something.
4. Give players a lasting actor id now.

## Decision Outcome

Chosen option: 3. `OwnerUUID` is a String with the owner's UUID. `OwnerNew` is -1 for a pet tamed
here. A pet from a BDS world has an `OwnerNew` that belongs to no player unastar knows: it stays
tamed, obeys nobody, and is saved with the same id, so it is still its owner's pet back on BDS. A
record with a damaged `OwnerUUID` is refused, and refused records are kept unchanged.

Option 1 gives the pet to whoever gets that number next. Option 2 is stable, but BDS would read an id
no player has, and the link could not be told from a real one later. Option 4 is decision 0038, which
waits for a capture of a signed-in player's record.

**Since 2026-12-25** players have a lasting id, the `UniqueID` their scores are saved under, and `OwnerNew` of a pet
tamed here is its owner's. `OwnerUUID` is still written beside it. A pet is found again by the account in
`OwnerUUID`, and without that tag, which BDS drops, by `OwnerNew`. Only the server hands these ids out.

### Consequences

- Good, because a pet is bound to an identity that lasts, and a BDS pet survives a visit here.
- Bad, because a pet of a player whom only BDS knows obeys nobody here until that player's record is taken over
  (openspec change `players-of-bds`).

### Confirmation

`mob/tests/pets.rs`: `a_saved_pet_keeps_its_owner_collar_and_pose` and
`a_bds_pet_keeps_its_owner_id_and_a_damaged_owner_is_refused` and `a_pet_knows_its_owner_by_the_id_bds_keeps`.
