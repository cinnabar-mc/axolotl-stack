# Cut the work a crowd causes that sends nothing new

## Why

`share-broadcast-packets` encodes the packets of a crowd once. With 500 players in sight of each other more than half of a tick still goes into the locator bars, which look up every other player in a hash map for every player and send nothing. Where players are far apart each viewer gets its own copy of the same `PlayerLocation`. A skin, a jukebox, a lodestone and the removal of a painting or a leash knot are copied for each receiver too. Sealing a batch gives the framing buffer away with it, so every batch grows a new one and NetherNet copies the payload once more. And while a tick queues the packets of a crowd one by one, the network tasks take them one by one, reading the clock for each, and fight the tick for the queues.

## What Changes

- A player's bar keeps its waypoints in the order the players are gone through, so finding one is a step to the next.
- The packets above are encoded once for everybody who gets them in a tick.
- A session's network task takes the first packet at once, then lets the queue fill for 10 ms. Only the interval flush reads the clock for a packet.
- A connection keeps its framing and compression buffers. A sealed batch is an allocation of its own size that the transport uses as it is.

## Capabilities

### Modified Capabilities

- `server-authority`: what is encoded once, what a bar looks at, when a network task wakes.
- `session-handshake`: what sealing a batch allocates.

## Impact

Touches `unastar` and `jolyne`. The bytes, their order and the tick they leave in stay the same. No parity rows.

Out of scope: the join packets, which each player still gets copies of, and per-session compression.
