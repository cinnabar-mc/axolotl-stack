---
title: An order that repeats at one place is not yet a rule
area: server
tags: [measurement, liquids, pistons, random ticks]
date: 2026-12-25
origin: feat/blocks-rest-2
status: current
---

## Context
BDS runs liquid ticks that are due in the same game tick in an order that is not ours. Every repeat of a scene at one place gave the
same order, so it looked like a rule to find.

## What we learned
- **Compare the same scene at other places before searching.** The recording `liquids_order2.json` already held it: one source ran its
  four sides as 4-3-2-1 here, 2-4-3-1 and 1-2-3-4 elsewhere. A search over queues, heaps and sort keys could not have ended.
- **Then ask what is steady.** The share of winners is (two pistons at one gap: 46 to 50), and so is the number of random ticks a chunk
  gets. Those can be copied and tested against the recording; an order that depends on the place cannot, and the row says so.
- **Keep replays free of chance.** Where the live world draws, the trait the replays implement has a method that answers the same
  every time (`Circuit::coin`), so that recordings stay comparable.
