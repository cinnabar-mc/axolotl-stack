# Add /speed

## Why

Chunk loading is tested by crossing the world fast. A riptide trident is not fast enough, and the server corrects or refuses a client that is faster than vanilla.

## What Changes

Operators get `/speed [multiplier]` and `/speed reset`, which scale how fast they walk and fly. BDS has no such command. It is listed behind BDS's commands, whose bytes do not change.

## Capabilities

### Modified Capabilities

- `server-authority` gains "A player with a speed of its own is taken at its word".

## Impact

`unastar` and the shared movement rules in `unastar-rules`. No parity row changes status: the catalog lists BDS's commands only. `player.movement` and `AvailableCommandsPacket` note the command.

Out of scope: `/fly`, and speeds that outlast the session.
