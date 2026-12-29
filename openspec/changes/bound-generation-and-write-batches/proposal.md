# Bound long-running generation and storage work

## Why

Wide exploration retains every native chunk. Continuous saves postpone the entire BlazeDB batch indefinitely. Two unsafe API contracts also affect height maps and RakNet ordering.

## What Changes

- Bound resident native chunks while preserving source history (decisions 0031 and 0034).
- Apply backpressure to saves and flush at the first batch limit or deadline.
- **BREAKING** Remove the unused, unchecked SIMD height update and order sequence keys numerically. Use wrap-aware comparisons for packet age. Native generation and snapshot methods now return I/O results.

## Capabilities

### Modified Capabilities

- `worldgen-pipeline` keeps native history beyond eviction.
- `world-storage` makes progress under sustained writes.
- `raknet` separates numeric order from serial arithmetic.

## Impact

Touches unastar, unastar_noise and tokio-raknet. No changes to gameplay, wire layouts, world formats or the order in which origins observe their neighbours.
