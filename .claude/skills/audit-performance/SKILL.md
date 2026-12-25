---
name: audit-performance
description: Find and fix what makes a tick, join, chunk stream, world generation or build slow, from measurements. Use for lag, TPS or MSPT complaints, slow joins, memory growth, a benchmark regression, or before a performance claim.
---

# Audit performance

Measure, check, fix, measure the same scenario again.

1. **Capture**, pinned to a SHA, in release, without verbose logging: `load_bench`, `stream_bench`
   (`tools/perf/README.md`), `tools/worldgen-perf`, `tools/bench-compare`. Record players, view distance,
   world, plugins and window. One heavy job on the machine at a time.
2. **Read it.** Which lane limits: tick, chunk workers, encoding, storage, network? Do the named stages add
   up to the total? Is the slow tick the same cause as the median? Averages hide 25 ms stalls.
3. **Audit** the code for the top costs. Mark each claim PROVEN IN CODE or INFERRED FROM NUMBERS. If the
   numbers cannot decide, name the cheapest experiment that would. Never ship a guess at a stall.
4. **Check.** For a surprising result, two or three independent auditors get the same brief; then one
   validator checks every claim against `HEAD` and returns CONFIRMED, PARTLY, REFUTED or UNPROVEN. Agreement
   is not proof.
5. **Fix** only what is confirmed, one PR each, with the predicted gain in the body.
6. **Keep it fixed** with a counter, not a stopwatch: chunks re-encoded, packets sent, entities visited,
   allocations, on the real schedule with something going on nearby. Shared runners are too noisy to gate on
   time.

## Look here first

| Pattern | Fix |
|---|---|
| `&mut` or `ResMut` taken with nothing to change, so change detection fires | compare first; setters return `bool` |
| The same answer computed by several systems in a tick | resolve once per tick |
| Collecting into a `Vec` to ask whether it is empty | visit with an early exit |
| One block edit re-lights, re-encodes or re-saves a column | dirty sub-chunks |
| A batch that waits for its slowest item | a deadline per item |
| Work proportional to players × entities × ticks when little changed | send on change; list the periodic packets by name |
| Loading, compressing or freeing large state on the tick thread | move it off |

Skipping work is only allowed where a player cannot see it: cadence is parity. Do what BDS does, then
make that fast. Record a result that surprised you with `capture-solution`.
