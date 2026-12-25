---
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
---

# A ridden mob is moved by the server, and riders are a relation between live actors

## Context and Problem Statement

Mobs can now be ridden, by mobs and by players. Three things had to be settled before horses and boats build
on it. Who decides where a ridden mob goes? What does the server check of what a riding client sends? And how is
"who rides whom" kept in memory and in storage, when any system may despawn either side?

Mojang's protocol notes say that for a client-predicted vehicle (horse, boat) the positions in
`PlayerAuthInput`, and the corrections, are the vehicle's. They name no other vehicle.

## Considered Options

Movement:

- Trust the riding client's position and clamp it to a distance per tick.
- Move every ridden mob on the server, from the rider's keys and view, with the mob's own values.

Rides in memory:

- An entity id on the rider and a list on the mount, kept in step by every system that despawns something.
- A relation of the ECS, whose two sides follow each other through every change and despawn.

Rides in storage:

- The rider's record nested in the mount's.
- Each actor in its own record, the mount naming its riders by unique id (Bedrock's `LinksTag`).

## Decision Outcome

- **The server moves the mount.** A saddled pig runs `behavior.controlled_by_player` in the ordinary mob AI: the
  rider's view turns it (the authored share and limit), and its movement attribute, multiplier and boost decide
  its speed. It steps, falls and collides like any other mob. While a player rides, the position, velocity, flight
  and movement toggles its client reports are not read; the view, keys, item uses and block actions are.
  Speed and jumps need no separate bound, because no client value enters them.
- **Horses and boats follow the same rule**, later: the server steps the vehicle from the keys with the mob's own
  `movement` and `horse.jump_strength`, compares the reported position, and answers with
  `CorrectPlayerMovePrediction` for the vehicle. The reported position is a prediction to judge, never an input.
- **The player's movement judge is skipped, not taught.** `server::game::movement` asks one question, "does this
  player ride?", and then takes the seat instead of a verdict. When the ride ends the player is teleported beside
  the mount, which restarts the judge from there.
- **`mount` and `dismount` are the only ways in and out.** Seats, family types and a height limit of 8 are checked in
  one place, and a ring is impossible. A player's own click also needs reach and a line of sight. `Riding` and `Riders` are an ECS relation. A mount that
  vanishes by any path leaves `Seated` on its rider, and the same tick puts that rider on its feet.
- **A rider gets off where there is room**: the published rule (ground around the mount, else the middle of its box),
  with a free way out of the mount's own space, so a ride is no way through a wall.
- **A ride hands a fall over and never ends one.** Mounting lands the player, a mount's landing is its riders' too, by
  their own rule and on the mount's block, and who gets off a falling mount falls on. Otherwise a pig is a parachute.
- **Plugins hear of a rider's moves from its seat**, as its inputs move nothing. `on-player-move` cannot be refused in
  the plugin contract; a plugin that wants a rider out teleports it, which ends the ride.
- **Mob riders are saved as `LinksTag`**, each actor in its own record. A loaded mount waits for riders it names, in
  either order, and keeps naming them until they come. A player gets off before it is saved.

### Consequences

- Good, because a client that lies about a ride gains nothing (tested with positions 40 blocks off, flight and jumps).
- Good, because jockeys, steered pigs and `/ride` share one engine, and horses add a judge, not a second engine.
- Bad, because a pig's rider feels its round trip: the client does not predict the pig.
- Bad, because a mount and a rider standing in two chunks are saved with their own chunk. If the rider's chunk
  unloads first and the mount is saved afterwards, that ride is forgotten. Seats are at most half a block off the
  mount's centre, so this needs a mount on a chunk border at the edge of the loaded area.
- Unmeasured: everything the packs and the protocol notes do not say. The `mobs.riding` row lists those values.

### Confirmation

`entity/player_life/tests/riding.rs` (packets in, packets out, hostile inputs), `entity/mob/tests/riding.rs`,
`entity/riding/place.rs`, and a BDS session with a riding client, which has not been run.
