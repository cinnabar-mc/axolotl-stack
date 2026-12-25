---
title: Fit a chance that many blocks share on all their samples together, and test it the same way
area: testing
tags: [loot, drops, fortune, sampling, likelihood, chi-square, power, flaky]
date: 2026-12-24
origin: fix/block-drops-from-sweep
status: current
---

## Context

The drop sweep has 64 to 400 samples per block state and tool. One leaf block with Fortune II shows
sticks at 2.5% to 4%: 1 in 40 and 1 in 30 both fit. Ripe crops have 64 samples per tool.

## What we learned

- Pooled over the 14 kinds of leaves, Fortune II sticks are 280 in 8288, 3.38% ± 0.20%: 1 in 30, and
  1 in 40 is out. Look for the family that shares a rule before asking for a longer sweep.
- A sibling block can name the constant. Crop seeds fitted neither 1/2 (p = 0.04) nor Java's 4/7
  (p = 0.004); melon stems, with 24,000 samples each, follow (growth + 1)/15, and 8/15 fits the crops
  too (p = 0.79; carrots and potatoes 0.31).
- Compare named candidate laws by likelihood and say which rivals remain. Taking the likeliest
  outright picks noise: 1 in 8 beat 1 in 7 for Fortune I flint by a factor of 1.5.
- Two sides that ran the same mix of cells can be pooled over anything (states, tools, blocks),
  so one test can check shares per block and mean counts over all blocks.
- Work out a statistical test's false alarms and power from the exact distributions before running it.
  At five standard errors, shares per block alone missed a chance 1.5 times too high on most leaves; the
  pooled means catch it when the shared rule is wrong, at a false-alarm rate below 1%.

## Where it lives

- `crates/unastar-data/tools/block_drop_tables.py` (`RANDOM`, `choose`, `judge`).
- `crates/unastar/src/server/game/block_drops.rs::random_block_drops_follow_the_bds_drop_sweep`.
- Related: [a drop rate needs enough samples](a-rate-needs-enough-samples-before-it-becomes-a-fix.md).
