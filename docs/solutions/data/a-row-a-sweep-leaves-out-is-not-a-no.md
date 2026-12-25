---
title: A row a sweep leaves out is not a "no"
area: data
tags: [sweep, soils, cactus, support, derived table]
date: 2026-12-24
origin: PR 148
status: current
---

## Context

`block_updates/plant_soils.json` lists the blocks each plant stays on, derived from sweeps that set
every block in a stone floor with the plant on it. The server took every block that is not listed as
one the plant falls off. Cacti then could not stand on cacti: a column of three, grown or generated,
fell to one block at the first growth step of its top.

## What we learned

- The sweep's `method` says that soils which did not stay in the floor are left out. A cactus breaks
  between stone blocks, so no plant was ever tried on one. "Not listed" meant "not measured".
- Before a derived table answers yes or no, compare the blocks its source tried with the whole
  palette, and settle the rest from another capture. Here the cactus field of
  `random_ticks/random_cane.json` has columns of three, with flowers on them, that stay while they age.
- A test that replays the same sweep cannot find such a hole, since it skips the same rows. The random
  tick field did, once block updates ran on it.

## Where it lives

`crates/unastar-data/data/measured/block_updates/plant_soils.json` (its `method`),
`crates/unastar/src/server/game/block_update/support.rs` (`soil_holds`),
`crates/unastar/src/server/game/growth/tests.rs` (`stacked_plants_hold_each_other`).
