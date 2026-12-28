---
status: proposed
date: 2026-12-27
decision-makers: [project owner]
---

# Offer /speed, which BDS does not have

## Context and Problem Statement

Testing how chunks load needs an operator who crosses the world fast. A riptide trident is not fast enough, and vanilla
has nothing better. [0013](0013-copy-bds-behaviour-exactly.md) says to copy BDS, whose command list we send byte for byte.

## Considered Options

For the flight:

- Scale the flying speeds of `UpdateAbilities`
- Send a velocity for every input and set those speeds to 0

For the server's copy of the player:

- Simulate a faster walk and judge the client by it
- Take a player with a speed of its own at its word

## Decision Outcome

Chosen options: a velocity for every input, and taking the player at its word.

1. **`/speed [multiplier]` and `/speed reset`** scale the walk and the flight of the player that runs them, until it
   leaves. The command needs an operator and cheats. It is listed behind BDS's commands, whose bytes stay the same. The
   multiplier is from 0.001 to 1000: below, the walk's modifier rounds towards a standstill; far above, the numbers run
   out.
2. **A flight follows the keys.** A client works up to a scaled flying speed over about a second and drifts as long after
   the keys are let go, many times the usual way. A velocity starts and stops at once.
3. **A walk is a modifier on the movement attribute**, because a client works its speed out from the modifiers when a sprint
   starts or ends.
4. **The copy follows the client**, up to 64 blocks an input times the speed, and at least 64. Nothing of BDS says what a
   player ten times as fast does, so there is nothing to judge it by. After a change the faster speed counts for 20 more
   inputs, for a client that has not heard of it. It is judged like anybody past 30,000,000 blocks from the origin, and
   after a respawn until its client is there, for 20 inputs at most: one on its way would undo the respawn.

### Consequences

- Good, because the speed is exact, and no such player is corrected.
- Bad, because a flight answers its keys a round trip late.
- Bad, because an operator with a speed can go where it likes. It can with `/tp` too.

### Confirmation

`openspec/specs/server-authority/spec.md` ("A player with a speed of its own is taken at its word"); the tests in
`crates/unastar/src/command/exec/speed.rs` and `crates/unastar/src/entity/player_life/tests/speed.rs`; and
`a_server_offers_bds_commands_and_speed` in `crates/unastar/src/command/schema.rs`.
