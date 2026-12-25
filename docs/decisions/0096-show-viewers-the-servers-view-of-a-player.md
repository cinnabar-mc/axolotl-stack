---
status: proposed
date: 2026-12-24
decision-makers: [project owner]
supersedes:
---

# Show viewers the server's view of a player, not its client's

## Context and Problem Statement

Other players see what a player holds, wears and looks like. A client reports all three: it sends
`MobEquipment` with an item when its selection or the held stack changes, and `PlayerSkin` with a
whole skin. Which of them does the server pass on to the players around it?

What BDS 1.26.51 does is only half known. In both relay captures (`protocol/relay`, `relay-first`)
a `/replaceitem` into the held slot of a second player sent the first player no `MobEquipment`. That
second player was a scripted client that sends neither inputs nor `MobEquipment`, so BDS may show
viewers what the client reports, or may have skipped a player without inputs. No capture has a client
selecting an item in front of another player, or changing its skin.

## Decision Drivers

- The server is authoritative; a hostile client must not show others an item it does not have, or
  hide the weapon it is about to use.
- A broken skin or a large item can crash or stall the clients that receive it.
- With an ordinary client the viewers should see what they see on BDS.

## Considered Options

1. **The server's inventory, compared once a tick.** Viewers get a packet when what the server has in
   the player's hands or armour looks different from what they were last sent. Skins are checked and
   rewritten before they are kept and sent.
2. **Relay the client's `MobEquipment`** when its item matches the server's.
3. **Send nothing for changes the client did not report**, as the relay captures show.

## Decision Outcome

Chosen option: 1, because it cannot show an item the player does not have, needs one packet a tick
however often a client scrolls, and covers changes no client packet announces (a stack used up, a
broken tool, a command).

### Consequences

- Good, because the item in a client's `MobEquipment` is never looked at: only its slot is.
- Good, because a flood of selections or armour swaps costs viewers one packet of each kind a tick.
- Bad, because a client that sends no `MobEquipment` is shown with an item BDS may not show. An
  ordinary client reports the change itself, so its viewers see the same on both.
- Item data over 2 KiB (written books, filled shulker boxes) is left out of what viewers get, which
  BDS is not known to do.

### Confirmation

`crates/unastar/src/entity/player_life/tests/appearance.rs`: a client that names another item than it
holds, a client that scrolls 61 times in a tick, bulky items, broken skins and a flood of skins.

## More Information

To settle the open half, capture two clients with inputs on BDS: one selects a hotbar slot, has its
held item replaced by `/replaceitem` with and without sending `MobEquipment`, uses up a stack and
puts on armour, while the other records.
