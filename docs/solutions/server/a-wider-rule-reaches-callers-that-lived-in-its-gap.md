---
title: A corrected rule reaches the callers that lived in its gap
area: server
tags: [damage, mobs, measurements, parity]
date: 2026-12-25
origin: "fix/match-measurements, the server matched to the tables of #171"
status: current
---

## Context

Two measured tables changed one line each: Protection reduces `override` damage too, and a crawling
player is seen at its low eye.

## What we learned

- `/kill` dealt `override` damage of exactly its target's health. Once Protection reduced that cause, whoever
  wore enchanted armour survived `/kill`. Before a rule covers more causes, list who deals them and what they
  take for granted.
- List every path, too. Mobs and players die to `/kill` through different functions: the first fix raised the
  damage for mobs only, and the review found the player. Both now deal one hit that nothing reduces
  (`Hit::kill`), which says what is meant; a bigger number only outruns the armour of today.
- A factor of 0 is not a refusal. Scaling a hit by the difficulty and dropping it at 0 also dropped the hits
  that dealt 0 before (a creeper in water), knockback and all.
- The sight rule alone did not make a zombie hit a crawling player: its attack goal starts only with a
  path to the target, and none leads into a tunnel one block high. A measured outcome ("it hits in every
  spell") needs a test through the tick, not one of the corrected function.
- Read the table's own exceptions first. A row that no rule explains (a zombie in the cell of a pane)
  decides whether a test may compare every spell or only whether one hit came.

## Where it lives

`crates/unastar/src/command/exec/kill.rs`, `Hit::kill` in `crates/unastar/src/entity/mob/combat/hit.rs`,
`crates/unastar/src/entity/player_life/hurt.rs`, `crates/unastar/src/entity/mob/ai/melee.rs`
(`strikes_from_here`), `crates/unastar/src/entity/mob/tests/sight.rs`.
