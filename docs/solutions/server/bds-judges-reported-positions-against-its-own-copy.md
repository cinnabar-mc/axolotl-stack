---
title: BDS judges reported positions against its own copy of the player; watch that copy through a second client
area: server
tags: [movement, authority, correction, teleport, player-auth-input, bds-sweep, viewer, fixture]
date: 2026-11-11
origin: openspec/changes/archive/2026-11-12-server-authoritative-movement
status: current
---

## Context

To copy BDS 1.26.51's movement authority, unastar had to know when BDS corrects a client, and
what BDS does when it doesn't. The first guess was "correct when a reported position is more than
`player-position-acceptance-threshold` (0.5) off". Nearly every rule turned out to be something
else. The client being judged cannot see most of what BDS does.

## What we learned

- **Corrections show only a fraction of what happens.** Within the threshold, BDS moves its copy
  instead of correcting. It takes the client's position when every axis is within 0.1, or adds a
  pull of at most 0.005 to the copy's velocity. The judged client sees none of this. A second
  client nearby sees BDS's copy after every input in the `MovePlayer` relays.
- **Probe with a client that misreports on purpose.** The sweep client's `offset` and `drift`
  orders shift what it reports, and `corrections ignore` keeps the offset after a correction. A
  viewer client records the copy throughout. Constant offsets of 0.09, 0.11, 0.2, 0.4 (diagonal),
  0.45, 0.55 and 1.0, followed and ignored, pinned the whole cadence:
  - the threshold compares the squared distance, so 0.55 is not corrected;
  - the pull is 0.005 along the gap;
  - the eleventh disagreement is corrected;
  - after a correction, six inputs pass with no pull;
  - threshold corrections come at most every sixth input.

  The rules are in `docs/quirks/bds.md` (Entities / player movement authority, pull).
- **Fit the model offline before coding it.** A Python model replayed against the viewer series
  reproduced every input of the constant-offset and teleport runs exactly before any Rust was
  written. Drifts (0.05 and 0.095 a tick) and hovering 0.09 up never fit: BDS takes about every
  other input there. They are pinned as known gaps, not tuned around.
- **Teleports are not acknowledged.** Neither `HandledTeleport` nor anything else in an input
  acknowledges a teleport. BDS does not simulate the next input: its copy rests at the
  destination, and the input is corrected there if it is far off. A short teleport (under about
  0.7 blocks) can be pulled back by a client that ignores it. A respawn is not a teleport: the
  next input is simulated from the spawn point.
- **Every server-side move must reach the copy.** Commands, plugins, ender pearls, chorus fruit,
  respawns and knockback (as velocity) all have to update it. So do test harness helpers that set
  `Position` directly: a stale copy corrects the client back on the next input.
- **Positions on the wire are not server positions.** Clients report the feet plus 1.62001.
  Converting with the server's 1.62 puts the copy 1e-5 inside the floor. Collision ignores boxes
  the body already overlaps, so the copy falls through.
- **Make the zero-corrections property a test.** Replaying a capture is not enough: assert that
  the server sends exactly BDS's corrections (same inputs, position and velocity) and none that
  BDS did not send. Near a block the simulation does not cover yet, trust the client. Allow a
  missed correction only within 20 inputs of a trusted one.
- **A replay covers only what was captured.** The first version judged every situation the
  probes never visited. That meant correcting players eating while walking, sprinting at low
  food, in waterlogged blocks or currents, on ice, with depth strider, or crawling. List what
  vanilla play does and trust each case until a run covers it.
- **A trusted input must not move the copy before the reach check.** The first version did,
  which let a trusted input move the copy 1000 blocks; the next input was then in sync there.
  A trusted client still sets state: it must leave the copy's carried state (sprint speed,
  jump delay) consistent, or the first judged input after it is corrected.
- **A trust is worth what the next input starts from.** The first trusts were bounded in place (1.5
  blocks) but handed the copy the reported velocity and ground contact, so a client a hair short on
  every input moved 82 blocks a second. Simulate the trusted input too, and follow the client only as
  far as the copy could have come ([decision 0135](../../decisions/0135-bound-every-trust-by-the-copys-own-simulation.md)).
  Let a search play the attacker: it found two holes in the new rule that no thought-out attack had (a
  glider that reports a fast fall gains speed from it; a push played twice), each within seconds.
