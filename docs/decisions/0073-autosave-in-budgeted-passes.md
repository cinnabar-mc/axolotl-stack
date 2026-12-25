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
  at most 64. A chunk counts as changed also when an actor stored with it died or was picked up, when a mob in it
  gave or took an item, and when something was dropped, thrown or shot in it since its last copy, so that loot,
  leads, saddles, bartered gold and dropped items are stored once. If more changed, the pass copies those within
  the budget first, up to 8 times.
- A chunk with such an exchange that no pass has copied yet does not unload: written on its own, it would have the
  diamonds that the player's record still has as well. It waits for the next pass, up to the interval, at most
  256 of them at once. Chunks that only lost or gained blocks do not wait, since a random tick changes blocks too
  and thousands of chunks would. Saving all players with every unloading chunk instead would make each unload as
  dear as a closing tick.
- Generated chunks nobody touched are written between passes. 100 players far apart load tens of thousands of
  them, which take about 17 minutes. Inside a pass they would delay the next one by that long, and a crash
  loses no work with them: the generator makes the same terrain again. Only the animals it rolls for a chunk
  are rolled again, so such a chunk can get a second herd.
- `/save hold` stops the writes of unloading chunks, waits for the ones in flight and runs a pass of its own
  before the files count as ready, so a backup holds every change made before the hold and no file changes
  under it. LevelDB also merges and deletes files by itself, even for reads, so its background work is suspended
  until the hold ends. Untouched generated chunks unload unsaved meanwhile. The others wait in memory, and the
  hold ends by itself when 4096 of them do. A chunk in which animals spawned or a random tick changed a block
  is no longer untouched, so many players who explore can still end a long hold.

None of these numbers comes from a measurement. They are a starting point to correct with one.

### Consequences

- Good, because a crash loses about a minute of play at most, plus the length of the pass.
- Good, because after a finished pass, players and chunks are stored as of one tick. An item that moved between
  a player and a chest during the pass is in one of them.
- Good, because slow or failing storage delays saves and never the tick.
- Good, because LevelDB gets over a full disk. After a failed write it is closed and opened again before it takes
  another one. By itself it would report later writes as done that its next start drops, or refuse every write
  until a restart. An open needs room for the log, so while there is none the old handle stays, for reads.
- Bad, because that holds only once a pass ended. A crash can still duplicate or lose an item that moved
  between a player and a chunk since the pass before, in these cases: it comes during a pass, when some of the
  chunks are newer than the players; a chunk whose chest or block has the item unloaded or the player left since,
  because both are then saved on their own; more than 256 chunks waited to unload; or more than 64 chunks kept
  changing and the closing tick left that chunk out.
- Bad, because the same goes for an item that moved between two players or two chunks. If one player hands
  another a sword and leaves, only the one who left is saved: a crash before the next pass and the sword is
  gone. If the receiver leaves, it is there twice.
- Bad, because area effect clouds have no saved form: a stop ends them. Fishing hooks go with their player.
- Bad, because an item or arrow on the ground gets older every tick, so its chunk is written again by every pass
  while it lies there: five minutes for an item, one for an arrow.
- Bad, because a crash can lose a mob or item that crossed into another chunk, if the chunk it left was written
  and the one it is in was not yet. Within a pass that is a few ticks. If the first chunk unloads, it lasts until the
  next pass.
- Bad, because the closing tick costs more than the others: every player and up to 64 chunks at once.
- Bad, because a hold keeps chunks with changes in memory, and a forgotten one means that nothing is saved. A
  warning every 5 minutes says so.
- Bad, because level data is captured in one tick. Structures are encoded in the background, but copying many
  large ones still costs that tick.
- Bad, because BlazeDB only appends, so its file grows with every pass that writes. A chunk whose mobs stood
  still is not written again, which limits it.
- Bad, because a reload, also without a crash, takes a running smelt back by up to 80 ticks, fuel and progress
  alike. A burning furnace, blast furnace or smoker marks its chunk only when its items or its flame change and
  every 80 ticks: marked on every tick, the chunk would be written by every pass.
- A finished write survives a crash or a kill of the process. It is not forced to the disk, so a power cut can
  still lose the last ones. Only files that are replaced as a whole and that the world cannot do without
  (BlazeDB's index and level records, `level.dat`) are, so that a power cut leaves the old or the new one.

### The final save

A stopping server can be killed before it is done: Windows ends it a few seconds after its console closes, and
`docker stop` waits 10 seconds. Nothing ticks any more, so everything it writes is of one moment, and only the
order decides what a kill leaves. What belongs together is written together, and what can best be missed last:

| Killed while it writes | What storage has |
|---|---|
| 1. the chunks that changed since the last pass | Some of them are newer than the players. An item that moved between a player and one of these chunks, or between two of them, since that pass is there twice or gone |
| 2. the players | All changed chunks. The same goes for the players not written yet, and for an item that moved between two players |
| 3. the level data | Players and chunks that agree. Clock, game rules and scores are those of the last pass |
| 4. the other chunks with mobs | All but the other mobs' last steps. Chunks whose mobs died or exchanged an item went first |
| 5. the untouched generated chunks | Everything but these |

- Every order leaves a moment between the first changed chunk and the last player, since they are in two
  databases. The chunks with mobs therefore come after the players and not before them, although they are chunks:
  there can be thousands, and they would make that moment longer.
- Chunks go before players because BlazeDB queues them: they take effect together at a checkpoint, which
  comes right before the players.
- A chunk a mob walked into goes before the chunk it left. A kill in between then leaves the mob in both, and
  the world loads it once. Only two mobs that swapped chunks can still lose one of them.
- The untouched chunks are still written, because of the second herd.

### Confirmation

`crates/unastar/src/server/autosave/tests.rs`, whose random test also crashes servers during passes and final
saves; the random test of thrown and picked up items in `crates/unastar/src/server/autosave/tests/loose.rs`; `the_final_save_writes_what_a_kill_must_not_tear_apart_first` in `crates/unastar/src/server/game/mod.rs`;
and the requirements "Changed data is saved while the server runs" and "Shutdown saves everything, then closes
storage" in [the world-storage spec](../../openspec/specs/world-storage/spec.md).

## Pros and Cons of the Options

### Save everything in one tick

- Good, because the saved world is one moment in time.
- Bad, because the tick stops for as long as it takes to copy every changed chunk and mob.

### Log every edit

- Good, because a crash loses almost nothing.
- Bad, because every way of changing the world needs a log entry and a replay, and BDS could not open the
  world until the log was replayed.
