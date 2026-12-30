## Why

Unastar can charge a block tick to packet handling or physics. The codec benchmark validates updated frames but times the original recording. Decision 0045 covers packet order. No existing spec, solution or quirk defines benchmark measurements.

## What Changes

- Attribute block, fuse and circuit work separately and report nearest-rank tick and stage times.
- Seed benchmark runs, keep profiling symbols and check deterministic work budgets on pull requests.
- Time and count the upgraded corpus in codec and stream benchmarks.

## Capabilities

### New Capabilities

- `server-benchmarks` covers tick summaries and typed fixture measurements.

## Impact

Touches `unastar`, `bench-compare` and CI. Gameplay, protocol implementations and recording files stay unchanged.
