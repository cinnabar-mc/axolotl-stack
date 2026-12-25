---
title: Pack event names keep their namespace, and some have none, so a name built in code finds nothing
area: server
tags: [events, behaviour pack, villager, lookup]
date: 2026-12-24
origin: PR #175 (villagers)
status: current
---

## Context
A villager that claims a job site fires the pack's event for that profession. The code built the name as
`become_farmer`. The pack writes `minecraft:become_farmer`, but in the same file also `become_zombie` and
`become_witch` with no namespace.

## What we learned
- `MobArchetype::events` keys events by the exact text of the pack. Nothing adds or strips
  `minecraft:`, because both spellings occur in one definition.
- An unknown name is no error: `event(name)` is `None` and `fire_named` logs a warning. The villager
  would have claimed its composter and stayed unskilled.
- One of the thirteen names is misspelt in the pack (`minecraft:become_sheperd`).

## How to apply
Take event names from the pack's data where it has them (a trigger, `on_arrival`). Where code must build
one, copy it from the JSON and write one test that runs over every name built that way:
`a_villager_with_a_bed_learns_the_trade_of_the_job_site_it_claims` places all 15 job sites.
