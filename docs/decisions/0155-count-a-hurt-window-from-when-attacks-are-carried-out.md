---
status: proposed
date: 2026-12-25
decision-makers: [project owner (delegated)]
supersedes: "0046"
---

# Count a hurt window between the ticks attacks are carried out in

## Context and Problem Statement

BDS 1.26.51 keeps an attack until the attacker's next input and then carries it out. Decision 0046
had the hurt window count from the tick the attack's packet *arrived* in, and passed the attacker's
state in, because our schedule could not apply packets in order. Decision 0045's order is now
built. Where does the window count from, and what does a hit read?

## Decision Drivers

- Copy BDS's outcome.
- A client must gain nothing by sending attacks and holding its inputs back.
- One place decides when a packet is applied.

## Considered Options

1. **Keep the arrival tick** with every waiting attack and count from it (0046).
2. **Count from the tick an attack is carried out in.** Nothing remembers an arrival.

## Decision Outcome

Chosen option: 2, because BDS does it. Two attacks that arrive 9 ticks apart and are carried out 14
apart both hurt (8 of 8 trials in two sessions); two that arrive 12 apart and are carried out 6
apart hurt once (7 of 7; `pvp-race-silent.jsonl`). Up to 60 attacks
without an input all come with the next one, and one of them hurts.

0046 rested on 3 of 12 trials with hits 10 ticks apart. The capture `pvp-race-window` has the same
gap hurt in 7 of 9: the sweep's own dates are off by a tick now and then.

A hit reads the world as it is when its turn comes: `Swing::now`. The snapshot of the attacker from
before its first input of the tick is gone.

### Consequences

- Good, because holding inputs back stores up no damage: with the arrival rule, attacks sent 10
  ticks apart would all have hurt in one tick.
- Good, because a hit, a use and a click see one state of the world.
- Bad, because three trials of the PvP sweep (`window|equal+10#1`, `h9|4-7-7-8@+9#0`,
  `h9|4-7-8@+10#0`) no longer replay: their hits came ten ticks apart by the sweep's dating and
  were inside the window. They are left out by name.

### Confirmation

`packet_order_replay.rs` replays `pvp-race-window`, `-silent`, `-lag` and `-burst`;
`player_life/tests/pvp.rs` replays the PvP sweep.
