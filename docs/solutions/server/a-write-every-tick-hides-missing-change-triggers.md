---
title: A placeholder that writes every tick hides missing change triggers
area: server
tags: [bevy_ecs, change-detection, performance, mobs]
date: 2026-12-24
origin: "PR #157, mobs breathe, climb and are held by blocks"
status: current
---

## Context

`derive_mob_state` re-derives a mob's body, flags and attributes when its definition, health or air
changed. The air system was a stub that always refilled the air, through a mutable reference, every
tick.

## What we learned

- Taking `&mut` through `Mut<T>` marks the component changed even when the value stays the same, so the
  stub made every mob re-derive on every tick.
- That hid a missing trigger: burning sets `ONFIRE` in `ActorFlags` only, and it reached viewers just
  because the next tick's re-derive copied the flags into the actor data. A real air system, which
  writes only when the air changes, would have stopped the flag from being sent.
- Before replacing a system that writes unconditionally, list what listens to `Changed<T>` of what it
  writes, and give each hidden dependency its own trigger (here `Changed<ActorFlags>` and
  `Changed<MobEquipment>`).
- A system does not see its own writes as changes on its next run, so a system may both write a
  component and be triggered by it.

## Where it lives

`crates/unastar/src/entity/mob/derive.rs` (`DeriveTrigger`),
`crates/unastar/src/entity/mob/environment/breath.rs`.
