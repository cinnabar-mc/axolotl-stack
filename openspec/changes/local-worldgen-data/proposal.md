# Local worldgen data

## Why

Decision 0024 made an exception for Java data so default builds could run. The flat and void generators need no Java registries.

## What Changes

Remove the extracted inputs, keep mappings and measurements, and compile shared terrain tables only on request. Keep parity checks available offline.

## Capabilities

### Modified Capabilities
- `worldgen-pipeline` uses local data and starts a flat world by default.
- `server-config` validates explicitly requested generators and exposes the build's supported choices through `--capabilities`.

## Impact

Affects unastar_noise, unastar and parity. Generator algorithms, protocol versions and existing world records are out of scope. See decision 0003 and docs/solutions/worldgen/generated-worldgen-resolves-block-states-at-build-time.md.
