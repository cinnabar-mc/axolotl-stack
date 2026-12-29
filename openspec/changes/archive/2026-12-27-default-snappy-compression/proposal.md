# Default to Snappy for Bedrock batches

## Why

The session handshake already supports Snappy. Use it by default to favor compression speed.

## What Changes

Jolyne listeners and Unastar's shipped and generated configurations select Snappy when no algorithm is set. Explicit algorithms still win. Unastar accepts level zero for uncompressed outbound batches.

## Capabilities

### Modified Capabilities

- `session-handshake` changes the default in Compression negotiation.
- `server-config` accepts levels 0 through 9.

## Impact

Axelerator and proxies using Jolyne defaults inherit the change. No gameplay parity rows move.
