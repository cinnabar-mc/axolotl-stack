---
title: Most of a small server test was compiling vanilla data again; sample stacks to see what is left
area: testing
tags: [test speed, ci, startup, content, registries, profiling, samply, schedule]
date: 2026-12-25
origin: perf/cheap-test-servers
status: current
---

## Context

Almost every lib test of unastar builds a whole `GameServer`. That alone took about 0.1 s on an idle
machine, 0.2 to 0.4 s on a busy one, about 4,000 times per run. Nobody had measured which part it was.

## What we learned

- It was all data, compiled again for each server: block registry 41 % (the cache of how fences, walls
  and doors meet is most of that), recipes 17 %, mobs 8 %, command syntax 8 %, creative list 4 %.
  Terrain, threads and files did not show. Servers without packs now hold one compiled `Content`, and
  building one takes 1 to 2 ms.
- What is new and follows from the registries alone belongs into `Content`, not into
  `GameServer::with_addons`: there it is compiled for every test again. A server with packs compiles
  its own through the same code.
- What is left of a small test is its ticks, and the first one is dear: bevy sorts the schedule of each
  world anew (about a third of the CPU of the hostile, neutral and golem tests). Systems keep state of
  their world, so that is not shared.
- `samply` and `xperf` need administrator rights on Windows; `samply` waits for them without a word.
  A parent process may suspend its child's threads and walk their stacks with `dbghelp` (`StackWalk64`)
  without any. Even without debug info the linker's `.pdb` names the functions. It lies beside the test
  program in the build folder: copy both, and keep the name the program was linked with, or no
  function has a name.
- On a shared machine compare CPU time (`GetProcessTimes`), not the clock.

## Where it lives

`crates/unastar/src/server/game/content.rs`, its tests beside it, and `Addons::is_vanilla` in
`crates/unastar/src/registry/addons/mod.rs`.