- **A search finds only what it tries.** It missed a climb up any wall at 8 blocks a second: it never
  reported a position a rounding error inside a block, always took the hits that switch the trust off,
  and had no way to repeat a rhythm of two or three inputs. Give it offsets of every size the
  code compares with, runs without each event, and its own last inputs to play again. Two tests for the
  same thing that forgive differently (one the wire's rounding, one not) are where to look. Compare a lie
  with the same keys told truthfully, not with no keys: that found a hit turned around where the
  reported place agreed to the bit and the check was skipped.
- **Bound the number of inputs too.** Each one is a tick of movement, so whatever bounds one input
  leaves speed open to a client that sends more of them. Count them against the server's time, by the
  clock *and* the ticks: a slow server must not hold honest clients, nor a test that ticks fast. An
  input that is not played must skip everything a played one decides: a move of nothing still ended a
  fall, so a client that sent two inputs a tick landed 60 blocks down unhurt.
- **One truth for each thing a player does.** The player's glide was kept twice, in its state and in the
  copy, each with rules of its own for a start. Whatever one took and the other did not was a hole: a
  glide that starts again after every stop, or a "glide" on the ground that took a fall's damage away.
  Let the copy decide and the state follow. And count a fall by what the copy knew before the move: the
  move itself is cut short by the ground.
- **Replay through the server's own code.** A replay with its own copy of the judging passed while
  the server corrected 15 BDS traces: its trusts forgot that a player was held crouching.
- **Trust only what the server can check, and bound each trust by who brings it about.** A
  survival client's `StartFlying`, a riptide spin, a claimed crawl space or
  a huge reported velocity each let a client trust itself. Trusts the server grants (game mode,
  effects) can reach far. Ones a client can seek out (blocks, gear, crawl spaces) should cover
  only what the thing itself can do and be judged beyond it.
- **Slower is never an advantage, except against knockback.** Rather than listing every slowdown
  (item use, low food, items the server does not implement), take a client that is only slower
  than the copy's simulation of its keys. Only keys count: a pull, or momentum after the keys
  are let go, moves the copy as BDS's own, and taking it there broke the BDS replays. While a
  knockback plays out, take only what the keys can make up in an input: switching the rule off
  corrected players that eat while they are hit.
- **Judge the known gaps too, with a client that is BDS.** The replay that asks whether an honest
  player is corrected skipped every measured trace the simulation gets wrong, so seven players
  corrected for turning their head at the surface showed nowhere. It now runs them all and lists
  those still corrected. Its client reported the simulation's own swim state, not BDS's: the copy was
  never told that the swim had ended, which looked like a rule that is wrong. Take every flag from
  the trace.
- **One NaN keeps a player out for good.** A stepped-up bed landing took the root of a negative
  number. NaN compares false with everything, so no correction followed, and JSON stored it as
  `null`. Check each input's result in the simulation itself, before anything judges it, and again
  where a record is made. An infinite velocity is worse: a loop over the blocks on its way never ends.

- **Rules hold only for the numbers they were measured with.** The glide matched BDS bit for bit from -60 to
  60 degrees, and at -320 gave 20 blocks a tick: one line asks for the pitch's sign, the next for its sine.
  "Finite" is not "possible". Bring what a client sends into range once, before anything reads it, and look
  at the captures first: BDS steers a swimmer by the sine of 120, so a clamp would have corrected it.
  The search found the glide and still passed: it compared the attacker with one that has no trust, who
  used the same hole. Compare with an honest player too.
- **Do not tell a waiting client by how much it sends.** The time of a server's stall was kept while 48
  inputs a tick came in. The server reads 64 packets, not inputs, so an honest client with other packets
  lost it, and counting packets would have paid for junk. A deadline in ticks needs no such sign.

## Where it lives

`crates/unastar-rules/src/movement/authority.rs`, `crates/unastar/src/entity/player_life/authority.rs`,
`crates/unastar/src/entity/player_life/tests/authority.rs`,
`crates/unastar/src/entity/player_life/testdata/bds-1.26.51-authority.json`,
`tools/bds-sweep/authority_fixture.py`, the probe orders in `crates/bds-sweep/src/main.rs`.
