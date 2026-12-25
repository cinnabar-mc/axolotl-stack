---
title: Simulate an emergent behaviour in a short script before you write its test
area: testing
tags: [mobs, flocking, statistics, no-compile]
date: 2026-12-24
origin: the water mobs lane (schools of fish)
status: current
---

## Context
`minecraft:flocking` had to make fish school, on a machine where a lane cannot run the tests
it writes. The first version followed the pack's fields: cohesion, separation and the pull of
the fish's own goal.

## What we learned
- A 60-line Python copy of the rule, six fish in the test pool over 12 seeds, took 2 seconds
  and showed that the version did nothing a player would see: 3.5 blocks to the nearest fish
  with flocking, 3.8 without. Each fish chased its own random point and that pull won.
- The same script compared the ways out. Averaging the headings of the fish in sight gave 1.9
  blocks, better in 12 of 12 seeds; following the first fish 2.0.
- Put the shortcuts of the real code into the script before trusting it. Ours looks around
  every 10 ticks only; with that the gap was still 2.0 against 3.8.
- The spread over seeds gives the test its margin: three seeds together and a factor of 1.2,
  where the worst group of seeds had 1.7.

## When it applies
Any behaviour that comes out of many small rules (schools, herds, spawn rates, wander
lengths). It sizes our own rule only. What BDS does still has to be measured.
