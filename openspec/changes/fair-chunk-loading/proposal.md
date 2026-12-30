# Proposal

## Why

A short refill starts at the first player every tick. Distant terrain can fill the pool while another player still lacks their centre. Independent generation also rebuilds shared terrain and encodes columns nobody sees.

## What Changes

- Share read and generation slots by urgency and distance across ticks.
- Retire terrain and decoration results after their last distinct consumer.
- Prepare network bytes only for a view and release idle encodings.

## Capabilities

### Modified Capabilities

- `server-authority` gains fair admission and demand-driven encoding.
- `worldgen-pipeline` replaces FIFO retention for independent replay.

## Impact

Only Unastar changes. Decision 0031 and the worldgen spec distinguish independent replay from ordered Java generation. The streaming quirk and the client blob cache solution still apply. Java history, gameplay rules, storage and wire formats stay out of scope.
