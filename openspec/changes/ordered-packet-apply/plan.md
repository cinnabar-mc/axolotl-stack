# How the ordered packets are built

The measured order is in [design.md](design.md) and in
`docs/research/technical-bds-1.26.51.md`, "The order of one client's packets"; what is done and
what is left is in [tasks.md](tasks.md).

## One queue a player, one system

Routing puts what a player does into `PlayerPackets`, a component of the player: inputs, attacks,
uses, clicks, hotbar switches and picks. `packet_apply::apply_client_packets` is the only system
that applies them:

1. The players' commands and chat, then what works on an open window (stack requests, closing it,
   thrown stacks): all of it on arrival.
2. Player by player, the latest joiner first, the queue up to its last input. Each packet is handed
   to its domain, and the domain's function runs, before the next one's turn.
3. What was sent after the last input waits for the next.
4. Console lines and scheduled functions.

An attack must name the slot and the item that are held when its turn comes. A use and a click are
done with the slot they name, whatever is held. A placement is carried out once the plugins have
seen it, so its slot is kept until then.

Inputs of players with nothing waiting share one run of the movement system, so a tick in which
nobody acts costs what it did. In the worst case, a switch before every input, the movement system
runs once a player. `packet_order_bench` measures both; it has not been run yet.

## What stays as it was

- Physics, mobs, chunks and sending.
- About 25 kinds that routing answers at once: forms, game modes, permissions, operator blocks.
- Plugins: events are still grouped by domain, and block intents still committed after dispatch.

**Dimensions.** Each has a world and a schedule of its own (decision 0102), so the system runs once
in each. A player keeps its place in the join order when it changes dimension; what waited does not
come along.

## Rights, rates and limits

- **Pace.** `InputPace` is asked once for each input. One over the pace adds no step and no
  breaking progress; the actions before it still happen, or a lag spike would swallow hits.
- **Reach.** An action is judged from where the server has the player when its turn comes. Holding
  inputs back moves nobody.
- **Damage.** The hurt window counts from the tick an attack is carried out in, so attacks saved up
  hurt once.
- **Rights.** Checked when an action is carried out: alive, game mode, `pvp`, the held slot.
- **Memory.** 64 actions, without the item data their client named, for at most 600 ticks.
- **Items.** None moves before its action is carried out, so none is lost with a queue.

## What a client is told

A client shows what it does before the server has said a word. When an action is dropped, its client
gets the truth back: the block and its neighbours where it clicked, its inventory, the slot that is
selected. After half a minute without an input that happens at once; a client over the limit of 64
gets it with its next input, so a flood without inputs draws no answers.

## Tests

The server has one path, in tests too. Most tests click and hit without sending inputs; their
harnesses call `test_support::end_turns` before a tick, which ends each player's turn as its next
input would. Tests about waiting tick the server itself.
