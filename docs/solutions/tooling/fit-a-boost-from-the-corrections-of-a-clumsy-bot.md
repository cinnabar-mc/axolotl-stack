---
title: Fit a boost from the corrections BDS sends a clumsy bot, and hand it to a simulation you cannot edit
area: tooling
tags: [movement, elytra, firework, corrections, client-diff]
date: 2026-12-24
origin: lane throwables-and-clouds, firework rockets
status: current
---

## Context

A firework rocket pushes a gliding player. The server simulates every player's glide and corrects a
client that moves otherwise, and its simulation knew no boost. An older note said BDS sends the
boosted player nothing, so the rule looked unmeasurable without a new session.

## What we learned

- **Read the whole recording, not the packets a test compares.** BDS does announce the push, with
  `MovementEffect`. Its duration is a zigzag varint: 46 on the wire is 23 ticks, the rocket's
  lifetime.
- **A bot that ignores physics is a measuring device.** BDS corrects it every six inputs, and each
  correction is BDS's own position and velocity after that input. One recording of a scripted glide
  held 20 of them, through two boosts.
- **Fit the place in the tick, not only the constants.** The well-known constants (a tenth of the
  look, and halfway to 1.5 times the look) were 0.03 blocks a tick off when applied before or after
  the glide. Before the glide's drag they fit within 0.0001. A fit with free constants had hidden
  that: it found others that matched any place. Use the recorded pitch and fixed constants, and let
  the place vary.
- **Play the rule from one correction to the last.** One input more or less of boost is 0.4 blocks
  after a few ticks, so this also proves when the push starts and ends.
- **To add a force to a simulation you may not edit, invert its step.** Find the velocity from which
  the plain step ends where the boosted one does; a dozen rounds of `v += wanted - step(v)` reach
  1e-9. An approximation is not enough: the judge corrects lasting errors above 0.005 blocks.
- **Take the starting velocity from the server's own copy**, not from what the client reports, or a
  rocket becomes a way to fly at any speed.

## Where

`crates/unastar/src/entity/projectile/firework_boost.rs`; tests `a_boosted_glide_follows_bds` and
`a_rocket_pushes_a_glide_without_corrections` in `item_use/thrown_tests/rocket.rs`.
