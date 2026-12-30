# Design

## Context

The server shares bound packs by install. A generation slot lasts until spawn, but inline work gives up its read slot on completion.

## Goals / Non-Goals

Release temporary data and bound the backlog without changing generation order, game data or the spawn deadline.

## Decisions

Move runtime tables out of the validated model at binding. Remap used templates once and preserve biome fallback order. Sample independent coordinates together with the existing exact kernels. Apply the existing read limit through dequeue to columns without a generation slot.

## Risks / Trade-offs

A slow tick delays new work. Check slot recovery and FIFO order. Compare noise bits and both generators' chunk bytes against their scalar baselines.
