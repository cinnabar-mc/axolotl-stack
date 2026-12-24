---
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
---

# Autosave in passes that copy a few chunks per tick

## Context and Problem Statement

The server wrote chunks when they unloaded, players when they left and everything at a clean shutdown. A
crash, a kill or a SIGTERM lost all changes since then. How does a running server save, how often, and what
may it cost a tick?

When BDS 1.26.51 saves a running world, and how much at a time, has not been measured. The committed captures
only show what `/save hold`, `query` and `resume` answer. So the interval and the budget are ours, and the
`world.persistence` row lists them as provisional.

## Considered Options

- Passes spread over ticks: copy a few chunks per tick, write them in the background.
- Save everything in one tick every few minutes.
- Log every edit to disk as it happens and replay the log at the next start.

## Decision Outcome

Chosen option: "passes spread over ticks", because its cost per tick has a fixed bound and it reuses the
snapshot and the providers that unloading already uses.

- A pass starts 60 seconds (1200 ticks) after the last one ended: `autosave.interval_seconds`.
- A tick copies at most 4 chunks and players: `autosave.saves_per_tick`. That is 80 a second, so 1000 changed
  chunks take about 13 seconds. At most 32 writes run at once.
- `/save hold` runs a pass of its own before the files count as ready, so a backup holds every change made
  before the hold.

Neither number comes from a measurement of tick time. They are a starting point to correct with one.

### Consequences

- Good, because a crash loses about a minute of play at most, plus the length of the pass.
- Good, because slow or failing storage delays saves and never the tick.
- Bad, because a pass is not one moment in time. A player and a chest are copied on different ticks, so a
  crash in the middle of a pass can duplicate or lose an item that moved between them during it.
- Bad, because level data is captured in one tick. Structures are encoded in the background, but copying many
  large ones still costs that tick.
- Bad, because BlazeDB only appends, so its file grows with every pass that writes. A chunk whose mobs stood
  still is not written again, which limits it.
- A finished write survives a crash or a kill of the process. It is not forced to the disk, so a power cut can
  still lose the last ones.

### Confirmation

`crates/unastar/src/server/autosave/tests.rs`, and the requirement "Changed data is saved while the server
runs" in [the world-storage spec](../../openspec/specs/world-storage/spec.md).

## Pros and Cons of the Options

### Save everything in one tick

- Good, because the saved world is one moment in time.
- Bad, because the tick stops for as long as it takes to copy every changed chunk and mob.

### Log every edit

- Good, because a crash loses almost nothing.
- Bad, because every way of changing the world needs a log entry and a replay, and BDS could not open the
  world until the log was replayed.
