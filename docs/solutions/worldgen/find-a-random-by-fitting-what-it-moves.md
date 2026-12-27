---
title: To find a random, first fit what it moved, then test every candidate against that
area: worldgen
tags: [bedrock-worldgen, seeding, mersenne-twister, xoroshiro, carvers, biomes, method]
date: 2026-12-26
origin: feat/bedrock-same-seed
status: current
---

## Context
BDS's biome borders and caves had been compared with guesses of whole recipes (cells, random, seed and formula at once). One
wrong part makes a right guess look like chance, so none of the guesses could show how near it was.

## What we learned
- **Get the shape without the random.** Histograms of where biomes change (modulo 4, 8, 16) gave the cell size. Then "is the
  block's biome at one of its corners" proves the lattice without knowing the jitter.
- **Fit the hidden numbers, then correlate.** 100 fitted offsets, each off by 0.05, separate the right random (0.98) from
  thousands of wrong ones (at most 0.4) in seconds. A plain gradient fit was too weak: check the fitter on made-up data first.
- **Look for all or nothing.** Per tunnel the share of open blocks was 100 % or 0 %. Half right on average meant "this one is
  exact and that one should not exist", not "the shape is a bit off". The order of right and wrong ones then named the fault.
- **Bounds beat guesses.** "At least 3, fewer than 5 caves" for 169 chunks found the constant 40 at once.
- **Count unused draws as evidence.** Draws between known ones that nothing correlates with are real: BDS draws radius multipliers
  for tunnels and does not use them.
- **Mask what later stages change.** Lichen, moss and vines on a cave's wall are not rock: leave such blocks out of the count.
- A positional Xoroshiro random with a wrong key still agrees with the right one in up to 98 % of threshold tests, because its
  first output depends on few bits of the key. Ask for 99.9 %.

## Where it lives
`docs/research/bedrock-same-seed-overworld.md`; `crates/unastar/src/world/generator/bedrock/{biome_zoom,overworld_carvers}.rs`;
`tools/bds-sweep/overworld.py carved`.
