---
title: A located structure can be real and still not be below the block that was named
area: worldgen
tags: [locate, stronghold, mineshaft, shipwreck, testing]
date: 2026-12-26
origin: fix/stronghold-locate-and-gen
status: current
---

## Context

In a Java-style world of seed 12345 `/locate structure stronghold` answered `1760, 368`. A shaft dug
there from the surface to bedrock met no stronghold, which looked like missing generation.

## What was wrong

The stronghold was there, in the saved world too: 909 stone bricks and portal frames in chunk (110, 23)
alone. Java names the corner of the start's chunk, and the first staircase begins two blocks further in,
at 1762. The shaft went past it. A mineshaft's first room begins at the
same distance, and four of five shipwrecks asked for did not touch the column either.

The tests did not see it because they compared chunks: the named place lay in the chunk with the start.

## Lesson

- Test what a player does with an answer (dig at that column), not only that two parts of the code
  agree about the chunk.
- Before looking for a fault in generation, count the structure's blocks in the generated chunk and in
  a copy of the saved world. That splits "not made" from "not here" at once.
