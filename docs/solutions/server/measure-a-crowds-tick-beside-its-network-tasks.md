---
title: Measure a crowd's tick with its network tasks running beside it
area: server
tags: [crowd, broadcast, network loop, tokio, benchmark, profile, locator bar, clock]
date: 2026-12-29
origin: OpenSpec change cut-crowd-fanout-work
status: current
---

## Context

`crowd_bench` drained every queue after the tick, on one thread. It showed encode-once working and
missed where the time of 500 players in one place went.

## What we learned

- **Profile before sharing more.** More than half of the tick was the locator bar, which sends such a
  crowd nothing: a hash map lookup for each of 250,000 pairs. Look for what is done for every pair,
  not only for what is sent to every pair.
- **Run the network tasks too** (`crowd_network_bench`). They fight the tick for the queues, and a
  task that takes each packet as it comes works twice as long as one that lets them gather.
- **What is nothing for one packet is not for 250,000 a tick.** Reading the clock for every queued
  packet, for a flush mode the server does not use, was an eighth of the network threads' time.
- **Keep the machine quiet, and run one benchmark at a time.** Beside a build the same tick took 81 ms
  instead of 28. A test filter that matches two benchmarks runs them side by side.
- **Measure the idea that must be right.** Keeping a packet off the cache line of its reference count
  made nothing faster.
