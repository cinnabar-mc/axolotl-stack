# Plan for batch 8

One page on how the change is built now. The measured order and the reasons are in
[design.md](design.md), the steps in [tasks.md](tasks.md). Both date from 2026-11-11; this page
says what has changed around them and answers what was asked since. Nothing here is built.

## What becomes one ordered queue

Routing only writes `(session, entity, packet)` to one log per dimension. One exclusive system
takes the log in two passes and calls one function per packet.

| Pass | Packets |
|---|---|
| Network pass, on arrival | commands, chat, swings, opening the inventory (all measured) |
| Player pass, per player, latest joiner first | each `PlayerAuthInput`; before it the attacks and air uses held for it |
| Where they apply today | every other kind, until a recording places it |

New since the design, and to be listed in tasks 3a to 3c:

- Between an input and what follows it: `pay_for_spins` (riptide), `count_sneak_ticks` (shield),
  `riding::requests::apply_requests`, `hear_drivers` and `dash_on_release`. They become steps of
  one player's input. The tick counts among them stay once a tick.
- Beside the commands: `apply_npc_inputs`.
- About 25 kinds that routing applies at once: forms, game mode, difficulty, permissions,
  abilities, command, structure and sign blocks, crafter slots, skins, maps, loading screens.
  They keep that place.

## What stays

Physics, entity logic, chunks and sending stay parallel. `announce_players` and
`answer_first_joins` stay systems. Chunk requests stay a system after the passes.

**Dimensions.** Each dimension is an ECS world of its own with its own schedule (decision 0102).
The passes run once in each, over its own log. The join order is one list for the server. A
player that changes dimension takes no held action along.

## Plugins

Events are pushed as packets apply, so a plugin sees them in that order. Today they are grouped
by domain. An attack's event comes when the attack resolves. Block intents are still committed
after dispatch, so a later packet of the same tick does not see them, as today.

## Pace of inputs, rights and rates

- **Pace.** `InputPace` is asked once for each input, inside its handler. An input over the pace
  still turns the head and sets the toggles, and still releases what was held for it: otherwise a
  lag spike would swallow hits. It adds no step and no breaking progress, as today.
- **Rates.** The limits stay where they are: 64 packets a session and tick, the guarded breaking
  budget, item cooldowns, the hurt window. At most 64 actions are held.
- **Rights.** A command is checked with the rights its player has when it runs. A held action is
  checked when it resolves: alive, in reach, the held slot, `pvp`, the game mode. Being held
  never saves a check.
- **A new risk.** The hurt window counts from the tick an attack *arrived*. A client that sends an
  attack every 10 ticks and no input would have all of them land in one tick, each outside the
  window of the last: a kill without a chance to react. What BDS does then is not measured. Step 1
  records it. If BDS allows it, a rule of ours resolves at most one held attack per victim and
  tick, listed as an exploit switched off by default (decision 0111).

## What proves the order

| Rule | Recording (`server/game/testdata/pvp-race-*.jsonl`) |
|---|---|
| An attack or air use waits for the next input | `queue`, `model`, `lag` |
| It sees the state from before that input | `sprint`, `crit`, `model-strict`, `reach-order` |
| Commands, chat and swings apply on arrival | `queue`, `pending` |
| The latest joiner goes first | `both-low`, `pairs-*` |
| One hit in a burst; the hurt window | `burst`, `window` |

They are replayed in `packet_order_replay.rs` (ignored today) and in two ignored tests of
`player_life/tests/pvp.rs`. Those tests decide whether `player.combat` closes.

## Steps

1. **Record first (needs BDS):** tasks 2.1 and 2.2, and the attacks without inputs above. The
   hotbar switch matters most: placed wrongly, it turns hits into misses.
2. **Handlers**, no behaviour change (3a, 3b, 3c).
3. **One dispatcher in today's order**, no behaviour change (4), with the benchmark again: its
   numbers are from before the dimensions.
4. **Switch to the passes** (5), with the replays on. Then close the change (6).

Steps 2 and 3 can land before the recordings. Step 4 cannot.

**Largest risk:** step 2 touches files of every lane, so nothing else should be open in
`server/game/{movement,blocks,commands,packets}.rs`, `inventory/`, `item_use/` and
`entity/mob/interaction/` while it is built.
