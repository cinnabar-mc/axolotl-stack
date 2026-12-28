## Why

A tick can separate actions from their input, and one legal wire batch can trigger a flood kick. The server-authority spec still requires both limits.

## What Changes

- Route complete batches in order, rotating sessions and checking a soft 256-packet budget between batches.
- Keep the decoded byte caps and 64 held actions. Separate queue capacity from the flood bucket.

## Capabilities

### Modified Capabilities

- `server-authority` — batch delivery, departure and flood limits.

## Impact

Jolyne identifies batch boundaries. Unastar controls admission and scheduling. Decisions 0045 and 0078 and the packet-order solution apply. No gameplay ordering change or new vanilla quirk.

### Parity rows

Protocol `DisconnectPacket` stays done. Queue and flood thresholds are server policy.
