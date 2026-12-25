---
status: superseded by 0148
date: 2026-12-24
decision-makers: [Jviguy]
---

# Bound what a steering client reports of its boat, and move minecarts on the server alone

> Superseded by [0148](0148-row-a-boat-on-the-server-from-its-drivers-keys.md) once BDS was measured: the server rows the
> boat from the keys. What this record says of minecarts, walls, time and the one driver still holds.

## Context and Problem Statement

A client that steers a boat moves it by itself: Mojang's protocol notes say the position in its
`PlayerAuthInput` is then the boat's, and so is the correction. For players the server holds a report
against a simulation measured on BDS ([0040](0040-judge-player-movement-with-a-shared-simulation.md)).
No such measurement of a paddled boat exists: BDS captures cover how a boat falls and nothing else.
[0086](0086-a-ridden-mob-is-moved-by-the-server.md) said a vehicle's report is "a prediction to judge,
never an input", and left open what it is judged by. Who simulates a steered vehicle, and when is a
report believed?

## Decision Drivers

- A boat must not become a way around the movement judge: no speed, flight or way through a wall.
- An honest client must not be pulled back because our boat glides a little differently from its own.
- Boats, minecarts and later horses should not need three answers.

## Considered Options

1. **Simulate the boat from the keys and correct every difference,** as for players.
2. **Trust the client within a distance a tick,** as for a player without a world.
3. **Take a report that a boat could have made, by bounds the server keeps itself,** and move the boat by
   the server's own step when it is not one.

## Decision Outcome

Chosen option: 3 for boats. Minecarts are not predicted by any client the notes name, so the server moves
them alone and reads only the rider's keys.

A report is taken when all of this holds, and is otherwise answered with `CorrectPlayerMovePrediction` of
type vehicle, carrying the position the server's own step gave the boat:

- **Speed:** it went no farther than the last accepted speed, less what the surface takes, plus what the
  paddles give, plus 0.05 blocks. The slack is a distance: neither the speed the next bound starts from nor
  the velocity the server's own step starts from has any of it, so it does not add up. A client may feel each
  surface one report late, but not the faster of two every time.
- **Height:** off the water, within 0.05 of the server's own fall (measured on BDS). On water, within 0.25
  of where it was and not above the surface, and wholly under water no lower than the server's own copy. A
  waterfall counts as no surface. On dry ground the boat stays at
  the server's height, so a client cannot hop within the 0.05 to glide as in the air.
- **Walls:** the whole box is swept to the reported place against every block: across together with the
  server's fall, then up or down to the reported height. The boat is put where the sweep ends, so rounding cannot
  be used to creep into a wall. Blocks not loaded are solid.
- **Time:** one report a server tick, at most 20 in hand after a delay. A tick in which the server moved the
  boat across by itself is spent.

One player steers: the first to get in. It takes the first seat even from a mob that was there before it, because
clients let only the first rider predict a vehicle (provisional: not tried on BDS). A boat with `out_of_control` gains nothing from its paddles. After 10 ticks
without a report the server moves the boat by itself. The yaw is taken as reported: it gives no advantage.

### Consequences

- Good, because the bounds hold whatever the client does: they come from the server's own state.
- Good, because the wave motion, which the client draws at random, needs no copy.
- Good, because horses can use the same judge with their own speed and jump strength in it.
- Bad, because a client can always travel at the fastest a boat could, and 0.05 blocks a tick above it.
- Bad, because the numbers in the bound (0.04 gained a tick, 0.9 kept on water, the block's friction on land)
  are the older editions'. If a boat of 1.26.51 is faster, honest players are corrected. That is the first
  thing to measure.
- Bad, because the reported position is taken to be 0.375 above the boat's feet, where BDS shows boats to
  clients. No capture of a riding client confirms it. If it is wrong, every report is corrected.

### Confirmation

`crates/unastar/src/entity/player_life/tests/boats.rs`: an honest client is never corrected, and clients that lie
about distance, height, walls or time gain nothing. `crates/unastar/src/entity/mob/tests/vehicles.rs` replays BDS's falls.

## Pros and Cons of the Options

### Simulate and correct every difference

- Good, because it is what BDS does for players.
- Bad, because every wrong constant of ours becomes rubber-banding for every honest player. It is the
  better answer once a riding client was measured, and the judge can then be narrowed to it.

### Trust within a distance a tick

- Bad, because any distance that lets a boat on blue ice through (3.6 blocks a tick) lets every boat fly.
