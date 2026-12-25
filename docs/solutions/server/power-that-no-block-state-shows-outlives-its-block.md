---
title: Power that no block state shows is asked for at each update, or told and ended by whoever caused it
area: server
tags: [redstone, target, trapped chest]
date: 2026-12-25
origin: feat/blocks-rest, feat/weapons-and-small-blocks
status: current
---

## Context
Targets and trapped chests give power, but on Bedrock neither keeps any of it in its block state, which is what the circuit reads. Two lanes
built the trapped chest at the same time, one asking and one telling.

## What we learned
- **Ask where the reason can be looked up.** Who looks into a chest is known at any time, so the circuit asks (`Circuit::emitted`) and nothing
  has to be ended. The version that told the circuit had to catch every way a viewer goes, a lost connection and a piston included, and
  the circuit is out of the world while it steps, so what it was told then was lost.
- **Tell where the reason is a moment.** A hit on a target is over at once: `redstone::give_out`, ended by the block's scheduled tick. The circuit
  forgets it when another block stands there.

## How to apply
Prefer asking. Search the open branches (`git log --all -S<block>`) before building a source of power: this one was built twice.
