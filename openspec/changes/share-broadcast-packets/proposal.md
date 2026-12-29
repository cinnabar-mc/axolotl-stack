# Encode broadcast packets once and lose no block to a full queue

## Why

Every viewer of a packet gets a copy of it and encodes it again: 500 players in sight of each other cost 249,500 copies and encodings of moves a tick. A session's queue holds 1,024 packets, two ticks of that crowd, so a client that stalls for longer loses updates. What it loses of a mob or a removed actor is sent again (`server-authority`, "A full outbound queue leaves no stale actor"), but not a changed block, or where an item came to rest. Who sees an actor is found by looking at every player for every actor. `docs/solutions/server/actors-are-sent-within-a-chunk-circle-whatever-the-view-distance.md` has the range.

## What Changes

- A packet for several players is encoded once, by the first session that sends it.
- The queue holds 16 times as many packets. Terrain and other packets that can wait still stop at 1,024.
- Blocks, items, falling blocks and experience orbs that changed past a full queue are told when it has room.
- The players that see a chunk's actors are kept by chunk and change when a player changes chunk.

## Capabilities

### Modified Capabilities

- `server-authority`: the outbound queue's size, what it keeps for later, shared encoding.

## Impact

Touches `unastar` and `jolyne`. What is sent, its order and its timing stay the same while a queue has room. No parity rows.

Out of scope: sounds, particles and the actor data and equipment of players that a full queue drops, as before.
