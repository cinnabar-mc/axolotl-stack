---
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
---

# A driven mount is stepped once a server tick, and a client that predicts it is corrected

## Context and Problem Statement

A player steers a horse with the movement keys, and its client predicts the horse: it moves it at once and reports
where it has it. Decision 0086 says the server moves the mount and the report is a prediction to judge. It leaves
open when the server applies the keys, how the jump is charged now that no packet carries its strength, and what
happens when client and server disagree.

## Considered Options

- **Once per input**, as the server's copy of a walking player: each `PlayerAuthInput` moves the horse one step.
- **Once per server tick**, in the mob AI, from the latest input.
- **Follow the client's position** and only bound its speed.

## Decision Outcome

Chosen: **once per server tick**.

- The goal `behavior.player_ride_tamed` reads the driver's latest keys and view and moves the horse with the
  server's own copy of its speed. Keys count together as at most one long. More inputs, longer key vectors or
  another position gain nothing, so there is no input budget to keep, and a horse steps, falls, floats and is pushed
  by the code of every other mob.
- The jump charges by server ticks from the input that presses the key to the one that lets go. A press and a
  release in one tick give the weakest jump, however often they are sent.
- A mount whose driver sends nothing goes on for three ticks and then stands still, in the air too, until the next
  input, with which it has its old speed again. (Until 2026-12-26: the keys were let go after a second. BDS 1.26.71
  moves a mount with its driver's inputs only, so there it stops at once; the three ticks are for inputs that come
  unevenly. [Measured](../research/mounts-bds-1.26.71.md).)
- A client that names the mount as its predicted vehicle gets no moves of it. When it has the mount farther off than
  half a block and three ticks of its speed, it is sent `CorrectPlayerMovePrediction` for the vehicle, at most
  every ten ticks.

### Consequences

- Good, because a rider cannot be faster or jump higher than the horse, whatever the client sends.
- Good, because the camel, llama and strider lanes reuse the goal, the keys and the correction as they are.
- Bad, because inputs that arrive unevenly make the horse skip or repeat a key: two inputs in one tick move it
  once. The tolerance hides that from the driver, and the horse's place on the server differs a little from what
  its rider saw.
- Bad, because the tolerance is ours. No recording shows when BDS corrects a vehicle.

### Confirmation

`crates/unastar/src/entity/player_life/tests/riding/horses.rs`: lying clients, silent clients, jumps and corrections.

## Pros and Cons of the Options

### Once per input

- Good, because client and server agree tick by tick, as they do for a walking player.
- Bad, because every other rule of the horse (AI, buoyancy, pushing, its riders' seats) runs once a tick, so a
  driven horse would need a second simulation, and a budget against clients that send too many inputs.

### Follow the client's position

- Good, because the ride is as smooth as the client's own.
- Bad, because walls, step height, jumps and falls would be the client's word.

## More Information

Builds on [0086](0086-a-ridden-mob-is-moved-by-the-server.md). A BDS recording of a ridden horse with uneven and
wrong inputs would settle the tolerance, and whether to step per input after all.
