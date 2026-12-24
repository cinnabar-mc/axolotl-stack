---
title: Turn exact explosion damage back into a count of exposure points, and fit every cell at once
area: testing
tags: [explosions, tnt, exposure, bds-sweep, fitting, baby-mobs]
date: 2026-12-24
origin: PR #130 (blocks round 7, explosion exposure)
status: current
---

## Context

A pig standing on a block took 4 to 9 damage more on BDS than on unastar. The `tnt_raised` and
`tnt_edge` sweeps gave the exact damage of 100 pigs on the floor, on stone, on slabs and over
ledges. A first fit moved the sample grid towards -x: it explained the ledge along x and left out
the bottom slabs, the blocks 2 blocks away and two cells of the ledge along z as gaps.

## What we learned

- The damage formula inverts: from the damage and the distance comes the impact, and the impact
  over its value in the open, times 27, is the number of a pig's 27 sample points that see the
  blast. In 94 of 100 cells it is a whole number to two decimals. That number, not the damage, is
  what a sampling rule has to reproduce.
- Fit all cells together, and treat the ones that do not fit as evidence, not as noise. A grid
  with free offsets on every axis and a free ray origin reached all of them; fixing the parts that
  were already known (the +x and +z shift, the ray origin a sixteenth of the height up) left one
  free number, a lift of every point, and only 0.100 to 0.102 reproduces every cell. The -x shift
  was a stand-in for the missing lift: it agreed wherever both moved the lowest row past an edge.
- A cell that gives a fraction is a different target, not a moved one. All 6 are baby pigs, which
  `/summon` makes at random: half the width and height gives their damage to 0.001. Two of them
  need a lift near 0.1 too, so it does not scale with the height. When summoning for a sweep, use
  the adult spawn event, or record the actor's size.
- BDS shows health rounded up, so a loss read from health is the damage rounded down. Checked that
  way, the 54 older hits (`tnt_hits.json`) agree too, without a tolerance, and their iron golems
  (2.9 blocks tall) alone need a lift of 0.10 to 0.13: an older, coarser table can still confirm
  a fit it was not used for.

## Where it lives

`exposure` and `EXPOSURE_LIFT` in `crates/unastar/src/server/game/explosion.rs`;
`explosion/tests/round2.rs::targets_on_blocks_see_the_blast_like_bds`; the sweeps `tnt_raised` and
`tnt_edge` in `tools/bds-sweep/tnt.py`. How the damage was measured:
[measure-explosion-hurts-with-endstone-events-not-health.md](measure-explosion-hurts-with-endstone-events-not-health.md).
