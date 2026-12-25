---
title: What a player's screen shows about others is in every recording with two players
area: testing
tags: [locator bar, boss bar, PlayerLocation, BossEvent, capture, fit, bds-sweep, replay]
date: 2026-12-25
origin: feat/protocol-ui
status: current
---

## Context

Nobody had measured the locator bar or the boss bar; the committed captures only name the packets in
their timelines. The raw recordings of an unrelated sweep (the dimensions, `packets.jsonl` of up to
five clients on one server) held 233 `LocatorBar`, 95 `PlayerLocation` and 60 `BossEvent` packets.

## What we learned

- Count every packet name over all raw recordings before asking for a new BDS run. A packet the server
  sends on its own is recorded whatever the sweep was about.
- A threshold falls out of a player that falls. Its own session has its exact position for every
  input, the other sessions the position each update carried, bit for bit the same: each update brackets
  the threshold between two inputs. Several viewers at different distances tell candidates apart (the
  distance moved differed by 2, the angle agreed to 0.2 degrees).
- "Nothing was sent" is only evidence where the state is known. The dragon's bar seemed to stop at
  random until its flight was decoded; then the distance split the beats without exception.
- `MoveActorDelta` carries each coordinate behind its own presence byte in this version. Read as flag
  bits it still gives plausible, almost constant positions, and a fit that is nonsense.
- A packet that sends differences depends on everything before it. One update did not match because the
  player had been in another dimension in between; a scene has to start where the state is known.

## Where it lives

`tools/bds-sweep/screen_fixture.py` (what it reads and writes), `server/game/locator/tests.rs`,
`entity/mob/boss/bar.rs`.
