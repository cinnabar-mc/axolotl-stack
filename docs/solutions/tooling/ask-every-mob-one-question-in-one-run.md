---
title: Ask every mob one question in one run, by making the answer happen in a single tick
area: tooling
tags: [bds-sweep, technical.py, mobs, script-pack, breathing, pistons, heads, distribution]
date: 2026-12-25
origin: parity/measure-mobs-b (sessions M3, M1 and M6)
status: current
---

## Context

Three sessions of the verification backlog ask the same few questions of about 80 kinds of mobs. A cell per mob and a minute of
waiting gives a long table of accidents.

## What we learned

- **Hold a mob until it matters.** Slowness 255 does not stop fish, flyers and hoppers. Teleporting them back each tick until the piston,
  the cow or the cart comes makes the first ticks after it the same in both runs, for every kind.
- **Do not hold a wide mob inside a block.** BDS pushes it out in the same tick, and the push looks like a rule of the piston.
- **Change the definition, not the question.** A copy of the game's definition in the probe's pack, with no air to lose, hurts a mob in the tick it cannot breathe: that gives the height it
  breathes at to a two-hundredth. `is_summonable` in such a copy lets a script make the projectiles `/summon` refuses. `changed` and `summonable` in a group's `extras()`.
- **A definition does not name its file.** `cod` is in `fish.json`: look it up by its identifier.
- **A script does not see heads.** `getViewDirection` follows the body, and `target` stays empty while a mob hunts. Heads are in a client's `MoveActorDelta`, targets in what gets hurt.
- **Keep a control that must succeed.** No zombie took the ladder to the villager, and none took the stairs either: the platform hid the villager. With the villager at its edge the stairs work and the ladder still does not.
- **Look for the neighbours.** Spiders climb out of open cells, wardens shoot through walls and endermen teleport into other pens: a roof, and causes that only a neighbour can have left out of the comparison.
- **Ten areas of 100 chunks** are 480 by 480 blocks: 1,560 pens of nine by nine, or 780 of fourteen.

## Where it lives

`tools/bds-sweep/technical/actors.js` (`grown`, `hold`), `tools/bds-sweep/technical/scenarios/{breath,pushing,looks,pairs,upstairs}.*`, `docs/research/verification-answers-bds-1.26.51.md` (M1, M3, M6).
