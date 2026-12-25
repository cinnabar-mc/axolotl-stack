---
title: Power that no block state shows needs a home in the circuit, and an end for every way its block goes
area: server
tags: [redstone, target, trapped chest, containers]
date: 2026-12-25
origin: feat/blocks-rest
status: current
---

## Context
Targets and trapped chests give power, but unlike a lever they keep nothing of it in their block state on Bedrock. The circuit
reads states, so it has to be told (`redstone::give_out`).

## What we learned
- **Tell it on every change, not on the first and last.** A trapped chest gives as much power as players look in, so the second
  viewer counts too. A viewer can also leave by losing the connection, which only the containers' upkeep notices.
- **The circuit is out of the world while it steps.** Whatever a piston does then (closing the window of a chest) finds no
  `Redstone` resource. What is told meanwhile is kept and handed over when the step ends, or the other half of a
  double chest would stay powered for good.
- **The entry goes with its block.** The circuit drops it as soon as another block stands there, whoever put it there.

## How to apply
For a new source of power without a state: classify it as `Kind::Told`, call `give_out` at each change of its strength, and
write a test in which its reason goes away without a packet.
