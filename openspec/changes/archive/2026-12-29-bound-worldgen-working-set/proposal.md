# Bound world generation memory

## Why

Runtime packs keep the ingestion model after binding. Inline generation can build up a second batch while the first still awaits spawning.

## What Changes

- Release pack binding data after validation.
- Batch noise samples, stream density columns and share biome ranges within each quart.
- Charge ready columns to the admission budget until spawn.

## Capabilities

### Modified Capabilities

- `worldgen-pipeline` covers retained pack data and finished columns.

## Impact

Only `unastar` changes. Decisions 0019 and 0053 and the spline rounding notes in `docs/solutions/worldgen` require exact output. No changes to vanilla behaviour, parity rows, storage, client packs or packet formats are intended.
