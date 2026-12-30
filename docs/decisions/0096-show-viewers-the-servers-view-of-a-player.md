---
status: accepted
date: 2026-12-24
decision-makers: [project owner]
supersedes:
---

# Show viewers the server's view of a player, when its client reports a change

## Context and Problem Statement

Other players see what a player holds, wears and looks like. A client reports two of the three: it sends
`MobEquipment` with an item when it selects a slot or what it holds changes, and `PlayerSkin` with a
whole skin. It has no packet for its armour. What does the server pass on, and when?

BDS 1.26.51 is half known. In both relay captures (`protocol/relay`, `relay-first`) `/replaceitem`
changes the held item of a second player, whose client sends no `MobEquipment`, and the first player is
sent none either. For a mob, the capture of `/replaceitem` on a cow shows the armour announced at once.
No capture has a client reporting its hand, a player's armour or off hand changing, or a `PlayerSkin`.

## Decision Drivers

- Copy BDS where a capture shows it.
- A hostile client must not show others an item it does not have.
- A broken or costly skin must neither stall the server nor break the clients that receive it.
- Every skin a player may join with must be allowed as a change, or an honest player's skin vanishes.

## Considered Options

For equipment:

1. **The server's item, on the client's report.** Off hand and armour from the server's inventory.
2. **The server's inventory, compared once a tick**, whoever changed it.
3. **Relay the client's `MobEquipment`** when its item matches the server's.

For skins: check them on the game loop, in the connection task, or on a thread of their own.

## Decision Outcome

Equipment, option 1. It gives what the captures show, and with an ordinary client, which reports every
change of its hand, it shows the same as option 2.

| Change | Viewers are told |
| --- | --- |
| A slot is selected, or the client reports what it holds | yes: the item the server has there, once a tick |
| The held item is changed by a command, a signed book or a plugin, and the client reports nothing | no, as BDS; a new viewer sees the current item in `AddPlayer` (ours) |
| The off hand or armour changes, by anyone | yes, when it changed (ours; BDS does so for a mob's armour) |

A skin passes one check for a login and for a change (`roster::checked`), with the login validator's
rules and limits of ours: 2 MiB on the wire, images at most 4,096 a side, 65,536 values in a geometry that
nests at most 64 deep. Under decision 0078 (PR #139) a login has a batch of 3.5 MiB with the skin base64
twice in it, so at most 1.97 MiB of skin, and every size it admits passes. A login whose skin does not pass joins
looking plain grey; a change that does not pass is dropped without an answer, and the old skin stays. A packet over
2 MiB ends the connection, whatever it is (decision 0078).

The check can take a tenth of a second, so it never runs on the game loop: the connection task builds a
joining player's list entry, and one thread checks changes, one at a time for the whole server.

### What skins cost

A skin is copied for every receiver, because the session channel carries packets and a skin's images are
no shared bytes there (a chunk's data is). So skins go out one receiver after the other, from one queue
for the whole server, at 1 MiB a tick. A receiver whose connection has no room waits in it.

| | At most |
| --- | --- |
| The game loop | 1 MiB and one skin copied a tick, about 4 ms with the largest |
| The checking thread | one skin per player and turn, and one at a time: who has waited longest is next. The newest waits on its player, older ones are dropped, and what waits is gone when the player leaves |
| One player's changes | a turn is 10 seconds for every 64 KiB of the skin (320 for 2 MiB), 52 kbit/s to each other player |
| All changes | 20 MiB a second over all players |
| A join | player lists without skins over 128 KiB, which are plain there and follow from the queue: 12.5 MiB in one tick with 100 players |
| A late joiner | every online player's skin. Usual ones (16 to 64 KiB) make 2 to 6 MiB for 100 players; 100 of the largest a login brings make 197 MiB, 10 seconds |

Sharing the encoded bytes between receivers would be cheaper still. It needs skin images as shared bytes in
the generated protocol, or a channel that carries encoded packets; either touches every packet's path.

Since 2026-12-29 the outbound queue carries packets that are encoded once for several players, and those
whose turn comes in one tick share one copy of a skin. The limits above bound what goes out and stay.

### Consequences

- Good, because the item a client names is never looked at: only which slot it reports.
- Good, because a flood of selections, swaps or skins costs viewers a bounded number of packets.
- Bad, because a modified client can hide a held item by not reporting it, as on BDS.
- Item data over 2 KiB (written books, filled shulker boxes) is left out of what viewers get, which
  BDS is not known to do.

### Confirmation

`crates/unastar/src/entity/player_life/tests/appearance.rs`
(`a_held_item_the_client_does_not_report_is_not_shown_like_bds` reads both captures) and
`crates/unastar/src/server/game/roster/skin/check_tests.rs`.

## More Information

To settle the rest, capture two clients with inputs on BDS while one records: the other selects a slot,
has its held item replaced with and without reporting it, uses up a stack, puts on armour, fills its off
hand and changes its skin.
