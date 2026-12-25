---
title: A mob a block wide or more has its path nodes on block edges, or it can never take a step up or down
area: server
tags: [pathfinding, navigation, jump, collision box, polar bear, iron golem, hoglin, spider, bds-sweep, replay]
date: 2026-12-25
origin: feat/mob-facets (the facet pass over all mobs)
status: current
---

## Context

The one-block pit test let every mob out but the zoglin. The parity rows said so
("the 1.4-wide zoglin does not climb out") and nobody asked why. Polar bears, hoglins and iron golems
had the same gap.

## What we learned

- **The cause was the search, not the jump.** Every path node lay at a column's centre. A body 1.4
  wide at the centre of the column beside a ledge overlaps the ledge by 0.2, so that node is never
  free and no edge leads up or down. Such mobs were shut in by any one-block step.
- **BDS puts the nodes in the middle of the columns a body covers**: `floor(width + 1) / 2` from the
  block corner. In the committed recordings the spider (1.4 wide) walks along whole coordinates in 35
  of 35 straight stretches, the cave spider (0.7) along halves in 102 of 102; grown polar bears stop
  at (1, 1) for a player at (0.5, 0.5), cubs at halves.
- **Read old recordings for new questions.** They were made for hits and climbs. The line a mob walks
  is in them too: look for ticks in which one coordinate stands still.
- **A gap that names one mob is a clue.** "Works on other mobs, not on this one" was a bug in shared
  code that only wide bodies reach.

## Where it lives

- `crates/unastar/src/entity/navigation.rs`: `lattice`, `goal_node`, and the tests
  `nodes_lie_where_bds_mobs_of_that_width_walk` and `a_wide_body_walks_up_a_ledge_and_down_again`
- Evidence: `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-spider.json` and
  `bds-1.26.51-polar_bear.json`
