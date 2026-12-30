## Why

Unastar's X sweep compares a whole row of mobs aligned along Z. Entity sensors
can walk the same crowd after their result is known, and physics resolves a
column repeatedly during a single step.

## What Changes

Bound candidate visits in separated crowds, stop decided counts, reuse target
storage and share terrain reads within the physics pass.

## Capabilities

### Modified Capabilities

- `mob-runtime` preserves push and target order while bounding local work.

## Impact

Only `unastar` changes. The movement order in decision 0068 and the pre-AI
sensor timing in the mob-runtime spec stay intact. No new vanilla behaviour,
parity rows, quirk changes, path budgets or tick throttling.
