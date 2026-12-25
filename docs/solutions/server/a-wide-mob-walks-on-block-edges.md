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
  block corner. In the committed recordings the spider (1.4 wide) walks along whole coordinates in both
  of its straight walks, the cave spider (0.7) along halves in all nine; grown polar bears stop
  at (1, 1) for a player at (0.5, 0.5), cubs at halves.
- **Count walks, not windows.** The first version of this note said "35 of 35 stretches". They were 34
  overlapping windows of one walk and one of another.
- **Nodes on edges put mobs on edges, and the search has to start there.** A start used to need ground
  under its exact centre. A body that stops a hair past a ledge rests on it by its box and had none: it
  could not go anywhere again. Narrow mobs had that bug all along, wide ones with every ledge they
  stopped at. It now starts from the nearest ground under its box.
- **A path's end is not its goal.** A wide mob ends beside the block it was sent to. The melee chase, the
  reach check and the sniffer read the last waypoint as if it were that block; they ask
  `WalkNavigation::goal` now.
- **Read old recordings for new questions.** They were made for hits and climbs. The line a mob walks
  is in them too: look for ticks in which one coordinate stands still.
- **A gap that names one mob is a clue.** "Works on other mobs, not on this one" was a bug in shared
  code that only wide bodies reach.

## Where it lives

- `crates/unastar/src/entity/navigation.rs`: `lattice`, `goal_node`, `footing`, `WalkNavigation::goal`,
  and the tests `nodes_lie_where_bds_mobs_of_that_width_walk`,
  `a_wide_body_walks_up_a_ledge_and_down_again` and `a_body_that_hangs_over_a_ledge_walks_on`
- Evidence: `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.51-spider.json` and
  `bds-1.26.51-polar_bear.json`
