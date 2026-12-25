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
- A tick copies at most 4 chunks: `autosave.saves_per_tick`. That is 80 a second, so 1000 changed chunks take
  about 13 seconds. At most 32 writes run at once.
- The copying ends with one closing tick: all players, and the chunks that changed since the pass copied them,
  at most 64. If more changed, the pass copies those within the budget first, up to 8 times.
- Generated chunks nobody touched are written between passes. 100 players far apart load tens of thousands of
  them, which take about 17 minutes. Inside a pass they would delay the next one by that long, and a crash
  loses nothing with them.
- `/save hold` stops the writes of unloading chunks, waits for the ones in flight and runs a pass of its own
  before the files count as ready, so a backup holds every change made before the hold and no file changes
  under it. It ends by itself when 4096 chunks wait in memory to be written.

None of these numbers comes from a measurement. They are a starting point to correct with one.

### Consequences

- Good, because a crash loses about a minute of play at most, plus the length of the pass.
- Good, because after a finished pass, players and chunks are stored as of one tick. An item that moved between
  a player and a chest during the pass is in one of them.
- Good, because slow or failing storage delays saves and never the tick.
- Bad, because that holds only once a pass ended. A crash can still duplicate or lose an item that moved
  between a player and a chunk since the pass before, in these cases: it comes during a pass, when some of the
  chunks are newer than the players; the chunk unloaded or the player left since, because both are then saved
  on their own; or more than 64 chunks kept changing and the closing tick left that chunk out.
- Bad, because an item a mob picks up is not covered: mobs are copied with their chunk, not in the closing tick.
- Bad, because a crash can lose a mob that crossed into another chunk, if the chunk it left was written and the
  one it is in was not yet. Within a pass that is a few ticks. If the first chunk unloads, it lasts until the
  next pass.
- Bad, because the closing tick costs more than the others: every player and up to 64 chunks at once.
- Bad, because a hold keeps chunks with changes in memory, and a forgotten one means that nothing is saved. A
  warning every 5 minutes says so.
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
