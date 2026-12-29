# Bound work for stationary views

## Why

Chunk streaming copies and searches every unsent column each tick, even when the generation pool is full. The transport pacing guide and the server-authority spec bound sends. The worldgen-pipeline spec bounds outstanding generation. Neither bounds this search.

## What Changes

Track actionable columns in view order. Count streaming, mob sweep, viewer reconciliation and terrain evaluation work in tests.

## Capabilities

### Modified Capabilities

- `server-authority` bounds stationary view traversal.

## Impact

Touches `unastar` and tests in `unastar_noise`. View shape, prefetch policy, packet order, gameplay and terrain output stay unchanged.
