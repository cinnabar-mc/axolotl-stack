---
title: Simulated players measure mobs in many arenas at once, if a few of their calls are not trusted
area: tooling
tags: [bds-gametest, simulated-player, script-api, capture, mounts, parallel]
date: 2026-12-26
origin: commit "feat(bds-gametest): measure mobs in parallel arenas with simulated players"
status: current
---

## Context

Most open mob questions are about damage, timing and targets. A session with scripted clients answers one scene at a time.
`tools/bds-gametest` plays them side by side on BDS 1.26.71: 72 arenas, 14 minutes of play, in 84 seconds.

## What we learned

- The beta script API needs only an experiment flag in an otherwise nearly empty `level.dat`; BDS fills in the rest.
- `spawnSimulatedPlayer` works outside `/gametest`, with nobody online and without structures.
- Riders steer horses, donkeys, skeleton horses, camels, happy ghasts and nautiluses, not boats. Without an arena
  whose rider does nothing, a pig that follows its stick looks steered.
- A call that answers `true` proves nothing: `jump()` on a mount and a shield raised by use do so and have no effect.
  `attackEntity` hits through walls and from any distance tried.
- An arena can fail without an error: mobs far from players vanish within a tick, a player spawned at a block's
  corner is pushed out of a narrow pen, and glass kept guardians from attacking.

## How to apply

Give every scenario a control that should not show the effect, and read what came of a call, not its answer. The full list is in
[the README](../../../tools/bds-gametest/README.md).
