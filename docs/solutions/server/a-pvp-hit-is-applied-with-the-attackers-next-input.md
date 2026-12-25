---
title: A PvP hit is applied with the attacker's next input, and its hurt window counts from then
area: server
tags: [pvp, combat, hurt-window, knockback, ordering, sprint, crit]
date: 2026-12-25
origin: commit "feat(unastar): player-versus-player melee like BDS"
status: current
---

## Context

unastar dropped attacks on players. Building player-versus-player melee from the mob hit code
looked like a small step, but three lockstep clients against BDS 1.26.51 showed that the moment a
hit is applied, and the state it is applied with, decide most outcomes.

## What we learned

- BDS applies an attack when it consumes the attacker's next movement input, before that input's
  move: a jump's crit, the reach and the sprint's extra push all use the attacker's state from
  before the input that follows the attack. An attack sent before the input that ends a sprint
  is a sprint hit; sent after it, it is not. The queue of a player (`server/game/packet_apply.rs`,
  decision 0045) carries attacks out in that order, with `Swing::now`.
- The hurt window counts between the ticks attacks are carried out in. We had it from their
  arrival first, from 3 of 12 trials with hits 10 ticks apart that hurt once. That was the
  sweep's own dating, off by a tick now and then: a capture made for the question, with arrival and
  carrying out 5 ticks apart, refuted it (decision 0154). Do not read a rule out of the trials that
  disagree by one tick; build a case in which the two readings are far apart.
- A hit that exceeds the window is a full hit to the clients (a push and a hurt event), deals the
  excess after armour, Protection and Resistance, and restarts the window. The old quirk row
  claimed a silent excess; it was never measured.
- The knockback keeps half the victim's own velocity. At rest that is -0.0784, invisible under
  the 0.4 cap but not with netherite (0.2488 instead of 0.288). unastar has no player simulation,
  so it keeps the `pos_delta` the victim's last input reported, which a vanilla client reports
  as BDS simulates it; the sweep client lags a tick after a push (it applies `SetActorMotion`
  when it arrives), so the replay test takes BDS's own velocity from the fixture.
- BDS may move a victim between two hits of one tick (it consumed the victim's input between
  them), so a replay of several hits must set the victim's state per hit, not per tick.
- Different players' attacks in one tick are not applied in arrival order: the last player to
  join goes first.

## Where it lives

`crates/unastar/src/entity/player_life/pvp.rs`, `hurt.rs`,
`crates/unastar/src/entity/player_life/tests/pvp.rs`,
`crates/unastar/src/entity/player_life/testdata/bds-1.26.51-pvp.json`, quirk rows "PvP / *" and
"Survival: hurt cooldown" in `docs/quirks/bds.md`.
