---
title: Mob lanes that merge without a conflict can still clash
area: tooling
tags: [merge, parallel lanes, mobs, goals, components]
date: 2026-12-25
origin: PR 183
status: current
---

## Context

Several lanes added mobs at the same time, each in files of its own, and none of them built. Git
merged them without a conflict in the places below. The result would not have compiled, or the server
would not have started.

## What we learned

- Two lanes each registered `minecraft:behavior.random_look_around_and_sit` (foxes, camels), in two
  files. It compiles. A kind that is registered twice stops the server at start.
- Every goal is written as methods of `GoalContext`. Two `impl GoalContext` blocks in two modules may
  not define the same name, private or not (`in_water`, `prey`, `charge_target`). Name a helper after
  its goal, not after what any mob could do.
- The same holds for the fields of `GoalStates` and `Effects`, and for the counted arrays: `Goal::ALL`
  must have the length and the order of the enum, and a merge of two longer lists keeps one count.
- After a merge, look for these before anything else: `rg` the component names in the
  `register_component_kinds` functions, and the names of the methods in all `impl GoalContext` blocks,
  each sorted and compared with its unique list. It takes seconds and needs no build.

## Where it lives

`crates/unastar/src/entity/mob/components/mod.rs`, `crates/unastar/src/entity/mob/ai/goals.rs`,
`crates/unastar/src/entity/mob/ai/sit.rs`
