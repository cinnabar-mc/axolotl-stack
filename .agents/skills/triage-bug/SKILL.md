---
name: triage-bug
description: Find the proven cause of a crash, panic, hang, disconnect, desync or wrong vanilla behaviour before changing code. Use for any bug report, crash log, flaky test, "players get kicked", rubber-banding, or "X behaves wrong".
---

# Triage a bug

Climb until the cause is **proven**. Do not code from a lower rung. "Cause not proven; collect this next"
and "I found no bug here" are good answers.

1. **Classify:** panic, stack overflow, abort or out-of-memory kill, hang, disconnect, wrong behaviour.
2. **Pin the build:** exact commit, OS, features, `unastar.toml`.
3. **Get the artefact:** log, backtrace, packet capture, the world. Outside files are untrusted input.
4. **Timeline:** the last log lines against a healthy run.
5. **Hypotheses:** a table with evidence, each ruled out, open or proven. Find the cheapest experiment
   that separates them.
6. **Introducing change:** `git log -S`, `git bisect`, or show that it is old.
7. **Fix the class of bug**, with a test proven by `tools/agents/red-green.sh`.

## By kind

- **Wrong behaviour.** Read the whole vanilla rule, not the symptom: the usual failure is a fix for the
  reported branch that breaks the others. Look up the row in `docs/parity/`, then `docs/quirks/bds.md`: it
  may be copied on purpose. "It looks like a bug" is not evidence; a capture is.
- **Desync or rubber-banding.** Compare three things separately with the official server: packet bodies,
  order within the tick, and the tick itself. Tools: `docs/guides/tools.md`.
- **Disconnect.** Which side closed, on which packet? Check our limits against what an honest client sends.
- **Stack overflow.** Not always infinite recursion: Windows main threads have 1 MiB, `std::thread` 2 MiB.
  Bound the depth of anything a client, file or plugin can nest (NBT, commands, JSON, selectors, jigsaw)
  and test on a small stack.
- **Hang or slow tick.** `audit-performance`.
- **Flaky test.** Usually a real clock or a shared resource in the harness. Prove it by forcing the race;
  never widen the timeout first.

## Inbound data

| Class | Example | Do |
|---|---|---|
| Malformed framing | bad length, decompression bomb | reject and disconnect |
| Impossible or unauthorised | item not held, reach, wrong login state | refuse, keep our state, send vanilla's correction |
| Unknown but harmless | new cosmetic enum value | tolerate, count, log once |
| Resource use | floods, deep nesting, huge forms | a hard limit from day one, `provisional` until measured |

Range checks reject NaN: `!(x <= max)`, not `x > max`.

Finish with `capture-solution` when the cause was not obvious.
