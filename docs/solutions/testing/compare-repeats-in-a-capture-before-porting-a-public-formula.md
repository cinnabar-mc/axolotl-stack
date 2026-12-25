---
title: Repeats in a capture tell a fixed rule from a random one; check them before porting a public formula
area: testing
tags: [capture, fishing, projectile, random, fit, porting, client-diff]
date: 2026-12-24
origin: PR #164 (fishing rods), recording of client-diff scenario `fishing`
status: current
---

## Context

An older branch had fishing with the public (Java) formulas: a cast with a random spread on each
axis, bobbing driven by a random draw per tick. It passed its own tests, which only checked that the
hook flew south and floated.

## What we learned

- The recording casts the same rod at the same spot five times. All five hooks leave with the same
  velocity to 1e-5 and float at the same heights tick by tick. Both rules are fixed, so any formula
  with a draw in it is wrong, whatever its mean.
- With the draws gone the rest falls out by hand: the speed is 1.3 exactly (the definition's
  `power`), and the first two positions give the sink, the drag and the two moves per tick.
- One position pair fits many formulas. The lift of a catch fits three catches to 2e-6 with a fourth
  root *and* with a square root, because all three hooks were equally far away. Say so in the row's
  `provisional` instead of picking one silently.
- The three waits of exactly 20 ticks among four are what a lower bound looks like, not a coincidence.

## Apply it

1. Before porting, group the capture's repeats and compare them to the last digit.
2. Same outcome every time: solve for the rule. Different: count draws and compare rates.
3. Give the test the client's own packets and BDS's positions; a test of our own constants would have
   passed on the old formulas too.
